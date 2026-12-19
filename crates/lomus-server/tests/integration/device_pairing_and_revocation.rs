use lomus_core::{
    CoreError, CredentialStore, InitOptions, LocalStore, MemoryCredentialStore, PairOptions,
    SyncSession,
};
use lomus_server::{ServerConfig, router};
use sqlx::PgPool;
use tempfile::TempDir;
use tokio::net::TcpListener;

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

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn pairing_code_mint_redemption_single_use_and_expiry(pool: PgPool) {
    let base_url = spawn_test_server(pool.clone(), "pair-secret").await;
    let tmp = TempDir::new().unwrap();
    let creds: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::new());

    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let lib_a = tmp.path().join("lib_a");
    std::fs::create_dir_all(&lib_a).unwrap();

    let (session_a, init_a) = SyncSession::init(
        store_a,
        Arc::clone(&creds),
        InitOptions {
            server_url: &base_url,
            name: "linux-pc",
            platform: "linux",
            bootstrap_secret: "pair-secret",
            library_root: &lib_a,
        },
    )
    .await
    .unwrap();

    // Device A mints a short-lived single-use pairing code.
    let minted = session_a.mint_pairing_code(Some(300)).await.unwrap();
    assert!(!minted.code.is_empty());
    assert_eq!(minted.ttl_secs, 300);

    // Server stores only the hashed pairing code and hashed bearer token.
    let stored_hashes: Vec<String> = sqlx::query_scalar("SELECT code_hash FROM pairing_codes")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(stored_hashes.len(), 1);
    assert_ne!(stored_hashes[0], minted.code);
    assert_eq!(stored_hashes[0].len(), 64);

    let stored_token_hash: String =
        sqlx::query_scalar("SELECT token_hash FROM devices WHERE device_id = $1")
            .bind(init_a.device_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_ne!(stored_token_hash, init_a.bearer_token);
    assert_eq!(stored_token_hash.len(), 64);

    // Device B redeems the pairing code (normalized without hyphen / lowercase) and gets registered.
    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();
    let lib_b = tmp.path().join("lib_b");
    std::fs::create_dir_all(&lib_b).unwrap();

    let relaxed_code = minted.code.replace('-', "").to_ascii_lowercase();
    let (session_b, paired_b) = SyncSession::pair(
        store_b,
        Arc::clone(&creds),
        PairOptions {
            server_url: &base_url,
            code: &relaxed_code,
            name: "windows-laptop",
            platform: "windows",
            library_root: &lib_b,
        },
    )
    .await
    .unwrap();
    assert_ne!(paired_b.device_id, init_a.device_id);

    // Device B's TLS fingerprint and device_sync_state were initialized.
    let tls_b = creds
        .load_tls_identity(paired_b.device_id)
        .unwrap()
        .unwrap();
    let db_fp: Option<String> =
        sqlx::query_scalar("SELECT tls_fingerprint FROM devices WHERE device_id = $1")
            .bind(paired_b.device_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(db_fp.as_deref(), Some(tls_b.fingerprint.as_str()));

    let sync_seq: i64 =
        sqlx::query_scalar("SELECT last_pulled_seq FROM device_sync_state WHERE device_id = $1")
            .bind(paired_b.device_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(sync_seq, 0);

    // Paired Device B can immediately sync.
    let summary_b = session_b.sync().await.unwrap();
    assert_eq!(summary_b.last_pulled_seq, 0);

    // Reusing the same pairing code fails (single-use).
    let store_c = LocalStore::open(tmp.path().join("c.db")).unwrap();
    let lib_c = tmp.path().join("lib_c");
    std::fs::create_dir_all(&lib_c).unwrap();
    let reuse_err = SyncSession::pair(
        store_c,
        Arc::clone(&creds),
        PairOptions {
            server_url: &base_url,
            code: &minted.code,
            name: "android-phone",
            platform: "android",
            library_root: &lib_c,
        },
    )
    .await
    .unwrap_err();
    assert!(
        matches!(reuse_err, CoreError::ServerError { status: 410, .. }),
        "expected 410 Gone for reused pairing code, got {reuse_err:?}"
    );

    // Expired pairing code is rejected.
    let minted_exp = session_a.mint_pairing_code(Some(60)).await.unwrap();
    sqlx::query(
        "UPDATE pairing_codes SET expires_at = now() - interval '1 minute' WHERE used_at IS NULL",
    )
    .execute(&pool)
    .await
    .unwrap();
    let store_c2 = LocalStore::open(tmp.path().join("c2.db")).unwrap();
    let exp_err = SyncSession::pair(
        store_c2,
        Arc::clone(&creds),
        PairOptions {
            server_url: &base_url,
            code: &minted_exp.code,
            name: "android-phone",
            platform: "android",
            library_root: &lib_c,
        },
    )
    .await
    .unwrap_err();
    assert!(
        matches!(exp_err, CoreError::ServerError { status: 410, .. }),
        "expected 410 Gone for expired pairing code, got {exp_err:?}"
    );
}

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path as AxumPath, State as AxumState};
use axum::http::StatusCode;
use axum::routing::{delete as axum_delete, head as axum_head, put as axum_put};
use lomus_core::{
    MemoryDeviceDiscovery, PruneCatalogResponse, RotateTlsFingerprintRequest, ServeOptions,
    SessionAdapters, SyncMode, SyncRunOptions, build_pinned_https_client,
};
use lomus_server::r2::R2Config;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};

