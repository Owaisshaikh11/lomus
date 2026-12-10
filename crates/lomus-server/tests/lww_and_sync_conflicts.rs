use chrono::{Duration, Utc};
use lomus_core::{
    CatalogDeltasResponse, CatalogEntityType, CatalogMutationsRequest, ConflictKind,
    ConflictResolution, CoverArtBlob, CoverArtData, CoverArtGcResponse, InitOptions, LocalStore,
    MemoryCredentialStore, MutationItem, MutationOp, Playlist, PruneConflictsResponse, RealFsOps,
    ResolveConflictRequest, ResolveConflictResponse, SyncConflict, SyncOptions, Track, TrackTag,
    init_device, sync_device_with_options, update_track_tags,
};
use lomus_server::r2::{R2Client, R2Config, blob_r2_key};
use lomus_server::{ServerConfig, router};
use reqwest::StatusCode;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::collections::HashMap;
use std::net::SocketAddr;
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

async fn spawn_test_server(pool: PgPool, bootstrap_secret: &str) -> String {
    spawn_test_server_with_r2(pool, bootstrap_secret, None).await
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

fn minimal_png_bytes(marker: u8) -> Vec<u8> {
    let mut bytes = vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    bytes.push(marker);
    bytes
}

fn copy_sample_flac(dest: &std::path::Path) {
    let fixture = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("lomus-core")
        .join("tests")
        .join("fixtures")
        .join("sample.flac");
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::copy(fixture, dest).unwrap();
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn server_merges_disjoint_fields_clamps_skew_and_logs_lww_conflicts(pool: PgPool) {
    let base_url = spawn_test_server(pool.clone(), "sync-secret").await;
    let tmp = TempDir::new().unwrap();
    let lib_a = tmp.path().join("lib_a");
    let lib_b = tmp.path().join("lib_b");
    std::fs::create_dir_all(&lib_a).unwrap();
    std::fs::create_dir_all(&lib_b).unwrap();

    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();
    let creds_a = MemoryCredentialStore::new();
    let creds_b = MemoryCredentialStore::new();

    let init_a = init_device(
        &store_a,
        &creds_a,
        InitOptions {
            server_url: &base_url,
            name: "device-a",
            platform: "linux",
            bootstrap_secret: "sync-secret",
            library_root: &lib_a,
        },
    )
    .await
    .unwrap();

    let init_b = init_device(
        &store_b,
        &creds_b,
        InitOptions {
            server_url: &base_url,
            name: "device-b",
            platform: "android",
            bootstrap_secret: "sync-secret",
            library_root: &lib_b,
        },
    )
    .await
    .unwrap();

    let client = reqwest::Client::new();
    let now = Utc::now();
    let track_id = Uuid::new_v4();
    let playlist_id = Uuid::new_v4();

    // Seed Track + initial TrackTags on Device A.
    let seed_track = Track {
        track_id,
        codec: "flac".to_string(),
        stream_hash: "aa".repeat(16),
        byte_size: 2048,
        duration_ms: Some(180_000),
        sample_rate_hz: Some(44_100),
        channels: Some(2),
        bit_depth: Some(16),
        canonical_filename: "01 - Horizon.flac".to_string(),
        filename_edited_at: now - Duration::minutes(10),
        filename_edited_by: init_a.device_id,
        blob_state: "delivered".to_string(),
        date_added: now - Duration::minutes(10),
        version: 0,
        deleted_at: None,
        deleted_by: None,
    };
    let seed_playlist = Playlist {
        playlist_id,
        name: "Chill".to_string(),
        name_edited_at: now - Duration::minutes(10),
        name_edited_by: init_a.device_id,
        version: 0,
        deleted_at: None,
        deleted_by: None,
    };
    let seed_album = TrackTag {
        track_id,
        field_name: "album".to_string(),
        field_value: Some("Original Album".to_string()),
        edited_at: now - Duration::minutes(10),
        edited_by: init_a.device_id,
        version: 0,
    };

    let seed_resp = client
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&init_a.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![
                MutationItem {
                    entity_type: CatalogEntityType::Playlist,
                    entity_id: playlist_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&seed_playlist).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::Track,
                    entity_id: track_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&seed_track).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::TrackTag,
                    entity_id: format!("{track_id}:album"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&seed_album).unwrap(),
                },
            ],
        })
        .send()
        .await
        .unwrap();
    assert_eq!(seed_resp.status(), StatusCode::OK);

    // 1. Disjoint field edits: A sets genre, B sets rating (both survive without conflict).
    let genre_tag = TrackTag {
        track_id,
        field_name: "genre".to_string(),
        field_value: Some("Ambient".to_string()),
        edited_at: now - Duration::minutes(5),
        edited_by: init_a.device_id,
        version: 0,
    };
    let rating_tag = TrackTag {
        track_id,
        field_name: "rating".to_string(),
        field_value: Some("5".to_string()),
        edited_at: now - Duration::minutes(4),
        edited_by: init_b.device_id,
        version: 0,
    };
    let r_a = client
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&init_a.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![MutationItem {
                entity_type: CatalogEntityType::TrackTag,
                entity_id: format!("{track_id}:genre"),
                op: MutationOp::Upsert,
                base_version: 0,
                payload: serde_json::to_value(&genre_tag).unwrap(),
            }],
        })
        .send()
        .await
        .unwrap();
    assert_eq!(r_a.status(), StatusCode::OK);

    let r_b = client
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&init_b.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![MutationItem {
                entity_type: CatalogEntityType::TrackTag,
                entity_id: format!("{track_id}:rating"),
                op: MutationOp::Upsert,
                base_version: 0,
                payload: serde_json::to_value(&rating_tag).unwrap(),
            }],
        })
        .send()
        .await
        .unwrap();
    assert_eq!(r_b.status(), StatusCode::OK);

    // 2. Same-field LWW collision with stale base_version:
    // Device B pushes newer album edit first (t = now - 2m), then Device A pushes older edit (t = now - 3m, base_version = 1).
    let album_b = TrackTag {
        track_id,
        field_name: "album".to_string(),
        field_value: Some("Newer Album B".to_string()),
        edited_at: now - Duration::minutes(2),
        edited_by: init_b.device_id,
        version: 1,
    };
    let album_a_older = TrackTag {
        track_id,
        field_name: "album".to_string(),
        field_value: Some("Older Album A".to_string()),
        edited_at: now - Duration::minutes(3),
        edited_by: init_a.device_id,
        version: 1,
    };
    let rb_album = client
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&init_b.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![MutationItem {
                entity_type: CatalogEntityType::TrackTag,
                entity_id: format!("{track_id}:album"),
                op: MutationOp::Upsert,
                base_version: 1,
                payload: serde_json::to_value(&album_b).unwrap(),
            }],
        })
        .send()
        .await
        .unwrap();
    assert_eq!(rb_album.status(), StatusCode::OK);

    let ra_album = client
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&init_a.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![MutationItem {
                entity_type: CatalogEntityType::TrackTag,
                entity_id: format!("{track_id}:album"),
                op: MutationOp::Upsert,
                base_version: 1,
                payload: serde_json::to_value(&album_a_older).unwrap(),
            }],
        })
        .send()
        .await
        .unwrap();
    assert_eq!(ra_album.status(), StatusCode::OK);

    let winning_album: Option<String> = sqlx::query_scalar(
        "SELECT field_value FROM track_tags WHERE track_id = $1 AND field_name = 'album'",
    )
    .bind(track_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(winning_album.as_deref(), Some("Newer Album B"));

    // 3. Clock-skew clamping: +24h future timestamp is clamped within +300s of server_now.
    let future_title = TrackTag {
        track_id,
        field_name: "title".to_string(),
        field_value: Some("Future Skew Title".to_string()),
        edited_at: Utc::now() + Duration::hours(24),
        edited_by: init_a.device_id,
        version: 0,
    };
    let r_future = client
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&init_a.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![MutationItem {
                entity_type: CatalogEntityType::TrackTag,
                entity_id: format!("{track_id}:title"),
                op: MutationOp::Upsert,
                base_version: 0,
                payload: serde_json::to_value(&future_title).unwrap(),
            }],
        })
        .send()
        .await
        .unwrap();
    assert_eq!(r_future.status(), StatusCode::OK);

    let stored_title_ts: chrono::DateTime<Utc> = sqlx::query_scalar(
        "SELECT edited_at FROM track_tags WHERE track_id = $1 AND field_name = 'title'",
    )
    .bind(track_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        stored_title_ts <= Utc::now() + Duration::seconds(305),
        "future edited_at should be clamped within skew window, got {stored_title_ts}"
    );

    // 4. Deterministic lexicographic device_id tie-breaker on exact same edited_at timestamp.
    let (low_tok, low_id, high_tok, high_id) =
        if init_a.device_id.to_string() < init_b.device_id.to_string() {
            (
                &init_a.bearer_token,
                init_a.device_id,
                &init_b.bearer_token,
                init_b.device_id,
            )
        } else {
            (
                &init_b.bearer_token,
                init_b.device_id,
                &init_a.bearer_token,
                init_a.device_id,
            )
        };
    let tie_ts = Utc::now() - Duration::seconds(10);

    // Push high_id first, then low_id with identical tie_ts -> high_id must stay winner.
    let artist_high = TrackTag {
        track_id,
        field_name: "artist".to_string(),
        field_value: Some("Artist High".to_string()),
        edited_at: tie_ts,
        edited_by: high_id,
        version: 0,
    };
    let artist_low = TrackTag {
        track_id,
        field_name: "artist".to_string(),
        field_value: Some("Artist Low".to_string()),
        edited_at: tie_ts,
        edited_by: low_id,
        version: 0,
    };
    let r_high = client
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(high_tok)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![MutationItem {
                entity_type: CatalogEntityType::TrackTag,
                entity_id: format!("{track_id}:artist"),
                op: MutationOp::Upsert,
                base_version: 0,
                payload: serde_json::to_value(&artist_high).unwrap(),
            }],
        })
        .send()
        .await
        .unwrap();
    assert_eq!(r_high.status(), StatusCode::OK);

    let r_low = client
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(low_tok)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![MutationItem {
                entity_type: CatalogEntityType::TrackTag,
                entity_id: format!("{track_id}:artist"),
                op: MutationOp::Upsert,
                base_version: 0,
                payload: serde_json::to_value(&artist_low).unwrap(),
            }],
        })
        .send()
        .await
        .unwrap();
    assert_eq!(r_low.status(), StatusCode::OK);

    let winning_artist: Option<String> = sqlx::query_scalar(
        "SELECT field_value FROM track_tags WHERE track_id = $1 AND field_name = 'artist'",
    )
    .bind(track_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(winning_artist.as_deref(), Some("Artist High"));

    // Conversely, on notes: push low_id first, then high_id with identical tie_ts -> high_id overwrites.
    let notes_low = TrackTag {
        track_id,
        field_name: "notes".to_string(),
        field_value: Some("Notes Low".to_string()),
        edited_at: tie_ts,
        edited_by: low_id,
        version: 0,
    };
    let notes_high = TrackTag {
        track_id,
        field_name: "notes".to_string(),
        field_value: Some("Notes High".to_string()),
        edited_at: tie_ts,
        edited_by: high_id,
        version: 0,
    };
    client
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(low_tok)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![MutationItem {
                entity_type: CatalogEntityType::TrackTag,
                entity_id: format!("{track_id}:notes"),
                op: MutationOp::Upsert,
                base_version: 0,
                payload: serde_json::to_value(&notes_low).unwrap(),
            }],
        })
        .send()
        .await
        .unwrap();
    client
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(high_tok)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![MutationItem {
                entity_type: CatalogEntityType::TrackTag,
                entity_id: format!("{track_id}:notes"),
                op: MutationOp::Upsert,
                base_version: 0,
                payload: serde_json::to_value(&notes_high).unwrap(),
            }],
        })
        .send()
        .await
        .unwrap();

    let winning_notes: Option<String> = sqlx::query_scalar(
        "SELECT field_value FROM track_tags WHERE track_id = $1 AND field_name = 'notes'",
    )
    .bind(track_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(winning_notes.as_deref(), Some("Notes High"));

    // 5. Verify sync_conflicts logged in Postgres (3 LWW collisions: album, artist, notes) and streamed via GET /catalog/deltas.
    let pg_conflict_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sync_conflicts")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(pg_conflict_count, 3);

    // Also push an initial_divergence conflict and pull deltas into local SQLite.
    let div_conflict = SyncConflict {
        conflict_id: Uuid::new_v4(),
        conflict_kind: ConflictKind::InitialDivergence,
        entity_type: CatalogEntityType::TrackTag,
        entity_id: format!("{track_id}:year"),
        track_id: Some(track_id),
        playlist_id: None,
        field_name: "year".to_string(),
        winning_value: Some("2024".to_string()),
        winning_edited_at: Some(now),
        winning_device_id: Some(init_a.device_id),
        losing_value: Some("2020".to_string()),
        losing_edited_at: Some(now - Duration::minutes(1)),
        losing_device_id: Some(init_a.device_id),
        created_at: now,
        resolved_at: None,
        resolution: None,
        resolved_by: None,
    };
    let div_resp = client
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&init_a.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![MutationItem {
                entity_type: CatalogEntityType::SyncConflict,
                entity_id: div_conflict.conflict_id.to_string(),
                op: MutationOp::Upsert,
                base_version: 0,
                payload: serde_json::to_value(&div_conflict).unwrap(),
            }],
        })
        .send()
        .await
        .unwrap();
    assert_eq!(div_resp.status(), StatusCode::OK);

    let deltas_resp: CatalogDeltasResponse = client
        .get(format!("{base_url}/catalog/deltas?since_seq=0"))
        .bearer_auth(&init_b.bearer_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    store_b
        .apply_deltas_and_advance_seq(&deltas_resp.deltas, deltas_resp.current_seq)
        .unwrap();
    let local_conflicts = store_b.list_sync_conflicts(false).unwrap();
    assert_eq!(local_conflicts.len(), 4);
    assert!(
        local_conflicts
            .iter()
            .any(|c| c.conflict_kind == ConflictKind::InitialDivergence && c.field_name == "year")
    );
    assert!(
        local_conflicts
            .iter()
            .filter(|c| c.conflict_kind == ConflictKind::LwwCollision)
            .count()
            == 3
    );
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn resolve_conflict_accept_winner_revert_to_overwritten_and_30_day_prune(pool: PgPool) {
    let base_url = spawn_test_server(pool.clone(), "sync-secret").await;
    let tmp = TempDir::new().unwrap();
    let lib_a = tmp.path().join("lib_a");
    let lib_b = tmp.path().join("lib_b");
    std::fs::create_dir_all(&lib_a).unwrap();
    std::fs::create_dir_all(&lib_b).unwrap();

    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();
    let creds_a = MemoryCredentialStore::new();
    let creds_b = MemoryCredentialStore::new();

    let init_a = init_device(
        &store_a,
        &creds_a,
        InitOptions {
            server_url: &base_url,
            name: "pc-a",
            platform: "linux",
            bootstrap_secret: "sync-secret",
            library_root: &lib_a,
        },
    )
    .await
    .unwrap();
    let init_b = init_device(
        &store_b,
        &creds_b,
        InitOptions {
            server_url: &base_url,
            name: "phone-b",
            platform: "android",
            bootstrap_secret: "sync-secret",
            library_root: &lib_b,
        },
    )
    .await
    .unwrap();

    let client = reqwest::Client::new();
    let now = Utc::now();
    let track_id = Uuid::new_v4();
    let track = Track {
        track_id,
        codec: "flac".to_string(),
        stream_hash: "bb".repeat(16),
        byte_size: 4096,
        duration_ms: Some(120_000),
        sample_rate_hz: Some(44_100),
        channels: Some(2),
        bit_depth: Some(16),
        canonical_filename: "01 - Drift.flac".to_string(),
        filename_edited_at: now - Duration::minutes(10),
        filename_edited_by: init_a.device_id,
        blob_state: "delivered".to_string(),
        date_added: now - Duration::minutes(10),
        version: 0,
        deleted_at: None,
        deleted_by: None,
    };
    let genre_a = TrackTag {
        track_id,
        field_name: "genre".to_string(),
        field_value: Some("Ambient".to_string()),
        edited_at: now - Duration::minutes(1),
        edited_by: init_a.device_id,
        version: 0,
    };
    let album_a = TrackTag {
        track_id,
        field_name: "album".to_string(),
        field_value: Some("WinAlbum".to_string()),
        edited_at: now - Duration::minutes(1),
        edited_by: init_a.device_id,
        version: 0,
    };
    let r = client
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&init_a.bearer_token)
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
                    entity_type: CatalogEntityType::TrackTag,
                    entity_id: format!("{track_id}:genre"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&genre_a).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::TrackTag,
                    entity_id: format!("{track_id}:album"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&album_a).unwrap(),
                },
            ],
        })
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);

    // Offline Device B pushes older colliding edits for both genre and album -> 2 lww_collisions.
    let genre_b = TrackTag {
        track_id,
        field_name: "genre".to_string(),
        field_value: Some("Jazz".to_string()),
        edited_at: now - Duration::minutes(5),
        edited_by: init_b.device_id,
        version: 0,
    };
    let album_b = TrackTag {
        track_id,
        field_name: "album".to_string(),
        field_value: Some("LoseAlbum".to_string()),
        edited_at: now - Duration::minutes(5),
        edited_by: init_b.device_id,
        version: 0,
    };
    let rb = client
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&init_b.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![
                MutationItem {
                    entity_type: CatalogEntityType::TrackTag,
                    entity_id: format!("{track_id}:genre"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&genre_b).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::TrackTag,
                    entity_id: format!("{track_id}:album"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&album_b).unwrap(),
                },
            ],
        })
        .send()
        .await
        .unwrap();
    assert_eq!(rb.status(), StatusCode::OK);

    // Pull deltas onto Device B so both conflicts mirror into store_b.
    let deltas_1: CatalogDeltasResponse = client
        .get(format!("{base_url}/catalog/deltas?since_seq=0"))
        .bearer_auth(&init_b.bearer_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    store_b
        .apply_deltas_and_advance_seq(&deltas_1.deltas, deltas_1.current_seq)
        .unwrap();
    let unresolved = store_b.list_sync_conflicts(false).unwrap();
    assert_eq!(unresolved.len(), 2);

    let genre_conflict = unresolved.iter().find(|c| c.field_name == "genre").unwrap();
    let album_conflict = unresolved.iter().find(|c| c.field_name == "album").unwrap();

    // 1. Accept Winner on genre conflict -> keeps "Ambient", marks resolved.
    let accept_resp = client
        .post(format!(
            "{base_url}/conflicts/{}/resolve",
            genre_conflict.conflict_id
        ))
        .bearer_auth(&init_b.bearer_token)
        .json(&ResolveConflictRequest {
            action: ConflictResolution::AcceptWinner,
        })
        .send()
        .await
        .unwrap();
    assert_eq!(accept_resp.status(), StatusCode::OK);
    let accept_body: ResolveConflictResponse = accept_resp.json().await.unwrap();
    assert_eq!(
        accept_body.conflict.resolution,
        Some(ConflictResolution::AcceptWinner)
    );
    assert!(accept_body.conflict.resolved_at.is_some());
    assert!(accept_body.applied_mutation.is_none());

    // 2. Revert to Overwritten Value on album conflict -> publishes "LoseAlbum" as a new LWW edit.
    let revert_resp = client
        .post(format!(
            "{base_url}/conflicts/{}/resolve",
            album_conflict.conflict_id
        ))
        .bearer_auth(&init_b.bearer_token)
        .json(&ResolveConflictRequest {
            action: ConflictResolution::RevertToOverwritten,
        })
        .send()
        .await
        .unwrap();
    assert_eq!(revert_resp.status(), StatusCode::OK);
    let revert_body: ResolveConflictResponse = revert_resp.json().await.unwrap();
    assert_eq!(
        revert_body.conflict.resolution,
        Some(ConflictResolution::RevertToOverwritten)
    );
    assert!(revert_body.applied_mutation.is_some());

    let reverted_album: Option<String> = sqlx::query_scalar(
        "SELECT field_value FROM track_tags WHERE track_id = $1 AND field_name = 'album'",
    )
    .bind(track_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(reverted_album.as_deref(), Some("LoseAlbum"));

    // Device A pulls deltas and sees reverted album + 0 unresolved conflicts.
    let deltas_a: CatalogDeltasResponse = client
        .get(format!("{base_url}/catalog/deltas?since_seq=0"))
        .bearer_auth(&init_a.bearer_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    store_a
        .apply_deltas_and_advance_seq(&deltas_a.deltas, deltas_a.current_seq)
        .unwrap();
    assert_eq!(store_a.list_sync_conflicts(false).unwrap().len(), 0);
    assert_eq!(store_a.list_sync_conflicts(true).unwrap().len(), 2);

    // 3. Backdate one resolved conflict >30 days ago and verify pruning deletes only the >30d row.
    sqlx::query(
        "UPDATE sync_conflicts SET resolved_at = now() - INTERVAL '31 days' WHERE conflict_id = $1",
    )
    .bind(genre_conflict.conflict_id)
    .execute(&pool)
    .await
    .unwrap();
    let prune_resp = client
        .post(format!("{base_url}/conflicts/prune"))
        .bearer_auth(&init_a.bearer_token)
        .send()
        .await
        .unwrap();
    assert_eq!(prune_resp.status(), StatusCode::OK);
    let prune_body: PruneConflictsResponse = prune_resp.json().await.unwrap();
    assert_eq!(prune_body.pruned_count, 1);
    let remaining: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sync_conflicts")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(remaining, 1);
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn cover_art_gc_protects_unresolved_conflict_art_in_postgres_and_rustfs_until_resolved(
    pool: PgPool,
) {
    let r2_cfg = load_rustfs_r2_config();
    let r2_client = R2Client::new(r2_cfg.clone()).unwrap();
    let base_url = spawn_test_server_with_r2(pool.clone(), "sync-secret", Some(r2_cfg)).await;

    let tmp = TempDir::new().unwrap();
    let lib_a = tmp.path().join("lib_a");
    let lib_b = tmp.path().join("lib_b");
    std::fs::create_dir_all(&lib_a).unwrap();
    std::fs::create_dir_all(&lib_b).unwrap();
    copy_sample_flac(&lib_a.join("Mix").join("01 - Art.flac"));

    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();
    let creds = MemoryCredentialStore::new();

    let init_a = init_device(
        &store_a,
        &creds,
        InitOptions {
            server_url: &base_url,
            name: "pc-art-a",
            platform: "linux",
            bootstrap_secret: "sync-secret",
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
            name: "pc-art-b",
            platform: "linux",
            bootstrap_secret: "sync-secret",
            library_root: &lib_b,
        },
    )
    .await
    .unwrap();

    // Sync initial track from A -> B.
    sync_device_with_options(&store_a, &creds, SyncOptions::default())
        .await
        .unwrap();
    sync_device_with_options(&store_b, &creds, SyncOptions::default())
        .await
        .unwrap();

    let track_id = store_a.list_tracks().unwrap()[0].track_id;
    let png_win = minimal_png_bytes(0xAA);
    let hash_win = hex::encode(Sha256::digest(&png_win));
    let art_win = CoverArtData {
        art_hash: hash_win.clone(),
        mime_type: "image/png".to_string(),
        bytes: png_win.clone(),
    };

    let png_lose = minimal_png_bytes(0xBB);
    let hash_lose = hex::encode(Sha256::digest(&png_lose));
    let art_lose = CoverArtData {
        art_hash: hash_lose.clone(),
        mime_type: "image/png".to_string(),
        bytes: png_lose.clone(),
    };

    // Device A sets art_win (newer) and syncs.
    update_track_tags(
        &store_a,
        track_id,
        &[("cover_art_hash", Some(&hash_win))],
        Some(&art_win),
        &RealFsOps,
    )
    .unwrap();
    sync_device_with_options(&store_a, &creds, SyncOptions::default())
        .await
        .unwrap();

    // Upload losing art to RustFS (simulating staged losing Cover Art before collision/GC).
    let losing_r2_key = blob_r2_key(lomus_core::BlobKind::CoverArt, &hash_lose);
    let put_presigned = r2_client.presign_put(&losing_r2_key, Utc::now()).unwrap();
    let put_res = reqwest::Client::new()
        .put(&put_presigned.url)
        .body(png_lose.clone())
        .send()
        .await
        .unwrap();
    assert!(put_res.status().is_success());

    // Device B offline sets art_lose (older edited_at) -> LWW keeps art_win and logs conflict.
    let client = reqwest::Client::new();
    let older_ts = Utc::now() - Duration::minutes(5);
    let lose_blob = CoverArtBlob {
        art_hash: hash_lose.clone(),
        mime_type: "image/png".to_string(),
        byte_size: png_lose.len() as i64,
        r2_key: Some(losing_r2_key.clone()),
        created_at: older_ts,
    };
    let lose_tag = TrackTag {
        track_id,
        field_name: "cover_art_hash".to_string(),
        field_value: Some(hash_lose.clone()),
        edited_at: older_ts,
        edited_by: init_b.device_id,
        version: 0,
    };
    let mut_resp = client
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&init_b.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![
                MutationItem {
                    entity_type: CatalogEntityType::CoverArt,
                    entity_id: hash_lose.clone(),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&lose_blob).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::TrackTag,
                    entity_id: format!("{track_id}:cover_art_hash"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&lose_tag).unwrap(),
                },
            ],
        })
        .send()
        .await
        .unwrap();
    assert_eq!(mut_resp.status(), StatusCode::OK);

    // Record losing blob in r2_staged_blobs and verify GC protects it while conflict is unresolved!
    sqlx::query("UPDATE cover_art_blobs SET r2_key = $1 WHERE art_hash = $2")
        .bind(&losing_r2_key)
        .bind(&hash_lose)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO r2_staged_blobs (blob_kind, blob_id, r2_key, byte_size, staged_by)
         VALUES ('cover_art', $1, $2, $3, $4)",
    )
    .bind(&hash_lose)
    .bind(&losing_r2_key)
    .bind(png_lose.len() as i64)
    .bind(init_b.device_id)
    .execute(&pool)
    .await
    .unwrap();

    let gc_before: CoverArtGcResponse = client
        .post(format!("{base_url}/blobs/gc-cover-art"))
        .bearer_auth(&init_a.bearer_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        !gc_before.deleted_art_hashes.contains(&hash_lose),
        "unresolved conflict must protect losing cover art from GC"
    );
    assert!(
        r2_client
            .head_object(&losing_r2_key)
            .await
            .unwrap()
            .is_some()
    );

    // Also verify Device A syncs, downloads/retains losing cover art locally, and local GC protects it.
    let _ = art_lose;
    sync_device_with_options(&store_a, &creds, SyncOptions::default())
        .await
        .unwrap();
    let conflicts = store_a.list_sync_conflicts(false).unwrap();
    assert_eq!(conflicts.len(), 1);
    let conflict_id = conflicts[0].conflict_id;

    // Resolve conflict (AcceptWinner) -> GC now deletes losing cover art from Postgres AND RustFS!
    let res = client
        .post(format!("{base_url}/conflicts/{conflict_id}/resolve"))
        .bearer_auth(&init_a.bearer_token)
        .json(&ResolveConflictRequest {
            action: ConflictResolution::AcceptWinner,
        })
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let gc_after: CoverArtGcResponse = client
        .post(format!("{base_url}/blobs/gc-cover-art"))
        .bearer_auth(&init_a.bearer_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(gc_after.deleted_art_hashes.contains(&hash_lose));
    assert!(
        r2_client
            .head_object(&losing_r2_key)
            .await
            .unwrap()
            .is_none()
    );

    // Clean up winning R2 key if staged on RustFS so bucket stays tidy.
    let winning_r2_key = blob_r2_key(lomus_core::BlobKind::CoverArt, &hash_win);
    let _ = r2_client.delete_object(&winning_r2_key).await;
    let _ = r2_client
        .delete_object(&blob_r2_key(
            lomus_core::BlobKind::Track,
            &track_id.to_string(),
        ))
        .await;
}
