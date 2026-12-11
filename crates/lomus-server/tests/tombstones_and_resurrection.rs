use chrono::Utc;
use lomus_core::{
    BlobKind, CatalogDeltasResponse, CatalogEntityType, CatalogMutationsRequest,
    CatalogMutationsResponse, InitDeviceRequest, InitDeviceResponse, MutationItem, MutationOp,
    PendingBlobsResponse, Playlist, PlaylistMembership, PresignBlobRequest, PresignUploadResponse,
    PresignUploadStatus, StageCompleteRequest, Track,
};
use lomus_server::r2::{R2Client, R2Config, blob_r2_key};
use lomus_server::{ServerConfig, router};
use reqwest::StatusCode;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::collections::HashMap;
use std::net::SocketAddr;
use tokio::net::TcpListener;
use uuid::Uuid;

async fn spawn_test_server_with_r2(
    pool: PgPool,
    bootstrap_secret: &str,
    r2: Option<R2Config>,
) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr: SocketAddr = listener.local_addr().unwrap();
    let app = router(
        pool,
        ServerConfig {
            bootstrap_secret: bootstrap_secret.to_string(),
            r2,
        },
    );
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}")
}

fn load_rustfs_r2_config() -> R2Config {
    if let Some(cfg) = R2Config::from_env().unwrap() {
        return cfg;
    }
    let env_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join(".env");
    let raw = std::fs::read_to_string(&env_path)
        .expect(".env or LOMUS_R2_* env vars required for RustFS S3 tests");
    let mut vars = HashMap::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            vars.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    R2Config {
        endpoint: vars["LOMUS_R2_ENDPOINT"].clone(),
        bucket: vars["LOMUS_R2_BUCKET"].clone(),
        region: vars
            .get("LOMUS_R2_REGION")
            .cloned()
            .unwrap_or_else(|| "us-east-1".to_string()),
        access_key_id: vars["LOMUS_R2_ACCESS_KEY_ID"].clone(),
        secret_access_key: vars["LOMUS_R2_SECRET_ACCESS_KEY"].clone(),
        path_style: vars.get("LOMUS_R2_PATH_STYLE").is_none_or(|v| v == "true"),
        max_bucket_bytes: 8_500_000_000,
        presign_ttl_secs: 300,
        evict_ttl_secs: 604_800,
        presign_rate_limit: 60,
        presign_rate_window_secs: 60,
    }
}

