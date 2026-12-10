use chrono::{Duration, Utc};
use lomus_core::{
    CatalogDeltasResponse, CatalogEntityType, CatalogMutationsRequest, ConflictKind, InitOptions,
    LocalStore, MemoryCredentialStore, MutationItem, MutationOp, Playlist, SyncConflict, Track,
    TrackTag, init_device,
};
use lomus_server::{ServerConfig, router};
use reqwest::StatusCode;
use sqlx::PgPool;
use std::net::SocketAddr;
use tempfile::TempDir;
use tokio::net::TcpListener;
use uuid::Uuid;

async fn spawn_test_server(pool: PgPool, bootstrap_secret: &str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr: SocketAddr = listener.local_addr().unwrap();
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