fn write_minimal_flac(path: &Path, md5: [u8; 16]) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    let mut buf = Vec::with_capacity(42);
    buf.extend_from_slice(b"fLaC");
    buf.extend_from_slice(&[0x80, 0x00, 0x00, 0x22]);
    buf.extend_from_slice(&4096u16.to_be_bytes());
    buf.extend_from_slice(&4096u16.to_be_bytes());
    buf.extend_from_slice(&[0u8; 6]);
    let packed: u64 = (44100u64 << 44) | (1u64 << 41) | (15u64 << 36) | 44100u64;
    buf.extend_from_slice(&packed.to_be_bytes());
    buf.extend_from_slice(&md5);
    std::fs::write(path, buf).unwrap();
}

#[derive(Clone, Default)]
struct MockR2State {
    objects: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    deleted_keys: Arc<Mutex<Vec<String>>>,
}

async fn mock_r2_put(
    AxumState(state): AxumState<MockR2State>,
    AxumPath(key): AxumPath<String>,
    body: Bytes,
) -> StatusCode {
    state.objects.lock().unwrap().insert(key, body.to_vec());
    StatusCode::OK
}

async fn mock_r2_head(
    AxumState(state): AxumState<MockR2State>,
    AxumPath(key): AxumPath<String>,
) -> (StatusCode, [(axum::http::header::HeaderName, String); 1]) {
    let guard = state.objects.lock().unwrap();
    match guard.get(&key) {
        Some(bytes) => (
            StatusCode::OK,
            [(axum::http::header::CONTENT_LENGTH, bytes.len().to_string())],
        ),
        None => (
            StatusCode::NOT_FOUND,
            [(axum::http::header::CONTENT_LENGTH, "0".to_string())],
        ),
    }
}

async fn mock_r2_delete(
    AxumState(state): AxumState<MockR2State>,
    AxumPath(key): AxumPath<String>,
) -> StatusCode {
    state.objects.lock().unwrap().remove(&key);
    state.deleted_keys.lock().unwrap().push(key);
    StatusCode::NO_CONTENT
}

