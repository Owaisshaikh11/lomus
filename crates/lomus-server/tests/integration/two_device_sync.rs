use chrono::Utc;
use lomus_core::{
    ApiErrorBody, CatalogEntityType, CatalogMutationsRequest, CatalogMutationsResponse,
    CredentialStore, InitOptions, LocalStore, MemoryCredentialStore, MutationItem, MutationOp,
    Playlist, SyncSession, Track,
};
use lomus_server::{ServerConfig, router};
use reqwest::StatusCode;
use sqlx::PgPool;
use std::fs;
use std::path::Path;
use std::sync::Arc;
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

fn write_minimal_flac(path: &Path, md5: [u8; 16]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    let mut buf = Vec::with_capacity(42);
    buf.extend_from_slice(b"fLaC");
    buf.extend_from_slice(&[0x80, 0x00, 0x00, 0x22]);
    buf.extend_from_slice(&4096u16.to_be_bytes());
    buf.extend_from_slice(&4096u16.to_be_bytes());
    buf.extend_from_slice(&[0u8; 6]);
    let packed: u64 = (44100u64 << 44) | (1u64 << 41) | (15u64 << 36) | 88200u64;
    buf.extend_from_slice(&packed.to_be_bytes());
    buf.extend_from_slice(&md5);
    fs::write(path, buf).unwrap();
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn two_devices_sync_tracks_playlists_and_memberships_via_catalog_deltas(pool: PgPool) {
    let base_url = spawn_test_server(pool.clone(), "sync-secret").await;
    let tmp = TempDir::new().unwrap();

    let lib_a = tmp.path().join("lib_a");
    let lib_b = tmp.path().join("lib_b");
    fs::create_dir_all(&lib_a).unwrap();
    fs::create_dir_all(&lib_b).unwrap();

    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();
    let creds: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::new());

    let (session_a, init_a) = SyncSession::init(
        store_a,
        Arc::clone(&creds),
        InitOptions {
            server_url: &base_url,
            name: "linux-pc",
            platform: "linux",
            bootstrap_secret: "sync-secret",
            library_root: &lib_a,
        },
    )
    .await
    .unwrap();

    let (session_b, init_b) = SyncSession::init(
        store_b,
        Arc::clone(&creds),
        InitOptions {
            server_url: &base_url,
            name: "windows-laptop",
            platform: "windows",
            bootstrap_secret: "sync-secret",
            library_root: &lib_b,
        },
    )
    .await
    .unwrap();

    assert_ne!(init_a.device_id, init_b.device_id);

    let md5: [u8; 16] = [
        0xaa, 0xbb, 0xcc, 0xdd, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0x00, 0xee,
        0xff,
    ];
    write_minimal_flac(&lib_a.join("Favorites").join("Horizon.flac"), md5);
    write_minimal_flac(&lib_a.join("Roadtrip").join("Horizon.flac"), md5);

    let summary_a = session_a.sync().await.unwrap();
    assert_eq!(summary_a.scan.enqueued_mutations, 5);
    assert_eq!(summary_a.pushed_mutations, 5);
    assert_eq!(summary_a.pulled_deltas, 5);
    assert_eq!(summary_a.last_pulled_seq, 5);
    assert!(session_a.store().pending_outbox().unwrap().is_empty());

    // Device B syncs and receives the exact Track, Playlists, and Playlist Memberships.
    let summary_b = session_b.sync().await.unwrap();
    assert_eq!(summary_b.pushed_mutations, 0);
    assert_eq!(summary_b.pulled_deltas, 5);
    assert_eq!(summary_b.last_pulled_seq, 5);

    let b_tracks = session_b.store().list_tracks().unwrap();
    let b_playlists = session_b.store().list_playlists().unwrap();
    let b_memberships = session_b.store().list_playlist_memberships().unwrap();

    assert_eq!(b_tracks.len(), 1);
    assert_eq!(b_tracks[0].stream_hash, "aabbccdd11223344556677889900eeff");
    assert_eq!(b_tracks[0].canonical_filename, "Horizon.flac");
    assert_eq!(b_tracks[0].version, 1);

    assert_eq!(b_playlists.len(), 2);
    assert_eq!(b_memberships.len(), 2);

    // Repeating sync on Device B is a no-op with unchanged last_pulled_seq.
    let summary_b_repeat = session_b.sync().await.unwrap();
    assert_eq!(summary_b_repeat.pulled_deltas, 0);
    assert_eq!(summary_b_repeat.last_pulled_seq, 5);

    // Bidirectional sync: Device B adds a new Playlist & Track and syncs back to Device A.
    let md5_b: [u8; 16] = [
        0x10, 0x20, 0x30, 0x40, 0x50, 0x60, 0x70, 0x80, 0x90, 0xa0, 0xb0, 0xc0, 0xd0, 0xe0, 0xf0,
        0x01,
    ];
    write_minimal_flac(&lib_b.join("Chill").join("Night.flac"), md5_b);
    let summary_b_push = session_b.sync().await.unwrap();
    assert_eq!(summary_b_push.pushed_mutations, 3);
    assert_eq!(summary_b_push.last_pulled_seq, 8);

    let summary_a_pull = session_a.sync().await.unwrap();
    assert_eq!(summary_a_pull.pushed_mutations, 0);
    assert_eq!(summary_a_pull.pulled_deltas, 3);
    assert_eq!(summary_a_pull.last_pulled_seq, 8);
    assert_eq!(session_a.store().list_tracks().unwrap().len(), 2);
    assert_eq!(session_a.store().list_playlists().unwrap().len(), 3);
    assert_eq!(
        session_a.store().list_playlist_memberships().unwrap().len(),
        3
    );
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn sync_device_recovers_interrupted_outbox_push_without_dropping_new_items(pool: PgPool) {
    let base_url = spawn_test_server(pool, "sync-secret").await;
    let tmp = TempDir::new().unwrap();
    let lib_a = tmp.path().join("lib_a");
    let lib_b = tmp.path().join("lib_b");
    fs::create_dir_all(&lib_a).unwrap();
    fs::create_dir_all(&lib_b).unwrap();

    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();
    let creds: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::new());

    let (session_a, init_a) = SyncSession::init(
        store_a,
        Arc::clone(&creds),
        InitOptions {
            server_url: &base_url,
            name: "linux-pc",
            platform: "linux",
            bootstrap_secret: "sync-secret",
            library_root: &lib_a,
        },
    )
    .await
    .unwrap();
    let (session_b, _) = SyncSession::init(
        store_b,
        Arc::clone(&creds),
        InitOptions {
            server_url: &base_url,
            name: "windows-laptop",
            platform: "windows",
            bootstrap_secret: "sync-secret",
            library_root: &lib_b,
        },
    )
    .await
    .unwrap();

    let md5_1: [u8; 16] = [1; 16];
    let md5_2: [u8; 16] = [2; 16];
    write_minimal_flac(&lib_a.join("Favorites").join("One.flac"), md5_1);

    // Scan first track and simulate a server commit whose HTTP response dropped before outbox cleanup.
    let first_scan = session_a.scan_library().unwrap();
    assert_eq!(first_scan.enqueued_mutations, 3);
    let initial_outbox = session_a.store().pending_outbox().unwrap();
    let dropped_resp_req = CatalogMutationsRequest {
        idempotency_key: initial_outbox[0].idempotency_key,
        mutations: initial_outbox
            .iter()
            .map(|item| MutationItem {
                entity_type: item.entity_type,
                entity_id: item.entity_id.clone(),
                op: item.op,
                base_version: item.base_version,
                payload: item.payload.clone(),
            })
            .collect(),
    };
    let committed_resp = reqwest::Client::new()
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&init_a.bearer_token)
        .json(&dropped_resp_req)
        .send()
        .await
        .unwrap();
    assert_eq!(committed_resp.status(), StatusCode::OK);

    // Add a second Track locally before retrying sync.
    write_minimal_flac(&lib_a.join("Ambient").join("Two.flac"), md5_2);
    let summary_a = session_a.sync().await.unwrap();
    // 3 retired via idempotency_key + 3 new mutations pushed = 6 total outbox items retired.
    assert_eq!(summary_a.pushed_mutations, 6);
    assert_eq!(summary_a.last_pulled_seq, 6);
    assert!(session_a.store().pending_outbox().unwrap().is_empty());

    // Device B also already has One.flac on disk in Favorites before its first sync:
    // pulling first prevents duplicate Track/Playlist creation conflicts.
    write_minimal_flac(&lib_b.join("Favorites").join("One.flac"), md5_1);
    let summary_b = session_b.sync().await.unwrap();
    assert_eq!(summary_b.pushed_mutations, 0);
    assert_eq!(summary_b.pulled_deltas, 6);
    assert_eq!(session_b.store().list_tracks().unwrap().len(), 2);
    assert_eq!(session_b.store().list_playlists().unwrap().len(), 2);
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn mutations_enforce_idempotency_optimistic_concurrency_and_uniqueness(pool: PgPool) {
    let base_url = spawn_test_server(pool.clone(), "sync-secret").await;
    let tmp = TempDir::new().unwrap();
    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let creds: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::new());

    let (_session_a, init_a) = SyncSession::init(
        store_a,
        creds,
        InitOptions {
            server_url: &base_url,
            name: "linux-pc",
            platform: "linux",
            bootstrap_secret: "sync-secret",
            library_root: tmp.path(),
        },
    )
    .await
    .unwrap();

    let client = reqwest::Client::new();
    let playlist_id = Uuid::new_v4();
    let now = Utc::now();
    let playlist = Playlist {
        playlist_id,
        name: "Favorites".to_string(),
        name_edited_at: now,
        name_edited_by: init_a.device_id,
        version: 0,
        deleted_at: None,
        deleted_by: None,
    };

    let idem_key = Uuid::new_v4();
    let req = CatalogMutationsRequest {
        idempotency_key: idem_key,
        mutations: vec![MutationItem {
            entity_type: CatalogEntityType::Playlist,
            entity_id: playlist_id.to_string(),
            op: MutationOp::Upsert,
            base_version: 0,
            payload: serde_json::to_value(&playlist).unwrap(),
        }],
    };

    let first = client
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&init_a.bearer_token)
        .json(&req)
        .send()
        .await
        .unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    let first_body: CatalogMutationsResponse = first.json().await.unwrap();
    assert_eq!(first_body.batch_seq, 1);
    assert_eq!(first_body.applied[0].new_version, 1);

    // Retrying with the same idempotency_key returns the exact same response without advancing seq.
    let retry = client
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&init_a.bearer_token)
        .json(&req)
        .send()
        .await
        .unwrap();
    assert_eq!(retry.status(), StatusCode::OK);
    let retry_body: CatalogMutationsResponse = retry.json().await.unwrap();
    assert_eq!(retry_body, first_body);

    // Valid update at base_version = 1 succeeds and bumps version to 2.
    let mut updated_playlist = playlist.clone();
    updated_playlist.name = "My Favorites".to_string();
    let update_resp = client
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&init_a.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![MutationItem {
                entity_type: CatalogEntityType::Playlist,
                entity_id: playlist_id.to_string(),
                op: MutationOp::Upsert,
                base_version: 1,
                payload: serde_json::to_value(&updated_playlist).unwrap(),
            }],
        })
        .send()
        .await
        .unwrap();
    assert_eq!(update_resp.status(), StatusCode::OK);
    let update_body: CatalogMutationsResponse = update_resp.json().await.unwrap();
    assert_eq!(update_body.batch_seq, 2);
    assert_eq!(update_body.applied[0].new_version, 2);

    // Stale base_version = 1 on an LWW entity with identical value converges idempotently,
    // while stale base_version on a missing entity is rejected with 409 version_conflict.
    let stale_resp = client
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&init_a.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![MutationItem {
                entity_type: CatalogEntityType::Playlist,
                entity_id: playlist_id.to_string(),
                op: MutationOp::Upsert,
                base_version: 1,
                payload: serde_json::to_value(&updated_playlist).unwrap(),
            }],
        })
        .send()
        .await
        .unwrap();
    assert_eq!(stale_resp.status(), StatusCode::OK);

    let missing_playlist_id = Uuid::new_v4();
    let mut missing_playlist = updated_playlist.clone();
    missing_playlist.playlist_id = missing_playlist_id;
    let missing_resp = client
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&init_a.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![MutationItem {
                entity_type: CatalogEntityType::Playlist,
                entity_id: missing_playlist_id.to_string(),
                op: MutationOp::Upsert,
                base_version: 1,
                payload: serde_json::to_value(&missing_playlist).unwrap(),
            }],
        })
        .send()
        .await
        .unwrap();
    assert_eq!(missing_resp.status(), StatusCode::CONFLICT);
    let stale_err: ApiErrorBody = missing_resp.json().await.unwrap();
    assert_eq!(stale_err.code, "version_conflict");

    // Case-insensitive Playlist collision is rejected with 409 Conflict.
    let colliding_playlist_id = Uuid::new_v4();
    let colliding_playlist = Playlist {
        playlist_id: colliding_playlist_id,
        name: "my favorites".to_string(),
        name_edited_at: now,
        name_edited_by: init_a.device_id,
        version: 0,
        deleted_at: None,
        deleted_by: None,
    };
    let collision_resp = client
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&init_a.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![MutationItem {
                entity_type: CatalogEntityType::Playlist,
                entity_id: colliding_playlist_id.to_string(),
                op: MutationOp::Upsert,
                base_version: 0,
                payload: serde_json::to_value(&colliding_playlist).unwrap(),
            }],
        })
        .send()
        .await
        .unwrap();
    assert_eq!(collision_resp.status(), StatusCode::CONFLICT);
    let collision_err: ApiErrorBody = collision_resp.json().await.unwrap();
    assert_eq!(collision_err.code, "case_collision");

    // Duplicate (codec, stream_hash) Track is rejected with 409 Conflict.
    let track_1_id = Uuid::new_v4();
    let track_2_id = Uuid::new_v4();
    let track_1 = Track {
        track_id: track_1_id,
        codec: "flac".to_string(),
        stream_hash: "0123456789abcdef0123456789abcdef".to_string(),
        byte_size: 1024,
        duration_ms: Some(1000),
        sample_rate_hz: Some(44100),
        channels: Some(2),
        bit_depth: Some(16),
        canonical_filename: "Track One.flac".to_string(),
        filename_edited_at: now,
        filename_edited_by: init_a.device_id,
        blob_state: "pending".to_string(),
        date_added: now,
        version: 0,
        deleted_at: None,
        deleted_by: None,
    };
    let mut track_2 = track_1.clone();
    track_2.track_id = track_2_id;
    track_2.canonical_filename = "Track Two.flac".to_string();

    let t1_resp = client
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&init_a.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![MutationItem {
                entity_type: CatalogEntityType::Track,
                entity_id: track_1_id.to_string(),
                op: MutationOp::Upsert,
                base_version: 0,
                payload: serde_json::to_value(&track_1).unwrap(),
            }],
        })
        .send()
        .await
        .unwrap();
    assert_eq!(t1_resp.status(), StatusCode::OK);

    let t2_resp = client
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&init_a.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![MutationItem {
                entity_type: CatalogEntityType::Track,
                entity_id: track_2_id.to_string(),
                op: MutationOp::Upsert,
                base_version: 0,
                payload: serde_json::to_value(&track_2).unwrap(),
            }],
        })
        .send()
        .await
        .unwrap();
    assert_eq!(t2_resp.status(), StatusCode::CONFLICT);
    let t2_err: ApiErrorBody = t2_resp.json().await.unwrap();
    assert_eq!(t2_err.code, "duplicate_track_stream");

    // Case-insensitive Canonical Filename collision is rejected with 409 Conflict.
    let track_3_id = Uuid::new_v4();
    let mut track_3 = track_1.clone();
    track_3.track_id = track_3_id;
    track_3.stream_hash = "fedcba9876543210fedcba9876543210".to_string();
    track_3.canonical_filename = "track one.flac".to_string();

    let t3_resp = client
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&init_a.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![MutationItem {
                entity_type: CatalogEntityType::Track,
                entity_id: track_3_id.to_string(),
                op: MutationOp::Upsert,
                base_version: 0,
                payload: serde_json::to_value(&track_3).unwrap(),
            }],
        })
        .send()
        .await
        .unwrap();
    assert_eq!(t3_resp.status(), StatusCode::CONFLICT);
    let t3_err: ApiErrorBody = t3_resp.json().await.unwrap();
    assert_eq!(t3_err.code, "case_collision");
}
