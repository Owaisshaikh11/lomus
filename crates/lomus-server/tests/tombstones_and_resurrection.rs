use chrono::Utc;
use lomus_core::{
    ApiErrorBody, BlobKind, CatalogDeltasResponse, CatalogEntityType, CatalogMutationsRequest,
    CatalogMutationsResponse, CatalogSnapshotResponse, ConflictKind, InitDeviceRequest,
    InitDeviceResponse, MutationItem, MutationOp, PendingBlobsResponse, Playlist,
    PlaylistMembership, PresignBlobRequest, PresignUploadResponse, PresignUploadStatus,
    PruneCatalogResponse, StageCompleteRequest, SyncConflict, Track, TrackTag,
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

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn concurrent_unseen_tag_filename_and_membership_edits_resurrect_tombstoned_entities_and_log_conflict(
    pool: PgPool,
) {
    let base_url = spawn_test_server_with_r2(pool.clone(), "resurrect-secret", None).await;
    let http = reqwest::Client::new();
    let dev_a = register_device(&http, &base_url, "resurrect-secret", "desktop-a").await;
    let dev_b = register_device(&http, &base_url, "resurrect-secret", "phone-b").await;

    let t0 = Utc::now();
    let p1_id = Uuid::new_v4();
    let p2_id = Uuid::new_v4();
    let t_tag_id = Uuid::new_v4();
    let t_name_id = Uuid::new_v4();
    let t_mem_id = Uuid::new_v4();

    let make_track = |id: Uuid, name: &str| Track {
        track_id: id,
        codec: "flac".to_string(),
        stream_hash: hex::encode(Sha256::digest(id.as_bytes())),
        byte_size: 1024,
        duration_ms: Some(120_000),
        sample_rate_hz: Some(44_100),
        channels: Some(2),
        bit_depth: Some(16),
        canonical_filename: name.to_string(),
        filename_edited_at: t0,
        filename_edited_by: dev_a.device_id,
        blob_state: "delivered".to_string(),
        date_added: t0,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    };

    let p1 = Playlist {
        playlist_id: p1_id,
        name: "Favorites".to_string(),
        name_edited_at: t0,
        name_edited_by: dev_a.device_id,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    };
    let p2 = Playlist {
        playlist_id: p2_id,
        name: "Workout".to_string(),
        name_edited_at: t0,
        name_edited_by: dev_a.device_id,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    };
    let t_tag = make_track(t_tag_id, "tag_track.flac");
    let t_name = make_track(t_name_id, "name_track.flac");
    let t_mem = make_track(t_mem_id, "mem_track.flac");

    let mk_mem = |playlist_id: Uuid, track_id: Uuid| PlaylistMembership {
        playlist_id,
        track_id,
        added_at: t0,
        added_by: dev_a.device_id,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    };
    let m_tag = mk_mem(p1_id, t_tag_id);
    let m_name = mk_mem(p1_id, t_name_id);
    let m_mem = mk_mem(p1_id, t_mem_id);

    let initial_genre = TrackTag {
        track_id: t_tag_id,
        field_name: "genre".to_string(),
        field_value: Some("Rock".to_string()),
        edited_at: t0,
        edited_by: dev_a.device_id,
        version: 1,
    };

    // Initial shared state seen by both Device A and Device B.
    http.post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![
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
                    entity_type: CatalogEntityType::Track,
                    entity_id: t_tag_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&t_tag).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::Track,
                    entity_id: t_name_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&t_name).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::Track,
                    entity_id: t_mem_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&t_mem).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{p1_id}:{t_tag_id}"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&m_tag).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{p1_id}:{t_name_id}"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&m_name).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{p1_id}:{t_mem_id}"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&m_mem).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::TrackTag,
                    entity_id: format!("{t_tag_id}:genre"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&initial_genre).unwrap(),
                },
            ],
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    let baseline: CatalogDeltasResponse = http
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

    // Device A deletes the last membership for all 3 tracks (tombstoning memberships + tracks).
    http.post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![
                MutationItem {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{p1_id}:{t_tag_id}"),
                    op: MutationOp::Tombstone,
                    base_version: 1,
                    payload: serde_json::to_value(&m_tag).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{p1_id}:{t_name_id}"),
                    op: MutationOp::Tombstone,
                    base_version: 1,
                    payload: serde_json::to_value(&m_name).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{p1_id}:{t_mem_id}"),
                    op: MutationOp::Tombstone,
                    base_version: 1,
                    payload: serde_json::to_value(&m_mem).unwrap(),
                },
            ],
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    // Offline Device B has unseen concurrent edits/additions referencing pre-tombstone base_versions:
    // 1) Tag edit on t_tag_id (genre -> "Indie", base_version=1)
    // 2) Canonical Filename edit on t_name_id (base_version=1)
    // 3) Re-adding tombstoned membership (p1, t_mem_id) with base_version=0
    //    AND adding (p2, t_mem_id) with base_version=0
    let t1 = Utc::now();
    let mut edited_tag = initial_genre;
    edited_tag.field_value = Some("Indie".to_string());
    edited_tag.edited_at = t1;
    edited_tag.edited_by = dev_b.device_id;

    let mut edited_track = t_name.clone();
    edited_track.canonical_filename = "name_track_remastered.flac".to_string();
    edited_track.filename_edited_at = t1;
    edited_track.filename_edited_by = dev_b.device_id;

    let mut readded_m_mem = m_mem.clone();
    readded_m_mem.added_at = t1;
    readded_m_mem.added_by = dev_b.device_id;

    let added_p2_mem = PlaylistMembership {
        playlist_id: p2_id,
        track_id: t_mem_id,
        added_at: t1,
        added_by: dev_b.device_id,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    };

    let res = http
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&dev_b.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![
                MutationItem {
                    entity_type: CatalogEntityType::TrackTag,
                    entity_id: format!("{t_tag_id}:genre"),
                    op: MutationOp::Upsert,
                    base_version: 1,
                    payload: serde_json::to_value(&edited_tag).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::Track,
                    entity_id: t_name_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 1,
                    payload: serde_json::to_value(&edited_track).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{p1_id}:{t_mem_id}"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&readded_m_mem).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{p2_id}:{t_mem_id}"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&added_p2_mem).unwrap(),
                },
            ],
        })
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // All 3 tracks must now be live (deleted_at IS NULL) in Postgres.
    for (label, tid) in [
        ("tag-edited", t_tag_id),
        ("filename-edited", t_name_id),
        ("membership-added", t_mem_id),
    ] {
        let deleted_at: Option<chrono::DateTime<Utc>> =
            sqlx::query_scalar!("SELECT deleted_at FROM tracks WHERE track_id = $1", tid)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert!(deleted_at.is_none(), "{label} track must be resurrected");
    }

    // Changelog since baseline must emit `MutationOp::Resurrect` and `ConflictKind::Resurrection` notices.
    let after: CatalogDeltasResponse = http
        .get(format!(
            "{base_url}/catalog/deltas?since_seq={}",
            baseline.current_seq
        ))
        .bearer_auth(&dev_a.bearer_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();

    for tid in [t_tag_id, t_name_id, t_mem_id] {
        assert!(
            after.deltas.iter().any(|d| {
                d.entity_type == CatalogEntityType::Track
                    && d.entity_id == tid.to_string()
                    && d.op == MutationOp::Resurrect
            }),
            "expected Track Resurrect delta for {tid}"
        );
    }
    assert!(after.deltas.iter().any(|d| {
        d.entity_type == CatalogEntityType::PlaylistMembership
            && d.entity_id == format!("{p1_id}:{t_mem_id}")
            && d.op == MutationOp::Resurrect
    }));

    let conflicts: Vec<SyncConflict> = after
        .deltas
        .iter()
        .filter(|d| d.entity_type == CatalogEntityType::SyncConflict)
        .map(|d| serde_json::from_value(d.payload.clone()).unwrap())
        .collect();
    assert!(
        conflicts
            .iter()
            .any(|c| c.conflict_kind == ConflictKind::Resurrection && c.track_id == Some(t_tag_id)),
        "expected Resurrection conflict notice for tag edit"
    );
    assert!(
        conflicts
            .iter()
            .any(|c| c.conflict_kind == ConflictKind::Resurrection && c.track_id == Some(t_name_id)),
        "expected Resurrection conflict notice for Canonical Filename edit"
    );
    assert!(
        conflicts
            .iter()
            .any(|c| c.conflict_kind == ConflictKind::Resurrection && c.track_id == Some(t_mem_id)),
        "expected Resurrection conflict notice for Playlist Membership addition"
    );
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn ack_gated_tombstones_prune_behind_min_pulled_seq_and_30_days_then_deltas_return_410_with_snapshot(
    pool: PgPool,
) {
    let base_url = spawn_test_server_with_r2(pool.clone(), "prune-secret", None).await;
    let http = reqwest::Client::new();
    let dev_a = register_device(&http, &base_url, "prune-secret", "desktop-a").await;
    let dev_b = register_device(&http, &base_url, "prune-secret", "laptop-b").await;
    let dev_c = register_device(&http, &base_url, "prune-secret", "phone-c").await;

    let t0 = Utc::now();
    let p_id = Uuid::new_v4();
    let t_live_id = Uuid::new_v4();
    let t_dead_id = Uuid::new_v4();
    let mk_track = |id: Uuid, name: &str| Track {
        track_id: id,
        codec: "flac".to_string(),
        stream_hash: hex::encode(Sha256::digest(id.as_bytes())),
        byte_size: 2048,
        duration_ms: Some(90_000),
        sample_rate_hz: Some(44_100),
        channels: Some(2),
        bit_depth: Some(16),
        canonical_filename: name.to_string(),
        filename_edited_at: t0,
        filename_edited_by: dev_a.device_id,
        blob_state: "delivered".to_string(),
        date_added: t0,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    };
    let playlist = Playlist {
        playlist_id: p_id,
        name: "Mix".to_string(),
        name_edited_at: t0,
        name_edited_by: dev_a.device_id,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    };
    let t_live = mk_track(t_live_id, "live.flac");
    let t_dead = mk_track(t_dead_id, "dead.flac");
    let m_live = PlaylistMembership {
        playlist_id: p_id,
        track_id: t_live_id,
        added_at: t0,
        added_by: dev_a.device_id,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    };
    let m_dead = PlaylistMembership {
        playlist_id: p_id,
        track_id: t_dead_id,
        added_at: t0,
        added_by: dev_a.device_id,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    };
    let live_tag = TrackTag {
        track_id: t_live_id,
        field_name: "title".to_string(),
        field_value: Some("Stay Alive".to_string()),
        edited_at: t0,
        edited_by: dev_a.device_id,
        version: 1,
    };

    http.post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![
                MutationItem {
                    entity_type: CatalogEntityType::Playlist,
                    entity_id: p_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&playlist).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::Track,
                    entity_id: t_live_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&t_live).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::Track,
                    entity_id: t_dead_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&t_dead).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{p_id}:{t_live_id}"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&m_live).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{p_id}:{t_dead_id}"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&m_dead).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::TrackTag,
                    entity_id: format!("{t_live_id}:title"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&live_tag).unwrap(),
                },
            ],
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    // Tombstone t_dead_id's last membership.
    let del_res: CatalogMutationsResponse = http
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![MutationItem {
                entity_type: CatalogEntityType::PlaylistMembership,
                entity_id: format!("{p_id}:{t_dead_id}"),
                op: MutationOp::Tombstone,
                base_version: 1,
                payload: serde_json::to_value(&m_dead).unwrap(),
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
    let tombstone_seq = del_res.batch_seq;

    // Device A & B acknowledge up to tombstone_seq, while Device C stays at 0.
    for dev in [&dev_a, &dev_b] {
        http.get(format!(
            "{base_url}/catalog/deltas?since_seq={tombstone_seq}"
        ))
        .bearer_auth(&dev.bearer_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    }

    // Even when older than 30 days, Device C (< tombstone_seq) must prevent pruning!
    sqlx::query!(
        "UPDATE tracks SET deleted_at = now() - interval '35 days' WHERE track_id = $1",
        t_dead_id
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query!(
        "UPDATE playlist_memberships SET deleted_at = now() - interval '35 days' WHERE track_id = $1",
        t_dead_id
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query!(
        "UPDATE catalog_changelog SET created_at = now() - interval '35 days' WHERE seq <= $1",
        tombstone_seq
    )
    .execute(&pool)
    .await
    .unwrap();

    let prune_blocked: PruneCatalogResponse = http
        .post(format!("{base_url}/catalog/prune"))
        .bearer_auth(&dev_a.bearer_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(prune_blocked.pruned_tombstones, 0);
    assert_eq!(prune_blocked.pruned_changelog_entries, 0);

    // Once Device C pulls through tombstone_seq, check the 30-day floor on a fresh tombstone too:
    let d_recent = http
        .get(format!(
            "{base_url}/catalog/deltas?since_seq={tombstone_seq}"
        ))
        .bearer_auth(&dev_c.bearer_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<CatalogDeltasResponse>()
        .await
        .unwrap();
    assert_eq!(d_recent.current_seq, tombstone_seq);

    // Add a recent (< 30 days) changelog entry after tombstone_seq so we verify 30-day floor retention.
    let recent_tag = TrackTag {
        track_id: t_live_id,
        field_name: "genre".to_string(),
        field_value: Some("Jazz".to_string()),
        edited_at: Utc::now(),
        edited_by: dev_a.device_id,
        version: 1,
    };
    let recent_res: CatalogMutationsResponse = http
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![MutationItem {
                entity_type: CatalogEntityType::TrackTag,
                entity_id: format!("{t_live_id}:genre"),
                op: MutationOp::Upsert,
                base_version: 0,
                payload: serde_json::to_value(&recent_tag).unwrap(),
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
    let latest_seq = recent_res.batch_seq;
    for dev in [&dev_a, &dev_b, &dev_c] {
        http.get(format!("{base_url}/catalog/deltas?since_seq={latest_seq}"))
            .bearer_auth(&dev.bearer_token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
    }

    // Now prune: entries <= tombstone_seq (>30 days old) and dead track tombstone must be pruned,
    // while the recent (<30 days) entry at latest_seq must be retained!
    let prune_ok: PruneCatalogResponse = http
        .post(format!("{base_url}/catalog/prune"))
        .bearer_auth(&dev_a.bearer_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(prune_ok.pruned_tombstones >= 1);
    assert!(prune_ok.pruned_changelog_entries >= 1);
    assert_eq!(prune_ok.pruned_through_seq, tombstone_seq);

    let dead_track_exists: Option<Uuid> =
        sqlx::query_scalar!("SELECT track_id FROM tracks WHERE track_id = $1", t_dead_id)
            .fetch_optional(&pool)
            .await
            .unwrap();
    assert!(
        dead_track_exists.is_none(),
        "acked Tombstone >30 days old must be purged"
    );

    // Stale cursor behind retention floor returns 410 Gone.
    let stale_resp = http
        .get(format!("{base_url}/catalog/deltas?since_seq=0"))
        .bearer_auth(&dev_c.bearer_token)
        .send()
        .await
        .unwrap();
    assert_eq!(stale_resp.status(), StatusCode::GONE);
    let err_body: ApiErrorBody = stale_resp.json().await.unwrap();
    assert_eq!(err_body.code, "changelog_pruned");

    // Cursor at exact pruned_through_seq still succeeds and returns deltas after it.
    let edge_deltas: CatalogDeltasResponse = http
        .get(format!(
            "{base_url}/catalog/deltas?since_seq={tombstone_seq}"
        ))
        .bearer_auth(&dev_c.bearer_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(edge_deltas.deltas.len(), 1);
    assert_eq!(edge_deltas.deltas[0].seq, latest_seq);

    // Snapshot returns the full live Catalog without the purged tombstoned track.
    let snapshot: CatalogSnapshotResponse = http
        .get(format!("{base_url}/catalog/snapshot"))
        .bearer_auth(&dev_c.bearer_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(snapshot.current_seq, latest_seq);
    assert_eq!(snapshot.playlists.len(), 1);
    assert_eq!(snapshot.tracks.len(), 1);
    assert_eq!(snapshot.tracks[0].track_id, t_live_id);
    assert_eq!(snapshot.playlist_memberships.len(), 1);
    assert_eq!(snapshot.track_tags.len(), 2);
}
