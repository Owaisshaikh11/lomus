use chrono::Utc;
use lomus_core::{
    ApiErrorBody, BlobKind, CatalogDeltasResponse, CatalogEntityType, CatalogMutationsRequest,
    CatalogMutationsResponse, CatalogSnapshotResponse, ConflictKind, FsOps, InitDeviceRequest,
    InitDeviceResponse, InitOptions, LocalStore, MemoryCredentialStore, MemoryDeviceDiscovery,
    MutationItem, MutationOp, PendingBlobsResponse, Playlist, PlaylistMembership,
    PresignBlobRequest, PresignUploadResponse, PresignUploadStatus, PruneCatalogResponse,
    RealFsOps, StageCompleteRequest, SyncConflict, SyncMode, SyncOptions, Track, TrackTag,
    TransferRetryPolicy, init_device, scan_library, sync_device_with_options, update_track_tags,
};
use lomus_server::r2::{R2Client, R2Config, blob_r2_key};
use lomus_server::{ServerConfig, router};
use reqwest::StatusCode;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::collections::HashMap;
use std::fs;
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tempfile::TempDir;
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

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("lomus-core")
        .join("tests")
        .join("fixtures")
        .join(name)
}

fn copy_sample_flac_with_md5(dest: &Path, md5: [u8; 16]) {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    let mut bytes = fs::read(fixture_path("sample.flac")).unwrap();
    bytes[26..42].copy_from_slice(&md5);
    fs::write(dest, bytes).unwrap();
}

struct LockableFsOps {
    locked_substr: String,
    locked: Arc<AtomicBool>,
}

impl FsOps for LockableFsOps {
    fn rename_file(&self, from: &Path, to: &Path) -> io::Result<()> {
        if (from.to_string_lossy().contains(&self.locked_substr)
            || to.to_string_lossy().contains(&self.locked_substr))
            && self.locked.load(Ordering::SeqCst)
        {
            return Err(io::Error::new(
                io::ErrorKind::ResourceBusy,
                "simulated player lock",
            ));
        }
        fs::rename(from, to)
    }

    fn rename_dir(&self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        if path.to_string_lossy().contains(&self.locked_substr)
            && self.locked.load(Ordering::SeqCst)
        {
            return Err(io::Error::new(
                io::ErrorKind::ResourceBusy,
                "simulated player lock",
            ));
        }
        fs::remove_file(path)
    }

    fn retry_delays(&self) -> Vec<Duration> {
        vec![Duration::from_millis(2), Duration::from_millis(2)]
    }
}