async fn register_device(
    http: &reqwest::Client,
    base_url: &str,
    bootstrap_secret: &str,
    name: &str,
) -> InitDeviceResponse {
    http.post(format!("{base_url}/devices/init"))
        .json(&InitDeviceRequest {
            name: name.to_string(),
            platform: "linux".to_string(),
            bootstrap_secret: bootstrap_secret.to_string(),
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

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn membership_tombstone_deletes_only_membership_until_last_membership_tombstones_track_and_cleans_r2(
    pool: PgPool,
) {
    let r2_cfg = load_rustfs_r2_config();
    let r2_client = R2Client::new(r2_cfg.clone()).unwrap();
    let base_url = spawn_test_server_with_r2(pool.clone(), "tombstone-secret", Some(r2_cfg)).await;
    let http = reqwest::Client::new();

    let dev_a = register_device(&http, &base_url, "tombstone-secret", "desktop-a").await;
    let dev_b = register_device(&http, &base_url, "tombstone-secret", "phone-b").await;

    let now = Utc::now();
    let track_id = Uuid::new_v4();
    let p1_id = Uuid::new_v4();
    let p2_id = Uuid::new_v4();
    let payload_bytes = format!("flac-bytes-{}", track_id).into_bytes();
    let stream_hash = hex::encode(Sha256::digest(&payload_bytes));

    let track = Track {
        track_id,
        codec: "flac".to_string(),
        stream_hash: stream_hash.clone(),
        byte_size: payload_bytes.len() as i64,
        duration_ms: Some(120_000),
        sample_rate_hz: Some(44_100),
        channels: Some(2),
        bit_depth: Some(16),
        canonical_filename: format!("Track-{track_id}.flac"),
        filename_edited_at: now,
        filename_edited_by: dev_a.device_id,
        blob_state: "pending".to_string(),
        date_added: now,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    };
    let p1 = Playlist {
        playlist_id: p1_id,
        name: "Roadtrip".to_string(),
        name_edited_at: now,
        name_edited_by: dev_a.device_id,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    };
    let p2 = Playlist {
        playlist_id: p2_id,
        name: "Chill".to_string(),
        name_edited_at: now,
        name_edited_by: dev_a.device_id,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    };
    let m1 = PlaylistMembership {
        playlist_id: p1_id,
        track_id,
        added_at: now,
        added_by: dev_a.device_id,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    };
    let m2 = PlaylistMembership {
        playlist_id: p2_id,
        track_id,
        added_at: now,
        added_by: dev_a.device_id,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    };

    http.post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![
                MutationItem {
                    entity_type: CatalogEntityType::Track,
                    entity_id: track_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&track).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::Playlist,
                    entity_id: p1_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&p1).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::Playlist,
                    entity_id: p2_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&p2).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{p1_id}:{track_id}"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&m1).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{p2_id}:{track_id}"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&m2).unwrap(),
                },
            ],
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    // Stage the track blob in RustFS R2 so we can verify immediate cleanup on Track Tombstone.
    let presign: PresignUploadResponse = http
        .post(format!("{base_url}/blobs/presign-upload"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&PresignBlobRequest {
            blob_kind: BlobKind::Track,
            blob_id: track_id.to_string(),
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(presign.status, PresignUploadStatus::UploadRequired);
    let upload_url = presign.upload_url.unwrap();
    let staged_r2_key = presign.r2_key.unwrap();
    http.put(&upload_url)
        .body(payload_bytes.clone())
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    http.post(format!("{base_url}/blobs/stage-complete"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&StageCompleteRequest {
            blob_kind: BlobKind::Track,
            blob_id: track_id.to_string(),
            r2_key: staged_r2_key,
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    let r2_key = blob_r2_key(BlobKind::Track, &track_id.to_string());
    assert!(
        r2_client.head_object(&r2_key).await.unwrap().is_some(),
        "staged R2 object should exist before last-membership tombstone"
    );

    // 1. Tombstone non-last membership (P1, T): track must stay live and R2 object must stay staged.
    let del_m1_resp = http
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![MutationItem {
                entity_type: CatalogEntityType::PlaylistMembership,
                entity_id: format!("{p1_id}:{track_id}"),
                op: MutationOp::Tombstone,
                base_version: 1,
                payload: serde_json::to_value(&PlaylistMembership {
                    deleted_at: Some(Utc::now()),
                    deleted_by: Some(dev_a.device_id),
                    ..m1.clone()
                })
                .unwrap(),
            }],
        })
        .send()
        .await
        .unwrap();
    assert_eq!(del_m1_resp.status(), StatusCode::OK);
    let del_m1_body: CatalogMutationsResponse = del_m1_resp.json().await.unwrap();
    assert_eq!(del_m1_body.applied.len(), 1);
    assert_eq!(del_m1_body.applied[0].new_version, 2);

    let track_deleted_after_m1: Option<chrono::DateTime<Utc>> = sqlx::query_scalar!(
        "SELECT deleted_at FROM tracks WHERE track_id = $1",
        track_id
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        track_deleted_after_m1.is_none(),
        "Track must remain live when another Playlist Membership exists"
    );
    assert!(
        r2_client.head_object(&r2_key).await.unwrap().is_some(),
        "R2 object must stay staged while Track has live memberships"
    );

    // 2. Tombstone last membership (P2, T): must also tombstone Track T and delete staged R2 blob.
    let del_m2_resp = http
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![MutationItem {
                entity_type: CatalogEntityType::PlaylistMembership,
                entity_id: format!("{p2_id}:{track_id}"),
                op: MutationOp::Tombstone,
                base_version: 1,
                payload: serde_json::to_value(&PlaylistMembership {
                    deleted_at: Some(Utc::now()),
                    deleted_by: Some(dev_a.device_id),
                    ..m2.clone()
                })
                .unwrap(),
            }],
        })
        .send()
        .await
        .unwrap();
    assert_eq!(del_m2_resp.status(), StatusCode::OK);

    let track_deleted_after_m2: Option<chrono::DateTime<Utc>> = sqlx::query_scalar!(
        "SELECT deleted_at FROM tracks WHERE track_id = $1",
        track_id
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        track_deleted_after_m2.is_some(),
        "Track must be tombstoned when its last Playlist Membership is removed"
    );

    let staged_count: i64 = sqlx::query_scalar!(
        "SELECT COUNT(*) FROM r2_staged_blobs WHERE blob_kind = 'track' AND blob_id = $1",
        track_id.to_string()
    )
    .fetch_one(&pool)
    .await
    .unwrap()
    .unwrap_or(0);
    assert_eq!(staged_count, 0, "r2_staged_blobs row must be removed");
    assert!(
        r2_client.head_object(&r2_key).await.unwrap().is_none(),
        "staged R2 object must be deleted immediately on Track Tombstone"
    );

    // Device B deltas must include both playlist_membership tombstones and the automatic track tombstone.
    let deltas: CatalogDeltasResponse = http
        .get(format!("{base_url}/catalog/deltas?since_seq=0"))
        .bearer_auth(&dev_b.bearer_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(deltas.deltas.iter().any(|d| {
        d.entity_type == CatalogEntityType::PlaylistMembership
            && d.entity_id == format!("{p2_id}:{track_id}")
            && d.op == MutationOp::Tombstone
    }));
    assert!(deltas.deltas.iter().any(|d| {
        d.entity_type == CatalogEntityType::Track
            && d.entity_id == track_id.to_string()
            && d.op == MutationOp::Tombstone
    }));

    // Device B must no longer see the tombstoned Track as pending download.
    let pending: PendingBlobsResponse = http
        .get(format!("{base_url}/blobs/pending"))
        .bearer_auth(&dev_b.bearer_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        !pending
            .pending
            .iter()
            .any(|p| p.blob_id == track_id.to_string()),
        "tombstoned Track must not appear in pending downloads"
    );
}
