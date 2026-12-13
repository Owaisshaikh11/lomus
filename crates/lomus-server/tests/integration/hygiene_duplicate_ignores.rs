use chrono::Utc;
use lomus_core::{
    CatalogDeltasResponse, CatalogEntityType, CatalogMutationsRequest, CatalogMutationsResponse,
    CatalogSnapshotResponse, DeleteDuplicateIgnoreResponse, DuplicateIgnoreRequest,
    DuplicateIgnoreResponse, InitDeviceRequest, InitDeviceResponse, LocalStore, MutationItem,
    MutationOp, Track,
};
use lomus_server::{ServerConfig, router};
use reqwest::{Client, StatusCode};
use sqlx::PgPool;
use tempfile::TempDir;
use tokio::net::TcpListener;
use uuid::Uuid;

async fn spawn_test_server(pool: PgPool, bootstrap_secret: &str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = router(
        pool,
        ServerConfig {
            bootstrap_secret: bootstrap_secret.to_string(),
            r2: None,
        },
    );
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}")
}

async fn register_device(client: &Client, base_url: &str, name: &str) -> InitDeviceResponse {
    client
        .post(format!("{base_url}/devices/init"))
        .json(&InitDeviceRequest {
            name: name.to_string(),
            platform: "linux".to_string(),
            bootstrap_secret: "test-secret".to_string(),
            tls_fingerprint: None,
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap()
}

async fn push_track(
    client: &Client,
    base_url: &str,
    token: &str,
    device_id: Uuid,
    track_id: Uuid,
    filename: &str,
) -> i64 {
    let ts = Utc::now();
    let track = Track {
        track_id,
        codec: "flac".to_string(),
        stream_hash: format!("hash-{track_id}"),
        byte_size: 1_000_000,
        duration_ms: Some(180_000),
        sample_rate_hz: Some(44_100),
        channels: Some(2),
        bit_depth: Some(16),
        canonical_filename: filename.to_string(),
        filename_edited_at: ts,
        filename_edited_by: device_id,
        blob_state: "available".to_string(),
        date_added: ts,
        version: 0,
        deleted_at: None,
        deleted_by: None,
    };
    let resp: CatalogMutationsResponse = client
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![MutationItem {
                entity_type: CatalogEntityType::Track,
                entity_id: track_id.to_string(),
                op: MutationOp::Upsert,
                base_version: 0,
                payload: serde_json::to_value(&track).unwrap(),
            }],
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    resp.batch_seq
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn hygiene_duplicate_ignores_endpoints_enforce_canonical_order_sync_deltas_and_snapshot(
    pool: PgPool,
) {
    let base_url = spawn_test_server(pool.clone(), "test-secret").await;
    let client = Client::new();
    let dev_a = register_device(&client, &base_url, "dev-a").await;
    let dev_b = register_device(&client, &base_url, "dev-b").await;

    let low_id = Uuid::from_u128(100);
    let high_id = Uuid::from_u128(200);

    // Unauthenticated requests fail.
    let unauth = client
        .post(format!("{base_url}/hygiene/duplicate-ignores"))
        .json(&DuplicateIgnoreRequest {
            track_a_id: low_id,
            track_b_id: high_id,
        })
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    let seq_before = push_track(
        &client,
        &base_url,
        &dev_a.bearer_token,
        dev_a.device_id,
        low_id,
        "a.flac",
    )
    .await;
    let _ = push_track(
        &client,
        &base_url,
        &dev_a.bearer_token,
        dev_a.device_id,
        high_id,
        "b.mp3",
    )
    .await;

    // Identical IDs rejected with 400.
    let same_id_resp = client
        .post(format!("{base_url}/hygiene/duplicate-ignores"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&DuplicateIgnoreRequest {
            track_a_id: low_id,
            track_b_id: low_id,
        })
        .send()
        .await
        .unwrap();
    assert_eq!(same_id_resp.status(), StatusCode::BAD_REQUEST);

    // Missing track rejected with 404.
    let missing_resp = client
        .post(format!("{base_url}/hygiene/duplicate-ignores"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&DuplicateIgnoreRequest {
            track_a_id: low_id,
            track_b_id: Uuid::from_u128(999),
        })
        .send()
        .await
        .unwrap();
    assert_eq!(missing_resp.status(), StatusCode::NOT_FOUND);

    // POST in reverse order normalizes to (low_id, high_id) and emits changelog delta.
    let created: DuplicateIgnoreResponse = client
        .post(format!("{base_url}/hygiene/duplicate-ignores"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&DuplicateIgnoreRequest {
            track_a_id: high_id,
            track_b_id: low_id,
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(created.ignore.track_a_id, low_id);
    assert_eq!(created.ignore.track_b_id, high_id);
    assert!(created.seq > seq_before);

    // Second POST is idempotent and preserves created_at monotonically without appending duplicate changelog.
    let second: DuplicateIgnoreResponse = client
        .post(format!("{base_url}/hygiene/duplicate-ignores"))
        .bearer_auth(&dev_b.bearer_token)
        .json(&DuplicateIgnoreRequest {
            track_a_id: low_id,
            track_b_id: high_id,
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(second.ignore.created_at, created.ignore.created_at);
    assert_eq!(second.seq, created.seq);

    // Snapshot includes duplicate_ignores.
    let snap: CatalogSnapshotResponse = client
        .get(format!("{base_url}/catalog/snapshot"))
        .bearer_auth(&dev_b.bearer_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(snap.duplicate_ignores.len(), 1);
    assert_eq!(snap.duplicate_ignores[0], created.ignore);

    // DELETE removes pair (using query params) and emits Tombstone delta.
    let deleted: DeleteDuplicateIgnoreResponse = client
        .delete(format!("{base_url}/hygiene/duplicate-ignores"))
        .bearer_auth(&dev_a.bearer_token)
        .query(&[("track_a_id", high_id), ("track_b_id", low_id)])
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(deleted.removed);
    assert_eq!(deleted.track_a_id, low_id);
    assert_eq!(deleted.track_b_id, high_id);
    assert!(deleted.seq.unwrap() > created.seq);

    // Deltas for dev_b contain both Upsert and Tombstone for DuplicateIgnore.
    let deltas: CatalogDeltasResponse = client
        .get(format!("{base_url}/catalog/deltas?since_seq={seq_before}"))
        .bearer_auth(&dev_b.bearer_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let ignore_ops: Vec<MutationOp> = deltas
        .deltas
        .iter()
        .filter(|d| d.entity_type == CatalogEntityType::DuplicateIgnore)
        .map(|d| d.op)
        .collect();
    assert_eq!(ignore_ops, vec![MutationOp::Upsert, MutationOp::Tombstone]);

    // Deleting again is idempotent (removed = false, seq = None).
    let deleted_again: DeleteDuplicateIgnoreResponse = client
        .delete(format!("{base_url}/hygiene/duplicate-ignores"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&DuplicateIgnoreRequest {
            track_a_id: low_id,
            track_b_id: high_id,
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!deleted_again.removed);
    assert_eq!(deleted_again.seq, None);

    // Re-ignore, then tombstone one of the tracks: snapshot must omit the orphaned ignore so
    // a fresh Device applying the snapshot with PRAGMA foreign_keys = ON does not hit FK errors.
    let _reignored: DuplicateIgnoreResponse = client
        .post(format!("{base_url}/hygiene/duplicate-ignores"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&DuplicateIgnoreRequest {
            track_a_id: low_id,
            track_b_id: high_id,
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();

    sqlx::query!(
        "UPDATE tracks SET deleted_at = now(), deleted_by = $2 WHERE track_id = $1",
        high_id,
        dev_a.device_id,
    )
    .execute(&pool)
    .await
    .unwrap();

    let snap_after_tombstone: CatalogSnapshotResponse = client
        .get(format!("{base_url}/catalog/snapshot"))
        .bearer_auth(&dev_b.bearer_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(snap_after_tombstone.duplicate_ignores.is_empty());

    let tmp = TempDir::new().unwrap();
    let fresh_store = LocalStore::open(tmp.path().join("fresh.db")).unwrap();
    fresh_store
        .apply_snapshot_and_advance_seq(&snap_after_tombstone)
        .unwrap();
    assert!(fresh_store.list_duplicate_ignores().unwrap().is_empty());
}