fn test_sync_options<'a>(
    fs_ops: &'a dyn FsOps,
    discovery: &'a MemoryDeviceDiscovery,
) -> SyncOptions<'a> {
    SyncOptions {
        fs_ops,
        discovery,
        discovery_timeout: Duration::from_millis(20),
        sync_mode: Some(SyncMode::CloudOnly),
        retry_policy: TransferRetryPolicy {
            max_attempts: 2,
            initial_backoff: Duration::from_millis(10),
            max_backoff: Duration::from_millis(50),
        },
        ..SyncOptions::default()
    }
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn e2e_multi_device_edit_wins_over_delete_resurrects_on_tag_filename_and_membership(
    pool: PgPool,
) {
    let r2_cfg = load_rustfs_r2_config();
    let base_url = spawn_test_server_with_r2(pool.clone(), "e2e-res-secret", Some(r2_cfg)).await;
    let tmp = TempDir::new().unwrap();
    let creds = MemoryCredentialStore::new();
    let discovery = MemoryDeviceDiscovery::new();

    let lib_a = tmp.path().join("lib_a");
    let lib_b = tmp.path().join("lib_b");
    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();

    init_device(
        &store_a,
        &creds,
        InitOptions {
            server_url: &base_url,
            name: "dev-a",
            platform: "linux",
            bootstrap_secret: "e2e-res-secret",
            library_root: &lib_a,
        },
    )
    .await
    .unwrap();
    init_device(
        &store_b,
        &creds,
        InitOptions {
            server_url: &base_url,
            name: "dev-b",
            platform: "linux",
            bootstrap_secret: "e2e-res-secret",
            library_root: &lib_b,
        },
    )
    .await
    .unwrap();

    // Seed two tracks on Device A and sync to Device B.
    copy_sample_flac_with_md5(&lib_a.join("Mix").join("alpha.flac"), [0x11; 16]);
    copy_sample_flac_with_md5(&lib_a.join("Mix").join("beta.flac"), [0x22; 16]);
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    // Final ack pull on A & B so server-side last_pulled_seq advances to max_seq.
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();

    assert!(lib_b.join("Mix").join("alpha.flac").exists());
    assert!(lib_b.join("Mix").join("beta.flac").exists());

    let alpha_id = store_b
        .list_tracks()
        .unwrap()
        .into_iter()
        .find(|t| t.canonical_filename == "alpha.flac")
        .unwrap()
        .track_id;
    let beta_id = store_b
        .list_tracks()
        .unwrap()
        .into_iter()
        .find(|t| t.canonical_filename == "beta.flac")
        .unwrap()
        .track_id;

    // Device A deletes both files locally and syncs (tombstoning both memberships & tracks).
    fs::remove_file(lib_a.join("Mix").join("alpha.flac")).unwrap();
    fs::remove_file(lib_a.join("Mix").join("beta.flac")).unwrap();
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();

    // Offline Device B makes concurrent unseen edits:
    // 1) Tag edit on alpha.flac (genre = "Ambient")
    // 2) Adds beta.flac into a new Playlist "Roadtrip"
    update_track_tags(
        &store_b,
        alpha_id,
        &[("genre", Some("Ambient"))],
        None,
        &RealFsOps,
    )
    .unwrap();
    copy_sample_flac_with_md5(&lib_b.join("Roadtrip").join("beta.flac"), [0x22; 16]);
    scan_library(&store_b, &lib_b).unwrap();

    // Device B syncs: edits win over delete, resurrecting alpha & beta!
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    // Final ack pull on A & B so server-side last_pulled_seq advances to max_seq.
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();

    assert!(lib_b.join("Mix").join("alpha.flac").exists());
    assert!(lib_b.join("Roadtrip").join("beta.flac").exists());
    assert!(store_b.list_local_trash().unwrap().is_empty());

    // Device A syncs and receives the resurrected tracks + visible Resurrection conflict notices.
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();

    assert!(lib_a.join("Mix").join("alpha.flac").exists());
    assert!(lib_a.join("Roadtrip").join("beta.flac").exists());
    let conflicts_a = store_a.list_sync_conflicts(false).unwrap();
    assert!(
        conflicts_a
            .iter()
            .any(|c| c.conflict_kind == ConflictKind::Resurrection && c.track_id == Some(alpha_id))
    );
    assert!(
        conflicts_a
            .iter()
            .any(|c| c.conflict_kind == ConflictKind::Resurrection && c.track_id == Some(beta_id))
    );
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn e2e_non_last_vs_last_membership_removal_trash_lock_deferral_and_30_day_purge(
    pool: PgPool,
) {
    let r2_cfg = load_rustfs_r2_config();
    let base_url = spawn_test_server_with_r2(pool.clone(), "e2e-trash-secret", Some(r2_cfg)).await;
    let tmp = TempDir::new().unwrap();
    let creds = MemoryCredentialStore::new();
    let discovery = MemoryDeviceDiscovery::new();

    let lib_a = tmp.path().join("lib_a");
    let lib_b = tmp.path().join("lib_b");
    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();

    init_device(
        &store_a,
        &creds,
        InitOptions {
            server_url: &base_url,
            name: "dev-a",
            platform: "linux",
            bootstrap_secret: "e2e-trash-secret",
            library_root: &lib_a,
        },
    )
    .await
    .unwrap();
    init_device(
        &store_b,
        &creds,
        InitOptions {
            server_url: &base_url,
            name: "dev-b",
            platform: "linux",
            bootstrap_secret: "e2e-trash-secret",
            library_root: &lib_b,
        },
    )
    .await
    .unwrap();

    // Seed same track in two Playlists on Device A and sync to Device B.
    copy_sample_flac_with_md5(&lib_a.join("Bollywood").join("shared.flac"), [0x33; 16]);
    copy_sample_flac_with_md5(&lib_a.join("Rock").join("shared.flac"), [0x33; 16]);
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    // Final ack pull on A & B so server-side last_pulled_seq advances to max_seq.
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();

    assert!(lib_b.join("Bollywood").join("shared.flac").exists());
    assert!(lib_b.join("Rock").join("shared.flac").exists());

    // 1. Remove non-last membership (Bollywood): deletes ONLY Bollywood/shared.flac on Device B.
    fs::remove_file(lib_a.join("Bollywood").join("shared.flac")).unwrap();
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    // Final ack pull on A & B so server-side last_pulled_seq advances to max_seq.
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();

    assert!(!lib_b.join("Bollywood").join("shared.flac").exists());
    assert!(lib_b.join("Rock").join("shared.flac").exists());
    assert!(store_b.list_local_trash().unwrap().is_empty());

    // 2. Remove last membership (Rock) while Device B's file is locked by player:
    //    defers to pending_fs_ops, then moves to .lomus/trash/ on unlock.
    fs::remove_file(lib_a.join("Rock").join("shared.flac")).unwrap();
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();

    let locked = Arc::new(AtomicBool::new(true));
    let lock_fs = LockableFsOps {
        locked_substr: "shared.flac".to_string(),
        locked: locked.clone(),
    };
    let locked_summary =
        sync_device_with_options(&store_b, &creds, test_sync_options(&lock_fs, &discovery))
            .await
            .unwrap();
    assert!(locked_summary.deferred_fs_ops >= 1);
    assert!(lib_b.join("Rock").join("shared.flac").exists());
    assert!(!store_b.list_pending_fs_ops().unwrap().is_empty());

    // Unlock and sync again: file moves to .lomus/trash/ and Local Scan ignores it.
    locked.store(false, Ordering::SeqCst);
    let unlocked_summary =
        sync_device_with_options(&store_b, &creds, test_sync_options(&lock_fs, &discovery))
            .await
            .unwrap();
    assert!(unlocked_summary.drained_fs_ops >= 1);
    assert!(!lib_b.join("Rock").join("shared.flac").exists());
    assert!(store_b.list_pending_fs_ops().unwrap().is_empty());

    let trash_entries = store_b.list_local_trash().unwrap();
    assert_eq!(trash_entries.len(), 1);
    let trash_abs = lib_b.join(&trash_entries[0].trash_relative_path);
    assert!(trash_abs.exists());

    // Local Scan must ignore .lomus/trash/.
    let rescan = scan_library(&store_b, &lib_b).unwrap();
    assert_eq!(rescan.scanned_files, 0);

    // 30-day purge lifecycle: retained before 30 days, purged after 30 days.
    let future_early = trash_entries[0].trashed_at + chrono::Duration::days(20);
    assert_eq!(
        store_b
            .purge_local_trash(&lib_b, &RealFsOps, future_early)
            .unwrap(),
        0
    );
    assert!(trash_abs.exists());

    let future_expired = trash_entries[0].trashed_at + chrono::Duration::days(31);
    assert_eq!(
        store_b
            .purge_local_trash(&lib_b, &RealFsOps, future_expired)
            .unwrap(),
        1
    );
    assert!(!trash_abs.exists());
    assert!(store_b.list_local_trash().unwrap().is_empty());
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn e2e_stale_cursor_410_gone_falls_back_to_snapshot_without_corrupting_local_state(
    pool: PgPool,
) {
    let r2_cfg = load_rustfs_r2_config();
    let base_url = spawn_test_server_with_r2(pool.clone(), "e2e-snap-secret", Some(r2_cfg)).await;
    let tmp = TempDir::new().unwrap();
    let creds = MemoryCredentialStore::new();
    let discovery = MemoryDeviceDiscovery::new();

    let lib_a = tmp.path().join("lib_a");
    let lib_b = tmp.path().join("lib_b");
    let lib_c = tmp.path().join("lib_c");
    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();
    let store_c = LocalStore::open(tmp.path().join("c.db")).unwrap();

    let init_a = init_device(
        &store_a,
        &creds,
        InitOptions {
            server_url: &base_url,
            name: "dev-a",
            platform: "linux",
            bootstrap_secret: "e2e-snap-secret",
            library_root: &lib_a,
        },
    )
    .await
    .unwrap();
    let init_b = init_device(
        &store_b,
        &creds,
        InitOptions {
            server_url: &base_url,
            name: "dev-b",
            platform: "linux",
            bootstrap_secret: "e2e-snap-secret",
            library_root: &lib_b,
        },
    )
    .await
    .unwrap();
    let init_c = init_device(
        &store_c,
        &creds,
        InitOptions {
            server_url: &base_url,
            name: "dev-c",
            platform: "linux",
            bootstrap_secret: "e2e-snap-secret",
            library_root: &lib_c,
        },
    )
    .await
    .unwrap();

    // All 3 devices sync keep.flac and drop.flac initially.
    copy_sample_flac_with_md5(&lib_a.join("Mix").join("keep.flac"), [0x44; 16]);
    copy_sample_flac_with_md5(&lib_a.join("Mix").join("drop.flac"), [0x55; 16]);
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    // Final ack pull on A & B so server-side last_pulled_seq advances to max_seq.
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_c, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    assert!(lib_c.join("Mix").join("keep.flac").exists());
    assert!(lib_c.join("Mix").join("drop.flac").exists());

    // Device C goes offline for >30 days; Device A deletes drop.flac and adds added_while_away.flac;
    // Device B syncs.
    fs::remove_file(lib_a.join("Mix").join("drop.flac")).unwrap();
    copy_sample_flac_with_md5(&lib_a.join("Mix").join("added_while_away.flac"), [0x66; 16]);
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    // Final ack pull on A & B so server-side last_pulled_seq advances to max_seq.
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();

    let max_seq: i64 = sqlx::query_scalar!("SELECT COALESCE(MAX(seq), 0) FROM catalog_changelog")
        .fetch_one(&pool)
        .await
        .unwrap()
        .unwrap_or(0);
    // Prune changelog past Device C's cursor (simulating >30 days offline).
    sqlx::query!(
        "UPDATE device_sync_state SET last_sync_at = now() - interval '40 days' WHERE device_id = $1",
        init_c.device_id
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query!(
        "UPDATE devices SET created_at = now() - interval '40 days' WHERE device_id = $1",
        init_c.device_id
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query!(
        "UPDATE catalog_changelog SET created_at = now() - interval '35 days' WHERE seq <= $1",
        max_seq
    )
    .execute(&pool)
    .await
    .unwrap();

    let http = reqwest::Client::new();
    let token_a = lomus_core::CredentialStore::load_token(&creds, init_a.device_id)
        .unwrap()
        .unwrap();
    let prune_res: PruneCatalogResponse = http
        .post(format!("{base_url}/catalog/prune"))
        .bearer_auth(&token_a)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(prune_res.pruned_through_seq, max_seq);
    let _ = init_b;

    // While still offline, Device C adds its own new track offline_c.flac.
    copy_sample_flac_with_md5(&lib_c.join("Mix").join("offline_c.flac"), [0x77; 16]);

    // Device C reconnects: GET /catalog/deltas returns 410 Gone, sync_device falls back cleanly
    // to GET /catalog/snapshot, moves drop.flac to .lomus/trash/, downloads added_while_away.flac,
    // and pushes offline_c.flac without corrupting local state!
    let c_sync =
        sync_device_with_options(&store_c, &creds, test_sync_options(&RealFsOps, &discovery))
            .await
            .unwrap();
    assert!(c_sync.last_pulled_seq >= max_seq);
    assert!(lib_c.join("Mix").join("keep.flac").exists());
    assert!(!lib_c.join("Mix").join("drop.flac").exists());
    assert!(lib_c.join("Mix").join("added_while_away.flac").exists());
    assert!(lib_c.join("Mix").join("offline_c.flac").exists());
    assert_eq!(store_c.list_local_trash().unwrap().len(), 1);

    // Device A syncs and receives Device C's offline_c.flac.
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    assert!(lib_a.join("Mix").join("offline_c.flac").exists());
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn prune_twice_preserves_tombstones_behind_offline_device_and_respects_missing_sync_state(
    pool: PgPool,
) {
    let base_url = spawn_test_server_with_r2(pool.clone(), "prune-twice-secret", None).await;
    let http = reqwest::Client::new();
    let dev_a = register_device(&http, &base_url, "prune-twice-secret", "dev-a").await;
    let dev_b = register_device(&http, &base_url, "prune-twice-secret", "dev-b").await;
    let dev_c = register_device(&http, &base_url, "prune-twice-secret", "dev-c").await;

    let now = Utc::now();
    let p_id = Uuid::new_v4();
    let t_id = Uuid::new_v4();
    let playlist = Playlist {
        playlist_id: p_id,
        name: "Archive".to_string(),
        name_edited_at: now,
        name_edited_by: dev_a.device_id,
        version: 0,
        deleted_at: None,
        deleted_by: None,
    };
    let track = Track {
        track_id: t_id,
        codec: "flac".to_string(),
        stream_hash: "prune-twice-hash".to_string(),
        byte_size: 512,
        duration_ms: Some(1000),
        sample_rate_hz: Some(44_100),
        channels: Some(2),
        bit_depth: Some(16),
        canonical_filename: "prune_target.flac".to_string(),
        filename_edited_at: now,
        filename_edited_by: dev_a.device_id,
        blob_state: "delivered".to_string(),
        date_added: now,
        version: 0,
        deleted_at: None,
        deleted_by: None,
    };
    let membership = PlaylistMembership {
        playlist_id: p_id,
        track_id: t_id,
        added_at: now,
        added_by: dev_a.device_id,
        version: 0,
        deleted_at: None,
        deleted_by: None,
    };

    let seed_resp: CatalogMutationsResponse = http
        .post(format!("{base_url}/catalog/mutations"))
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
                    entity_id: t_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&track).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{p_id}:{t_id}"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&membership).unwrap(),
                },
            ],
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let baseline_seq = seed_resp.batch_seq;

    // Device C syncs only up to baseline_seq and goes offline >30 days.
    let _: CatalogDeltasResponse = http
        .get(format!("{base_url}/catalog/deltas?since_seq=0"))
        .bearer_auth(&dev_c.bearer_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();

    // Device A deletes membership (creating tombstones at tombstone_seq > baseline_seq).
    let del_resp: CatalogMutationsResponse = http
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![MutationItem {
                entity_type: CatalogEntityType::PlaylistMembership,
                entity_id: format!("{p_id}:{t_id}"),
                op: MutationOp::Tombstone,
                base_version: 1,
                payload: serde_json::to_value(&membership).unwrap(),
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
    let tomb_seq = del_resp.batch_seq;

    // Device A & B pull and ack through tomb_seq so only Device C remains behind at baseline_seq.
    for tok in [&dev_a.bearer_token, &dev_b.bearer_token] {
        for seq in [0, tomb_seq] {
            let _: CatalogDeltasResponse = http
                .get(format!("{base_url}/catalog/deltas?since_seq={seq}"))
                .bearer_auth(tok)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
        }
    }

    // Age tombstones & Device C >30 days so changelog entries prune behind A/B, while C stays at baseline_seq.
    sqlx::query!(
        "UPDATE playlist_memberships SET deleted_at = now() - interval '40 days' WHERE playlist_id = $1",
        p_id
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query!(
        "UPDATE tracks SET deleted_at = now() - interval '40 days' WHERE track_id = $1",
        t_id
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query!(
        "UPDATE catalog_changelog SET created_at = now() - interval '40 days' WHERE seq <= $1",
        tomb_seq
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query!(
        "UPDATE device_sync_state SET last_sync_at = now() - interval '40 days' WHERE device_id = $1",
        dev_c.device_id
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query!(
        "UPDATE devices SET created_at = now() - interval '40 days' WHERE device_id = $1",
        dev_c.device_id
    )
    .execute(&pool)
    .await
    .unwrap();

    // First prune: prunes changelog through tomb_seq, preserves tombstones (pruned_tombstones == 0).
    let prune1: PruneCatalogResponse = http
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
    assert!(prune1.pruned_changelog_entries >= 1);
    assert_eq!(prune1.pruned_tombstones, 0);
    assert!(prune1.pruned_through_seq >= tomb_seq);

    // Second prune while Device C is still offline at baseline_seq: tombstones MUST STILL remain!
    let prune2: PruneCatalogResponse = http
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
    assert_eq!(
        prune2.pruned_tombstones, 0,
        "second prune must not drop unacknowledged tombstones after changelog pruning"
    );

    let live_track_rows =
        sqlx::query_scalar!("SELECT COUNT(*) FROM tracks WHERE track_id = $1", t_id)
            .fetch_one(&pool)
            .await
            .unwrap()
            .unwrap_or(0);
    assert_eq!(live_track_rows, 1);

    // Device C falls back via 410 -> snapshot -> deltas (advancing last_pulled_seq past tomb_seq).
    let deltas_gone = http
        .get(format!(
            "{base_url}/catalog/deltas?since_seq={baseline_seq}"
        ))
        .bearer_auth(&dev_c.bearer_token)
        .send()
        .await
        .unwrap();
    assert_eq!(deltas_gone.status(), StatusCode::GONE);
    let snap: CatalogSnapshotResponse = http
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
    let _: CatalogDeltasResponse = http
        .get(format!(
            "{base_url}/catalog/deltas?since_seq={}",
            snap.current_seq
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

    // Now even a Device lacking a device_sync_state row keeps min_all_devices_seq = 0 (LEFT JOIN safety).
    let dev_no_state = Uuid::new_v4();
    sqlx::query!(
        "INSERT INTO devices (device_id, name, platform, token_hash) VALUES ($1, 'orphan', 'linux', 'orphan-hash')",
        dev_no_state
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

    // Once that device is revoked, all active devices are past tomb_seq -> tombstones prune!
    sqlx::query!(
        "UPDATE devices SET revoked_at = now() WHERE device_id = $1",
        dev_no_state
    )
    .execute(&pool)
    .await
    .unwrap();
    let prune3: PruneCatalogResponse = http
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
    assert!(prune3.pruned_tombstones >= 2);
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn same_value_concurrent_edits_and_lww_resurrection_conflicts_and_indirect_case_collision(
    pool: PgPool,
) {
    let r2_cfg = load_rustfs_r2_config();
    let base_url = spawn_test_server_with_r2(pool.clone(), "same-val-secret", Some(r2_cfg)).await;
    let http = reqwest::Client::new();
    let dev_a = register_device(&http, &base_url, "same-val-secret", "dev-a").await;
    let dev_b = register_device(&http, &base_url, "same-val-secret", "dev-b").await;

    let t0 = Utc::now() - chrono::Duration::minutes(10);
    let p_id = Uuid::new_v4();
    let t_same_id = Uuid::new_v4();
    let t_tag_lww_id = Uuid::new_v4();

    let playlist = Playlist {
        playlist_id: p_id,
        name: "Morning".to_string(),
        name_edited_at: t0,
        name_edited_by: dev_a.device_id,
        version: 0,
        deleted_at: None,
        deleted_by: None,
    };
    let make_track = |id: Uuid, name: &str, hash: &str| Track {
        track_id: id,
        codec: "flac".to_string(),
        stream_hash: hash.to_string(),
        byte_size: 256,
        duration_ms: Some(1000),
        sample_rate_hz: Some(44_100),
        channels: Some(2),
        bit_depth: Some(16),
        canonical_filename: name.to_string(),
        filename_edited_at: t0,
        filename_edited_by: dev_a.device_id,
        blob_state: "delivered".to_string(),
        date_added: t0,
        version: 0,
        deleted_at: None,
        deleted_by: None,
    };

    let t_same = make_track(t_same_id, "same_tag.flac", "h-same");
    let t_tag_lww = make_track(t_tag_lww_id, "tag_lww.flac", "h-lww");
    let m1 = PlaylistMembership {
        playlist_id: p_id,
        track_id: t_same_id,
        added_at: t0,
        added_by: dev_a.device_id,
        version: 0,
        deleted_at: None,
        deleted_by: None,
    };
    let m2 = PlaylistMembership {
        playlist_id: p_id,
        track_id: t_tag_lww_id,
        added_at: t0,
        added_by: dev_a.device_id,
        version: 0,
        deleted_at: None,
        deleted_by: None,
    };
    let tag1 = TrackTag {
        track_id: t_same_id,
        field_name: "genre".to_string(),
        field_value: Some("Rock".to_string()),
        edited_at: t0,
        edited_by: dev_a.device_id,
        version: 0,
    };
    let tag2 = TrackTag {
        track_id: t_tag_lww_id,
        field_name: "genre".to_string(),
        field_value: Some("Jazz".to_string()),
        edited_at: t0,
        edited_by: dev_a.device_id,
        version: 0,
    };

    let seed_res: CatalogMutationsResponse = http
        .post(format!("{base_url}/catalog/mutations"))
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
                    entity_id: t_same_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&t_same).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::Track,
                    entity_id: t_tag_lww_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&t_tag_lww).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{p_id}:{t_same_id}"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&m1).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{p_id}:{t_tag_lww_id}"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&m2).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::TrackTag,
                    entity_id: format!("{t_same_id}:genre"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&tag1).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::TrackTag,
                    entity_id: format!("{t_tag_lww_id}:genre"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&tag2).unwrap(),
                },
            ],
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();

    // Re-adding an already-live membership hits KeptExisting with no conflicts or follow-ups;
    // batch_seq must equal the current catalog seq rather than pruned_through_seq (0).
    let noop_res: CatalogMutationsResponse = http
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&dev_b.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![MutationItem {
                entity_type: CatalogEntityType::PlaylistMembership,
                entity_id: format!("{p_id}:{t_same_id}"),
                op: MutationOp::Upsert,
                base_version: 0,
                payload: serde_json::to_value(&m1).unwrap(),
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
    assert!(seed_res.batch_seq > 0);
    assert_eq!(noop_res.batch_seq, seed_res.batch_seq);
    assert_eq!(noop_res.applied[0].seq, seed_res.batch_seq);

    // Device A updates both tags to new values + renames Playlist with newer timestamp, then tombstones both.
    let t1 = t0 + chrono::Duration::seconds(30);
    let tag1_a = TrackTag {
        field_value: Some("Indie".to_string()),
        edited_at: t1,
        ..tag1.clone()
    };
    let tag2_a = TrackTag {
        field_value: Some("Fusion".to_string()),
        edited_at: t1,
        ..tag2.clone()
    };
    let playlist_a = Playlist {
        name: "Evening".to_string(),
        name_edited_at: t1,
        ..playlist.clone()
    };
    http.post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![
                MutationItem {
                    entity_type: CatalogEntityType::TrackTag,
                    entity_id: format!("{t_same_id}:genre"),
                    op: MutationOp::Upsert,
                    base_version: 1,
                    payload: serde_json::to_value(&tag1_a).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::TrackTag,
                    entity_id: format!("{t_tag_lww_id}:genre"),
                    op: MutationOp::Upsert,
                    base_version: 1,
                    payload: serde_json::to_value(&tag2_a).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::Playlist,
                    entity_id: p_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 1,
                    payload: serde_json::to_value(&playlist_a).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{p_id}:{t_same_id}"),
                    op: MutationOp::Tombstone,
                    base_version: 1,
                    payload: serde_json::to_value(&m1).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{p_id}:{t_tag_lww_id}"),
                    op: MutationOp::Tombstone,
                    base_version: 1,
                    payload: serde_json::to_value(&m2).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::Playlist,
                    entity_id: p_id.to_string(),
                    op: MutationOp::Tombstone,
                    base_version: 2,
                    payload: serde_json::to_value(&playlist_a).unwrap(),
                },
            ],
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    // Offline Device B (at t0/v1) edits:
    // - tag1 -> "Indie" (SAME value as tombstoned v2! Must STILL resurrect t_same_id!)
    // - tag2 -> "Bebop" at older timestamp than t1 (loses LWW, must STILL resurrect t_tag_lww_id AND log BOTH Resurrection + LwwCollision!)
    // - playlist -> "Dawn" at older timestamp than t1 (loses LWW, preserves "Evening" while resurrecting!)
    let t_older = t0 + chrono::Duration::seconds(10);
    let tag1_b = TrackTag {
        field_value: Some("Indie".to_string()),
        edited_at: t_older,
        edited_by: dev_b.device_id,
        ..tag1.clone()
    };
    let tag2_b = TrackTag {
        field_value: Some("Bebop".to_string()),
        edited_at: t_older,
        edited_by: dev_b.device_id,
        ..tag2.clone()
    };
    let playlist_b = Playlist {
        name: "Dawn".to_string(),
        name_edited_at: t_older,
        name_edited_by: dev_b.device_id,
        ..playlist.clone()
    };
    let res_deltas_before: CatalogDeltasResponse = http
        .get(format!("{base_url}/catalog/deltas?since_seq=0"))
        .bearer_auth(&dev_a.bearer_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    http.post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&dev_b.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![
                MutationItem {
                    entity_type: CatalogEntityType::TrackTag,
                    entity_id: format!("{t_same_id}:genre"),
                    op: MutationOp::Upsert,
                    base_version: 1,
                    payload: serde_json::to_value(&tag1_b).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::TrackTag,
                    entity_id: format!("{t_tag_lww_id}:genre"),
                    op: MutationOp::Upsert,
                    base_version: 1,
                    payload: serde_json::to_value(&tag2_b).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::Playlist,
                    entity_id: p_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 1,
                    payload: serde_json::to_value(&playlist_b).unwrap(),
                },
            ],
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    // Verify both tracks & playlist are live again and Playlist kept LWW winner "Evening".
    let t_same_del: Option<chrono::DateTime<Utc>> = sqlx::query_scalar!(
        "SELECT deleted_at FROM tracks WHERE track_id = $1",
        t_same_id
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let t_lww_del: Option<chrono::DateTime<Utc>> = sqlx::query_scalar!(
        "SELECT deleted_at FROM tracks WHERE track_id = $1",
        t_tag_lww_id
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let p_row = sqlx::query!(
        "SELECT name, deleted_at FROM playlists WHERE playlist_id = $1",
        p_id
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(t_same_del.is_none());
    assert!(t_lww_del.is_none());
    assert!(p_row.deleted_at.is_none());
    assert_eq!(p_row.name, "Evening");

    let after_deltas: CatalogDeltasResponse = http
        .get(format!(
            "{base_url}/catalog/deltas?since_seq={}",
            res_deltas_before.current_seq
        ))
        .bearer_auth(&dev_a.bearer_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let conflicts: Vec<SyncConflict> = after_deltas
        .deltas
        .iter()
        .filter(|d| d.entity_type == CatalogEntityType::SyncConflict)
        .map(|d| serde_json::from_value(d.payload.clone()).unwrap())
        .collect();
    assert!(
        conflicts
            .iter()
            .any(|c| c.conflict_kind == ConflictKind::Resurrection && c.track_id == Some(t_same_id))
    );
    assert!(
        conflicts
            .iter()
            .any(|c| c.conflict_kind == ConflictKind::Resurrection
                && c.track_id == Some(t_tag_lww_id))
    );
    assert!(
        conflicts
            .iter()
            .any(|c| c.conflict_kind == ConflictKind::LwwCollision
                && c.track_id == Some(t_tag_lww_id))
    );
    assert!(
        conflicts
            .iter()
            .any(|c| c.conflict_kind == ConflictKind::LwwCollision && c.playlist_id == Some(p_id))
    );

    // Part 2: E2E indirect 409 case_collision on TrackTag resurrection recovers cleanly via disambiguation!
    let tmp = TempDir::new().unwrap();
    let creds = MemoryCredentialStore::new();
    let discovery = MemoryDeviceDiscovery::new();
    let lib_c = tmp.path().join("lib_c");
    let lib_d = tmp.path().join("lib_d");
    let store_c = LocalStore::open(tmp.path().join("c.db")).unwrap();
    let store_d = LocalStore::open(tmp.path().join("d.db")).unwrap();
    for (st, name, lib) in [(&store_c, "dev-c", &lib_c), (&store_d, "dev-d", &lib_d)] {
        init_device(
            st,
            &creds,
            InitOptions {
                server_url: &base_url,
                name,
                platform: "linux",
                bootstrap_secret: "same-val-secret",
                library_root: lib,
            },
        )
        .await
        .unwrap();
    }
    copy_sample_flac_with_md5(&lib_c.join("Mix").join("collide.flac"), [0x77; 16]);
    sync_device_with_options(&store_c, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_d, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();

    let t_orig_id = store_d
        .list_tracks()
        .unwrap()
        .into_iter()
        .find(|t| t.canonical_filename == "collide.flac")
        .unwrap()
        .track_id;

    // Device C deletes old `collide.flac` and creates a NEW distinct track also named `collide.flac`.
    fs::remove_file(lib_c.join("Mix").join("collide.flac")).unwrap();
    sync_device_with_options(&store_c, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    copy_sample_flac_with_md5(&lib_c.join("Mix").join("collide.flac"), [0x88; 16]);
    sync_device_with_options(&store_c, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();

    // Offline Device D edits ONLY a TrackTag on old `collide.flac` (`genre = "Synth"`) then syncs.
    // Server returns 409 case_collision during resurrect_track_if_tombstoned -> client disambiguates!
    update_track_tags(
        &store_d,
        t_orig_id,
        &[("genre", Some("Synth"))],
        None,
        &RealFsOps,
    )
    .unwrap();
    sync_device_with_options(&store_d, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();

    assert!(lib_d.join("Mix").join("collide.flac").exists());
    assert!(lib_d.join("Mix").join("collide (2).flac").exists());
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn e2e_resurrection_redownload_after_trash_purge_and_multi_playlist_trash_lock_safety(
    pool: PgPool,
) {
    let r2_cfg = load_rustfs_r2_config();
    let base_url = spawn_test_server_with_r2(pool.clone(), "redown-secret", Some(r2_cfg)).await;
    let tmp = TempDir::new().unwrap();
    let creds = MemoryCredentialStore::new();
    let discovery = MemoryDeviceDiscovery::new();
    let lib_a = tmp.path().join("lib_a");
    let lib_b = tmp.path().join("lib_b");
    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();

    for (st, name, lib) in [(&store_a, "dev-a", &lib_a), (&store_b, "dev-b", &lib_b)] {
        init_device(
            st,
            &creds,
            InitOptions {
                server_url: &base_url,
                name,
                platform: "linux",
                bootstrap_secret: "redown-secret",
                library_root: lib,
            },
        )
        .await
        .unwrap();
    }

    copy_sample_flac_with_md5(&lib_a.join("Mix").join("phoenix.flac"), [0x91; 16]);
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();

    let phoenix_id = store_a
        .list_tracks()
        .unwrap()
        .into_iter()
        .find(|t| t.canonical_filename == "phoenix.flac")
        .unwrap()
        .track_id;

    // Device A tombstones phoenix.flac; Device B moves it to .lomus/trash/ and then 30-day purges it!
    fs::remove_file(lib_a.join("Mix").join("phoenix.flac")).unwrap();
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    assert_eq!(store_b.list_local_trash().unwrap().len(), 1);
    store_b
        .purge_local_trash(&lib_b, &RealFsOps, Utc::now() + chrono::Duration::days(31))
        .unwrap();
    assert!(store_b.list_local_trash().unwrap().is_empty());

    // Device C joins WHILE phoenix.flac is tombstoned (missed init_device 'pending' rows!).
    let lib_c = tmp.path().join("lib_c");
    let store_c = LocalStore::open(tmp.path().join("c.db")).unwrap();
    init_device(
        &store_c,
        &creds,
        InitOptions {
            server_url: &base_url,
            name: "dev-c",
            platform: "linux",
            bootstrap_secret: "redown-secret",
            library_root: &lib_c,
        },
    )
    .await
    .unwrap();

    // Device A brings back phoenix.flac locally (resurrecting via Track upsert / membership).
    copy_sample_flac_with_md5(&lib_a.join("Mix").join("phoenix.flac"), [0x91; 16]);
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();

    // Device A syncs again (if needed) to stage R2 for B and C, then B and C both re-download it!
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_c, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    assert!(
        lib_b.join("Mix").join("phoenix.flac").exists(),
        "previously delivered device whose trash purged must re-download after resurrection"
    );
    assert!(
        lib_c.join("Mix").join("phoenix.flac").exists(),
        "device initialized while track was tombstoned must receive blob_delivery on resurrection"
    );

    // Verify multi-playlist trash safety when first copy is locked:
    copy_sample_flac_with_md5(&lib_a.join("Extras").join("phoenix.flac"), [0x91; 16]);
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    assert!(lib_b.join("Mix").join("phoenix.flac").exists());
    assert!(lib_b.join("Extras").join("phoenix.flac").exists());

    // Tombstone both memberships on Device A.
    fs::remove_file(lib_a.join("Mix").join("phoenix.flac")).unwrap();
    fs::remove_file(lib_a.join("Extras").join("phoenix.flac")).unwrap();
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();

    // Lock "Mix/phoenix.flac" on Device B while "Extras/phoenix.flac" is unlocked!
    let locked = Arc::new(AtomicBool::new(true));
    let lock_fs = LockableFsOps {
        locked_substr: "Mix/phoenix.flac".to_string(),
        locked: locked.clone(),
    };
    let b_locked_sync =
        sync_device_with_options(&store_b, &creds, test_sync_options(&lock_fs, &discovery))
            .await
            .unwrap();
    assert!(b_locked_sync.deferred_fs_ops >= 1);
    assert!(lib_b.join("Mix").join("phoenix.flac").exists());
    assert!(!lib_b.join("Extras").join("phoenix.flac").exists());
    assert_eq!(
        store_b.list_local_trash().unwrap().len(),
        1,
        "unlocked second copy must move to .lomus/trash/ instead of being deleted when first copy is locked"
    );

    // Unlock Mix/phoenix.flac and sync: deferred MoveToTrash deletes duplicate Mix/phoenix.flac safely.
    locked.store(false, Ordering::SeqCst);
    let b_unlocked_sync =
        sync_device_with_options(&store_b, &creds, test_sync_options(&lock_fs, &discovery))
            .await
            .unwrap();
    assert!(b_unlocked_sync.drained_fs_ops >= 1);
    assert!(!lib_b.join("Mix").join("phoenix.flac").exists());
    assert_eq!(store_b.list_local_trash().unwrap().len(), 1);
    let _ = phoenix_id;
}

#[ignore = "requires local user music library outside workspace"]
#[sqlx::test(migrations = "../../migrations/postgres")]
async fn e2e_real_music_library_tombstone_resurrection_and_snapshot_fallback(pool: PgPool) {
    let music_root = PathBuf::from("/home/owaiss/Music/Owaiss Music");
    assert!(
        music_root.exists(),
        "expected user music library at {}",
        music_root.display()
    );

    let r2_cfg = load_rustfs_r2_config();
    let base_url = spawn_test_server_with_r2(pool.clone(), "real-music-secret", Some(r2_cfg)).await;
    let tmp = TempDir::new().unwrap();
    let creds = MemoryCredentialStore::new();
    let discovery = MemoryDeviceDiscovery::new();

    let lib_a = tmp.path().join("lib_a");
    let lib_b = tmp.path().join("lib_b");
    let lib_c = tmp.path().join("lib_c");
    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();
    let store_c = LocalStore::open(tmp.path().join("c.db")).unwrap();

    for (store, name, lib) in [
        (&store_a, "dev-a", &lib_a),
        (&store_b, "dev-b", &lib_b),
        (&store_c, "dev-c", &lib_c),
    ] {
        init_device(
            store,
            &creds,
            InitOptions {
                server_url: &base_url,
                name,
                platform: "linux",
                bootstrap_secret: "real-music-secret",
                library_root: lib,
            },
        )
        .await
        .unwrap();
    }

    let copy_real = |src_playlist: &str, src_file: &str, dst_playlist: &str, dst_file: &str| {
        let src = music_root.join(src_playlist).join(src_file);
        let dst = lib_a.join(dst_playlist).join(dst_file);
        fs::create_dir_all(dst.parent().unwrap()).unwrap();
        fs::copy(&src, &dst).unwrap();
    };

    // Real multi-MB FLACs from the user's playlists:
    // 1) Next Shuffle track placed in both "Next Shuffle" and "Bollywood stuff"
    copy_real(
        "Next Shuffle",
        "01 - Loi - Blinding Lights.flac",
        "Next Shuffle",
        "01 - Loi - Blinding Lights.flac",
    );
    copy_real(
        "Next Shuffle",
        "01 - Loi - Blinding Lights.flac",
        "Bollywood stuff",
        "01 - Loi - Blinding Lights.flac",
    );
    // 2) Rock and Metal track
    copy_real(
        "Rock and Metal",
        "blink-182 - What's My Age Again_.flac",
        "Rock and Metal",
        "blink-182 - What's My Age Again_.flac",
    );
    // 3) Bollywood stuff track
    copy_real(
        "Bollywood stuff",
        "Anuv Jain - Husn.flac",
        "Bollywood stuff",
        "Anuv Jain - Husn.flac",
    );

    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_c, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();

    // Non-last membership deletion: remove Blinding Lights from Bollywood stuff only.
    fs::remove_file(
        lib_a
            .join("Bollywood stuff")
            .join("01 - Loi - Blinding Lights.flac"),
    )
    .unwrap();
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    assert!(
        !lib_b
            .join("Bollywood stuff")
            .join("01 - Loi - Blinding Lights.flac")
            .exists()
    );
    assert!(
        lib_b
            .join("Next Shuffle")
            .join("01 - Loi - Blinding Lights.flac")
            .exists()
    );
    assert!(store_b.list_local_trash().unwrap().is_empty());

    // Edit-wins-over-delete resurrection on blink-182 track:
    let blink_id = store_b
        .list_tracks()
        .unwrap()
        .into_iter()
        .find(|t| t.canonical_filename == "blink-182 - What's My Age Again_.flac")
        .unwrap()
        .track_id;
    fs::remove_file(
        lib_a
            .join("Rock and Metal")
            .join("blink-182 - What's My Age Again_.flac"),
    )
    .unwrap();
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();

    update_track_tags(
        &store_b,
        blink_id,
        &[("genre", Some("Pop Punk"))],
        None,
        &RealFsOps,
    )
    .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    assert!(
        lib_a
            .join("Rock and Metal")
            .join("blink-182 - What's My Age Again_.flac")
            .exists()
    );
    assert!(
        store_a
            .list_sync_conflicts(false)
            .unwrap()
            .iter()
            .any(|c| c.conflict_kind == ConflictKind::Resurrection && c.track_id == Some(blink_id))
    );

    // Last-membership deletion on Husn + >30-day changelog pruning + 410 Gone snapshot fallback on Device C:
    fs::remove_file(lib_a.join("Bollywood stuff").join("Anuv Jain - Husn.flac")).unwrap();
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();

    assert_eq!(store_b.list_local_trash().unwrap().len(), 1);
    assert!(
        !lib_b
            .join("Bollywood stuff")
            .join("Anuv Jain - Husn.flac")
            .exists()
    );

    let dev_c_id = store_c.get_device_id().unwrap().unwrap();
    let max_seq: i64 = sqlx::query_scalar!("SELECT COALESCE(MAX(seq), 0) FROM catalog_changelog")
        .fetch_one(&pool)
        .await
        .unwrap()
        .unwrap_or(0);
    sqlx::query!(
        "UPDATE device_sync_state SET last_sync_at = now() - interval '40 days' WHERE device_id = $1",
        dev_c_id
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query!(
        "UPDATE devices SET created_at = now() - interval '40 days' WHERE device_id = $1",
        dev_c_id
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query!(
        "UPDATE catalog_changelog SET created_at = now() - interval '35 days' WHERE seq <= $1",
        max_seq
    )
    .execute(&pool)
    .await
    .unwrap();

    let dev_a_id = store_a.get_device_id().unwrap().unwrap();
    let token_a = lomus_core::CredentialStore::load_token(&creds, dev_a_id)
        .unwrap()
        .unwrap();
    reqwest::Client::new()
        .post(format!("{base_url}/catalog/prune"))
        .bearer_auth(&token_a)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    let c_sync =
        sync_device_with_options(&store_c, &creds, test_sync_options(&RealFsOps, &discovery))
            .await
            .unwrap();
    assert!(c_sync.last_pulled_seq >= max_seq);
    assert!(
        !lib_c
            .join("Bollywood stuff")
            .join("Anuv Jain - Husn.flac")
            .exists()
    );
    assert_eq!(store_c.list_local_trash().unwrap().len(), 1);
    assert!(
        lib_c
            .join("Rock and Metal")
            .join("blink-182 - What's My Age Again_.flac")
            .exists()
    );
}