async fn spawn_mock_r2() -> (R2Config, MockR2State) {
    let state = MockR2State::default();
    let app = Router::new()
        .route("/test-bucket/{*key}", axum_put(mock_r2_put))
        .route("/test-bucket/{*key}", axum_head(mock_r2_head))
        .route("/test-bucket/{*key}", axum_delete(mock_r2_delete))
        .with_state(state.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let cfg = R2Config {
        endpoint: format!("http://{addr}"),
        bucket: "test-bucket".to_string(),
        region: "auto".to_string(),
        access_key_id: "test-key".to_string(),
        secret_access_key: "test-secret".to_string(),
        path_style: true,
        presign_ttl_secs: 300,
        max_bucket_bytes: 1_000_000_000,
        evict_ttl_secs: 86_400,
        presign_rate_limit: 100,
        presign_rate_window_secs: 60,
    };
    (cfg, state)
}

async fn spawn_server_with_connect_info(
    pool: PgPool,
    bootstrap_secret: &str,
    r2: Option<R2Config>,
) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = router(
        pool,
        ServerConfig {
            bootstrap_secret: bootstrap_secret.to_string(),
            r2,
        },
    );
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    format!("http://{addr}")
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn fleet_health_and_tls_cert_rotation(pool: PgPool) {
    let base_url = spawn_server_with_connect_info(pool.clone(), "fleet-secret", None).await;
    let tmp = TempDir::new().unwrap();
    let creds: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::new());
    let discovery = Arc::new(MemoryDeviceDiscovery::new());

    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let lib_a = tmp.path().join("lib_a");
    std::fs::create_dir_all(&lib_a).unwrap();
    write_minimal_flac(&lib_a.join("Jazz").join("Blue.flac"), [0x11; 16]);

    let (session_a, init_a) = SyncSession::init_with(
        store_a,
        Arc::clone(&creds),
        InitOptions {
            server_url: &base_url,
            name: "linux-pc",
            platform: "linux",
            bootstrap_secret: "fleet-secret",
            library_root: &lib_a,
        },
        SessionAdapters {
            discovery,
            ..SessionAdapters::default()
        },
    )
    .await
    .unwrap();

    let minted = session_a.mint_pairing_code(None).await.unwrap();
    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();
    let lib_b = tmp.path().join("lib_b");
    std::fs::create_dir_all(&lib_b).unwrap();
    let (_, dev_b) = SyncSession::pair(
        store_b,
        Arc::clone(&creds),
        PairOptions {
            server_url: &base_url,
            code: &minted.code,
            name: "windows-laptop",
            platform: "windows",
            library_root: &lib_b,
        },
    )
    .await
    .unwrap();

    // Device A syncs its track (first sync pushes seq 3; follow-up sync acknowledges last_pulled_seq=3 to server).
    // Device B stays offline.
    session_a.sync().await.unwrap();
    session_a.sync().await.unwrap();

    let fleet_resp = session_a.list_devices_with_seq().await.unwrap();
    assert_eq!(fleet_resp.current_seq, Some(3));
    let fleet = fleet_resp.devices;
    assert_eq!(fleet.len(), 2);
    let info_a = fleet
        .iter()
        .find(|d| d.device_id == init_a.device_id)
        .unwrap();
    let info_b = fleet
        .iter()
        .find(|d| d.device_id == dev_b.device_id)
        .unwrap();

    assert_eq!(info_a.last_pulled_seq, 3);
    assert!(info_a.last_sync_at.is_some());
    assert_eq!(info_a.pending_blob_deliveries, 0);
    assert_eq!(info_a.pending_blob_bytes, 0);
    assert_eq!(info_a.last_seen_ip.as_deref(), Some("127.0.0.1"));
    assert!(info_a.tls_fingerprint.is_some());

    assert_eq!(info_b.last_pulled_seq, 0);
    assert_eq!(info_b.pending_blob_deliveries, 1);
    assert!(info_b.pending_blob_bytes > 0);

    // Cross-device TLS fingerprint rotation is forbidden (403).
    let http = reqwest::Client::new();
    let forbidden_resp = http
        .post(format!(
            "{base_url}/devices/{}/tls-fingerprint",
            init_a.device_id
        ))
        .bearer_auth(&dev_b.bearer_token)
        .json(&RotateTlsFingerprintRequest {
            tls_fingerprint: "cafebabe".to_string(),
        })
        .send()
        .await
        .unwrap();
    assert_eq!(forbidden_resp.status(), StatusCode::FORBIDDEN);

    // Device A rotates its TLS identity and serves LAN P2P under the new pinned fingerprint.
    let old_fp = creds
        .load_tls_identity(init_a.device_id)
        .unwrap()
        .unwrap()
        .fingerprint;
    let rotated = session_a.rotate_tls_identity().await.unwrap();
    let new_fp = creds
        .load_tls_identity(init_a.device_id)
        .unwrap()
        .unwrap()
        .fingerprint;
    assert_ne!(new_fp, old_fp);
    assert_eq!(rotated.tls_fingerprint.as_deref(), Some(new_fp.as_str()));

    let serve_session = session_a
        .start_serve_session(ServeOptions {
            bind_addr: "127.0.0.1:0".parse().unwrap(),
            advertise_addr: None,
            enable_mdns: false,
            register_tailscale_fallback: false,
        })
        .await
        .unwrap();
    assert_eq!(serve_session.fingerprint, new_fp);

    let new_client = build_pinned_https_client(&new_fp).unwrap();
    let ok_p2p = new_client
        .get(format!(
            "https://{}/p2p/v1/health",
            serve_session.local_addr
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(ok_p2p.status(), StatusCode::OK);

    let stale_client = build_pinned_https_client(&old_fp).unwrap();
    let stale_err = stale_client
        .get(format!(
            "https://{}/p2p/v1/health",
            serve_session.local_addr
        ))
        .send()
        .await;
    assert!(
        stale_err.is_err(),
        "stale TLS fingerprint must fail pinning"
    );
    serve_session.shutdown().await;
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn device_revocation_cleans_state_and_unblocks_r2_and_tombstones(pool: PgPool) {
    let (r2_cfg, r2_state) = spawn_mock_r2().await;
    let base_url =
        spawn_server_with_connect_info(pool.clone(), "revoke-secret", Some(r2_cfg)).await;
    let tmp = TempDir::new().unwrap();
    let creds: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::new());

    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let lib_a = tmp.path().join("lib_a");
    std::fs::create_dir_all(&lib_a).unwrap();
    write_minimal_flac(&lib_a.join("Mix").join("Keep.flac"), [0x22; 16]);
    write_minimal_flac(&lib_a.join("Mix").join("DeleteMe.flac"), [0x33; 16]);

    let (session_a, _) = SyncSession::init(
        store_a,
        Arc::clone(&creds),
        InitOptions {
            server_url: &base_url,
            name: "linux-pc",
            platform: "linux",
            bootstrap_secret: "revoke-secret",
            library_root: &lib_a,
        },
    )
    .await
    .unwrap();

    let minted = session_a.mint_pairing_code(None).await.unwrap();
    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();
    let lib_b = tmp.path().join("lib_b");
    std::fs::create_dir_all(&lib_b).unwrap();
    let (session_b, dev_b) = SyncSession::pair(
        store_b,
        Arc::clone(&creds),
        PairOptions {
            server_url: &base_url,
            code: &minted.code,
            name: "windows-laptop",
            platform: "windows",
            library_root: &lib_b,
        },
    )
    .await
    .unwrap();

    // Device A syncs in CloudOnly mode so both tracks stage in R2 while Device B is pending.
    let sync1 = session_a
        .sync_with(SyncRunOptions {
            sync_mode: Some(SyncMode::CloudOnly),
            ..SyncRunOptions::default()
        })
        .await
        .unwrap();
    assert_eq!(sync1.staged_blobs, 2);
    assert_eq!(r2_state.objects.lock().unwrap().len(), 2);

    // Delete DeleteMe.flac on Device A and sync (+ ack local seq to server) -> Tombstone created, blocked by Device B.
    std::fs::remove_file(lib_a.join("Mix").join("DeleteMe.flac")).unwrap();
    session_a
        .sync_with(SyncRunOptions {
            sync_mode: Some(SyncMode::LocalOnly),
            ..SyncRunOptions::default()
        })
        .await
        .unwrap();
    session_a
        .sync_with(SyncRunOptions {
            sync_mode: Some(SyncMode::LocalOnly),
            ..SyncRunOptions::default()
        })
        .await
        .unwrap();

    // Age tombstone > 30 days so only Device B's unpulled cursor blocks pruning.
    sqlx::query(
        "UPDATE tracks SET deleted_at = now() - interval '35 days' WHERE deleted_at IS NOT NULL",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE playlist_memberships SET deleted_at = now() - interval '35 days' WHERE deleted_at IS NOT NULL")
        .execute(&pool)
        .await
        .unwrap();

    let http = reqwest::Client::new();
    let token_a = creds.load_token(session_a.device_id()).unwrap().unwrap();
    let blocked_prune: PruneCatalogResponse = http
        .post(format!("{base_url}/catalog/prune"))
        .bearer_auth(&token_a)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(blocked_prune.pruned_tombstones, 0);

    // Revoke Device B: cleans its device_sync_state + blob_deliveries and deletes now-unneeded R2 objects.
    let revoke_resp = session_a.revoke_device(dev_b.device_id).await.unwrap();
    assert_eq!(revoke_resp.device_id, dev_b.device_id);
    assert!(revoke_resp.cleaned_blob_deliveries >= 1);
    assert!(revoke_resp.cleaned_r2_objects >= 1);
    assert_eq!(r2_state.objects.lock().unwrap().len(), 0);

    let sync_state_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM device_sync_state WHERE device_id = $1")
            .bind(dev_b.device_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(sync_state_count, 0);

    let pending_delivery_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM blob_deliveries WHERE device_id = $1 AND state = 'pending'",
    )
    .bind(dev_b.device_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(pending_delivery_count, 0);

    // Device B's token is immediately rejected.
    let revoked_err = session_b.list_devices().await.unwrap_err();
    assert!(matches!(
        revoked_err,
        CoreError::ServerError { status: 401, .. }
    ));

    // Tombstone pruning is now unblocked.
    let unblocked_prune: PruneCatalogResponse = http
        .post(format!("{base_url}/catalog/prune"))
        .bearer_auth(&token_a)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(unblocked_prune.pruned_tombstones >= 1);

    // Replacement Device can reuse the revoked Device's name ("windows-laptop") on re-pair.
    let minted2 = session_a.mint_pairing_code(None).await.unwrap();
    let store_b2 = LocalStore::open(tmp.path().join("b2.db")).unwrap();
    let lib_b2 = tmp.path().join("lib_b2");
    std::fs::create_dir_all(&lib_b2).unwrap();
    let (_, dev_b2) = SyncSession::pair(
        store_b2,
        Arc::clone(&creds),
        PairOptions {
            server_url: &base_url,
            code: &minted2.code,
            name: "windows-laptop",
            platform: "windows",
            library_root: &lib_b2,
        },
    )
    .await
    .unwrap();
    assert_ne!(dev_b2.device_id, dev_b.device_id);
}
