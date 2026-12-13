use lomus_core::{
    BlobAckItem, BlobDeliveryState, BlobKind, BlobsAckRequest, CoverArtData, CredentialStore,
    DeviceAnnouncement, DeviceDiscovery, InitOptions, LocalStore, MemoryCredentialStore,
    MemoryDeviceDiscovery, RealFsOps, ServeOptions, SyncOptions, build_rustls_server_config,
    init_device, inspect_audio_file, start_serve_session, sync_device_with_options,
    update_track_tags,
};
use lomus_server::{ServerConfig, router};
use reqwest::StatusCode;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::time::Duration;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;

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

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("lomus-core")
        .join("tests")
        .join("fixtures")
        .join(name)
}

fn minimal_png_bytes() -> Vec<u8> {
    vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ]
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn p2p_transfers_real_audio_and_cover_art_across_playlists_with_tls_pinning_and_ack(
    pool: PgPool,
) {
    let base_url = spawn_test_server(pool.clone(), "p2p-secret").await;
    let tmp = TempDir::new().unwrap();

    let lib_a = tmp.path().join("lib_a");
    let lib_b = tmp.path().join("lib_b");
    fs::create_dir_all(lib_a.join("Favorites")).unwrap();
    fs::create_dir_all(lib_a.join("Roadtrip")).unwrap();
    fs::create_dir_all(&lib_b).unwrap();

    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();
    let creds = MemoryCredentialStore::new();

    let init_a = init_device(
        &store_a,
        &creds,
        InitOptions {
            server_url: &base_url,
            name: "linux-pc",
            platform: "linux",
            bootstrap_secret: "p2p-secret",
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
            name: "android-phone",
            platform: "android",
            bootstrap_secret: "p2p-secret",
            library_root: &lib_b,
        },
    )
    .await
    .unwrap();

    // Verify self-signed TLS fingerprints were persisted in Postgres `devices`.
    let fp_a: Option<String> =
        sqlx::query_scalar("SELECT tls_fingerprint FROM devices WHERE device_id = $1")
            .bind(init_a.device_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(fp_a.as_ref().map(String::len), Some(64));

    // Place a real FLAC in TWO Playlists on Device A and attach Cover Art.
    let flac_fixture = fixture_path("sample.flac");
    fs::copy(&flac_fixture, lib_a.join("Favorites").join("Horizon.flac")).unwrap();
    fs::copy(&flac_fixture, lib_a.join("Roadtrip").join("Horizon.flac")).unwrap();

    let discovery = MemoryDeviceDiscovery::new();
    let summary_a1 = sync_device_with_options(
        &store_a,
        &creds,
        SyncOptions {
            fs_ops: &RealFsOps,
            discovery: &discovery,
            discovery_timeout: Duration::from_millis(50),
            ..SyncOptions::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(summary_a1.pushed_mutations, 5);

    let track_a = store_a.list_tracks().unwrap().into_iter().next().unwrap();
    let png = minimal_png_bytes();
    let art_hash = hex::encode(Sha256::digest(&png));
    let art = CoverArtData {
        art_hash: art_hash.clone(),
        mime_type: "image/png".to_string(),
        bytes: png,
    };
    update_track_tags(
        &store_a,
        track_a.track_id,
        &[
            ("title", Some("Horizon")),
            ("cover_art_hash", Some(&art_hash)),
        ],
        Some(&art),
        &RealFsOps,
    )
    .unwrap();

    let summary_a2 = sync_device_with_options(
        &store_a,
        &creds,
        SyncOptions {
            fs_ops: &RealFsOps,
            discovery: &discovery,
            discovery_timeout: Duration::from_millis(50),
            ..SyncOptions::default()
        },
    )
    .await
    .unwrap();
    assert!(summary_a2.pushed_mutations >= 3);

    // Before Device B syncs, Postgres blob_deliveries must show 'pending' for Device B.
    let pending_for_b: Vec<(String, String)> = sqlx::query_as(
        "SELECT blob_kind, state FROM blob_deliveries WHERE device_id = $1 ORDER BY blob_kind",
    )
    .bind(init_b.device_id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        pending_for_b,
        vec![
            ("cover_art".to_string(), "pending".to_string()),
            ("track".to_string(), "pending".to_string()),
        ]
    );

    // Device A starts trigger-first LAN HTTPS serving registered with DeviceDiscovery.
    let session_a = start_serve_session(
        &store_a,
        &creds,
        &discovery,
        ServeOptions {
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            advertise_addr: None,
            enable_mdns: true,
            register_tailscale_fallback: false,
        },
    )
    .await
    .unwrap();

    // Device B syncs -> discovers Device A, verifies TLS fingerprint, downloads Cover Art & Track,
    // places into BOTH Playlists atomically, and acks delivery via POST /blobs/ack.
    let summary_b = sync_device_with_options(
        &store_b,
        &creds,
        SyncOptions {
            fs_ops: &RealFsOps,
            discovery: &discovery,
            discovery_timeout: Duration::from_millis(200),
            ..SyncOptions::default()
        },
    )
    .await
    .unwrap();

    assert_eq!(summary_b.downloaded_cover_arts, 1);
    assert_eq!(summary_b.downloaded_tracks, 1);
    assert_eq!(summary_b.acked_blobs, 2);
    assert!(store_b.list_pending_downloads().unwrap().is_empty());

    let fav_b = lib_b.join("Favorites").join("Horizon.flac");
    let road_b = lib_b.join("Roadtrip").join("Horizon.flac");
    assert!(fav_b.is_file());
    assert!(road_b.is_file());

    let insp_fav = inspect_audio_file(&fav_b).unwrap();
    let insp_road = inspect_audio_file(&road_b).unwrap();
    assert_eq!(insp_fav.stream_hash, track_a.stream_hash);
    assert_eq!(insp_road.stream_hash, track_a.stream_hash);
    assert_eq!(insp_fav.tags.title.as_deref(), Some("Horizon"));
    assert_eq!(
        insp_fav
            .tags
            .cover_art
            .as_ref()
            .map(|c| c.art_hash.as_str()),
        Some(art_hash.as_str())
    );
    assert!(lib_b.join(".lomus").join("art").join(&art_hash).is_file());

    // Postgres blob_deliveries and tracks.blob_state must now reflect 'delivered'.
    let delivered_for_b: Vec<(String, String)> = sqlx::query_as(
        "SELECT blob_kind, state FROM blob_deliveries WHERE device_id = $1 ORDER BY blob_kind",
    )
    .bind(init_b.device_id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        delivered_for_b,
        vec![
            ("cover_art".to_string(), "delivered".to_string()),
            ("track".to_string(), "delivered".to_string()),
        ]
    );
    let track_blob_state: String =
        sqlx::query_scalar("SELECT blob_state FROM tracks WHERE track_id = $1")
            .bind(track_a.track_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(track_blob_state, "delivered");

    session_a.shutdown().await;
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn p2p_rejects_tls_fingerprint_mismatch_without_manual_prompts(pool: PgPool) {
    let base_url = spawn_test_server(pool.clone(), "tls-secret").await;
    let tmp = TempDir::new().unwrap();
    let lib_a = tmp.path().join("lib_a");
    let lib_b = tmp.path().join("lib_b");
    fs::create_dir_all(lib_a.join("Favorites")).unwrap();
    fs::create_dir_all(&lib_b).unwrap();

    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();
    let creds = MemoryCredentialStore::new();

    let init_a = init_device(
        &store_a,
        &creds,
        InitOptions {
            server_url: &base_url,
            name: "linux-pc",
            platform: "linux",
            bootstrap_secret: "tls-secret",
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
            name: "windows-laptop",
            platform: "windows",
            bootstrap_secret: "tls-secret",
            library_root: &lib_b,
        },
    )
    .await
    .unwrap();

    fs::copy(
        fixture_path("sample.flac"),
        lib_a.join("Favorites").join("Pinned.flac"),
    )
    .unwrap();
    let discovery = MemoryDeviceDiscovery::new();
    sync_device_with_options(
        &store_a,
        &creds,
        SyncOptions {
            fs_ops: &RealFsOps,
            discovery: &discovery,
            discovery_timeout: Duration::from_millis(50),
            ..SyncOptions::default()
        },
    )
    .await
    .unwrap();

    let session_a = start_serve_session(
        &store_a,
        &creds,
        &discovery,
        ServeOptions {
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            advertise_addr: None,
            enable_mdns: true,
            register_tailscale_fallback: false,
        },
    )
    .await
    .unwrap();

    // Corrupt Device A's registered TLS fingerprint in Postgres (simulating MITM / cert swap).
    sqlx::query("UPDATE devices SET tls_fingerprint = $2 WHERE device_id = $1")
        .bind(init_a.device_id)
        .bind("f".repeat(64))
        .execute(&pool)
        .await
        .unwrap();

    let err = sync_device_with_options(
        &store_b,
        &creds,
        SyncOptions {
            fs_ops: &RealFsOps,
            discovery: &discovery,
            discovery_timeout: Duration::from_millis(100),
            ..SyncOptions::default()
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(err, lomus_core::CoreError::Http(_)));
    assert!(!lib_b.join("Favorites").join("Pinned.flac").exists());

    let state_b: String = sqlx::query_scalar(
        "SELECT state FROM blob_deliveries WHERE device_id = $1 AND blob_kind = 'track'",
    )
    .bind(init_b.device_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(state_b, "pending");

    session_a.shutdown().await;
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn p2p_resumes_interrupted_part_download_via_http_range_and_places_atomically(pool: PgPool) {
    let base_url = spawn_test_server(pool.clone(), "resume-secret").await;
    let tmp = TempDir::new().unwrap();
    let lib_a = tmp.path().join("lib_a");
    let lib_b = tmp.path().join("lib_b");
    fs::create_dir_all(lib_a.join("Favorites")).unwrap();
    fs::create_dir_all(lib_a.join("Chill")).unwrap();
    fs::create_dir_all(&lib_b).unwrap();

    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();
    let creds = MemoryCredentialStore::new();

    let init_a = init_device(
        &store_a,
        &creds,
        InitOptions {
            server_url: &base_url,
            name: "linux-pc",
            platform: "linux",
            bootstrap_secret: "resume-secret",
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
            name: "android-phone",
            platform: "android",
            bootstrap_secret: "resume-secret",
            library_root: &lib_b,
        },
    )
    .await
    .unwrap();

    let flac_bytes = fs::read(fixture_path("sample.flac")).unwrap();
    assert!(flac_bytes.len() > 2048);
    fs::write(lib_a.join("Favorites").join("Resume.flac"), &flac_bytes).unwrap();
    fs::write(lib_a.join("Chill").join("Resume.flac"), &flac_bytes).unwrap();

    let discovery = MemoryDeviceDiscovery::new();
    sync_device_with_options(
        &store_a,
        &creds,
        SyncOptions {
            fs_ops: &RealFsOps,
            discovery: &discovery,
            discovery_timeout: Duration::from_millis(50),
            ..SyncOptions::default()
        },
    )
    .await
    .unwrap();
    let track_a = store_a.list_tracks().unwrap().into_iter().next().unwrap();

    // Spin up a mock TLS server using Device A's real TlsIdentity that drops mid-transfer after 1024 bytes.
    let identity_a = creds.load_tls_identity(init_a.device_id).unwrap().unwrap();
    let tls_cfg = build_rustls_server_config(&identity_a).unwrap();
    let acceptor = TlsAcceptor::from(tls_cfg);
    let drop_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let drop_addr = drop_listener.local_addr().unwrap();
    let payload_clone = flac_bytes.clone();
    let drop_task = tokio::spawn(async move {
        if let Ok((stream, _)) = drop_listener.accept().await
            && let Ok(mut tls_stream) = acceptor.accept(stream).await
        {
            let mut req_buf = [0u8; 2048];
            let _ = tls_stream.read(&mut req_buf).await;
            let header = format!(
                "HTTP/1.1 200 OK\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                payload_clone.len()
            );
            let _ = tls_stream.write_all(header.as_bytes()).await;
            let _ = tls_stream.write_all(&payload_clone[..1024]).await;
            let _ = tls_stream.flush().await;
            // Drop TLS stream abruptly before sending the remaining bytes.
        }
    });

    let drop_reg = discovery
        .register(&DeviceAnnouncement {
            device_id: init_a.device_id,
            device_name: "linux-pc".to_string(),
            port: drop_addr.port(),
            tls_fingerprint: identity_a.fingerprint.clone(),
            bind_ip: Some(drop_addr.ip()),
        })
        .unwrap();

    // First sync attempt fails mid-transfer and leaves a 1024-byte .part tracked in pending_downloads.
    let first_err = sync_device_with_options(
        &store_b,
        &creds,
        SyncOptions {
            fs_ops: &RealFsOps,
            discovery: &discovery,
            discovery_timeout: Duration::from_millis(100),
            ..SyncOptions::default()
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(
        first_err,
        lomus_core::CoreError::Http(_) | lomus_core::CoreError::P2p(_)
    ));

    let part_file = lib_b
        .join(".lomus")
        .join("tmp")
        .join(format!("{}.part", track_a.stream_hash));
    assert!(part_file.is_file());
    assert_eq!(fs::metadata(&part_file).unwrap().len(), 1024);

    let pending = store_b.list_pending_downloads().unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].downloaded_bytes, 1024);
    assert!(pending[0].last_error.is_some());
    assert!(!lib_b.join("Favorites").join("Resume.flac").exists());

    drop(drop_reg);
    let _ = drop_task.await;

    // Now start Device A's real P2P HTTPS server and re-run sync on Device B -> Range resume!
    let session_a = start_serve_session(
        &store_a,
        &creds,
        &discovery,
        ServeOptions {
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            advertise_addr: None,
            enable_mdns: true,
            register_tailscale_fallback: false,
        },
    )
    .await
    .unwrap();

    let resumed_summary = sync_device_with_options(
        &store_b,
        &creds,
        SyncOptions {
            fs_ops: &RealFsOps,
            discovery: &discovery,
            discovery_timeout: Duration::from_millis(100),
            ..SyncOptions::default()
        },
    )
    .await
    .unwrap();

    assert_eq!(resumed_summary.resumed_downloads, 1);
    assert_eq!(resumed_summary.downloaded_tracks, 1);
    assert_eq!(resumed_summary.acked_blobs, 1);
    assert!(store_b.list_pending_downloads().unwrap().is_empty());
    assert!(!part_file.exists());

    let fav_b = lib_b.join("Favorites").join("Resume.flac");
    let chill_b = lib_b.join("Chill").join("Resume.flac");
    assert_eq!(fs::read(&fav_b).unwrap(), flac_bytes);
    assert_eq!(fs::read(&chill_b).unwrap(), flac_bytes);

    session_a.shutdown().await;
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn p2p_tailscale_p2p_addr_fallback_and_blobs_ack_validation(pool: PgPool) {
    let base_url = spawn_test_server(pool.clone(), "ts-secret").await;
    let tmp = TempDir::new().unwrap();
    let lib_a = tmp.path().join("lib_a");
    let lib_b = tmp.path().join("lib_b");
    fs::create_dir_all(lib_a.join("Mix")).unwrap();
    fs::create_dir_all(&lib_b).unwrap();

    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();
    let creds = MemoryCredentialStore::new();

    let init_a = init_device(
        &store_a,
        &creds,
        InitOptions {
            server_url: &base_url,
            name: "linux-pc",
            platform: "linux",
            bootstrap_secret: "ts-secret",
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
            name: "windows-laptop",
            platform: "windows",
            bootstrap_secret: "ts-secret",
            library_root: &lib_b,
        },
    )
    .await
    .unwrap();

    fs::copy(
        fixture_path("sample.mp3"),
        lib_a.join("Mix").join("Track.mp3"),
    )
    .unwrap();
    let empty_discovery = MemoryDeviceDiscovery::new();
    sync_device_with_options(
        &store_a,
        &creds,
        SyncOptions {
            fs_ops: &RealFsOps,
            discovery: &empty_discovery,
            discovery_timeout: Duration::from_millis(20),
            ..SyncOptions::default()
        },
    )
    .await
    .unwrap();

    // Start server on a dedicated port with mDNS disabled, advertising reachable Tailscale/endpoint addr.
    let probe_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let bind_addr = probe_listener.local_addr().unwrap();
    drop(probe_listener);

    let session_a = start_serve_session(
        &store_a,
        &creds,
        &empty_discovery,
        ServeOptions {
            bind_addr,
            advertise_addr: Some(bind_addr),
            enable_mdns: false,
            register_tailscale_fallback: false,
        },
    )
    .await
    .unwrap();

    // Device B has empty discovery (no mDNS), so it falls back to `p2p_addr` from `GET /devices`.
    let summary_b = sync_device_with_options(
        &store_b,
        &creds,
        SyncOptions {
            fs_ops: &RealFsOps,
            discovery: &empty_discovery,
            discovery_timeout: Duration::from_millis(20),
            ..SyncOptions::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(summary_b.downloaded_tracks, 1);
    assert!(lib_b.join("Mix").join("Track.mp3").is_file());

    // Shutdown clears `p2p_addr` on the server.
    session_a.shutdown().await;
    let cleared: Option<String> =
        sqlx::query_scalar("SELECT p2p_addr FROM device_sync_state WHERE device_id = $1")
            .bind(init_a.device_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(cleared, None);

    // POST /blobs/ack rejects 'pending' and accepts 'not_needed'.
    let token_b = creds.load_token(init_b.device_id).unwrap().unwrap();
    let client = reqwest::Client::new();
    let bad_ack = client
        .post(format!("{base_url}/blobs/ack"))
        .bearer_auth(&token_b)
        .json(&BlobsAckRequest {
            acks: vec![BlobAckItem {
                blob_kind: BlobKind::CoverArt,
                blob_id: "deadbeef".to_string(),
                state: BlobDeliveryState::Pending,
            }],
        })
        .send()
        .await
        .unwrap();
    assert_eq!(bad_ack.status(), StatusCode::BAD_REQUEST);

    let ok_ack = client
        .post(format!("{base_url}/blobs/ack"))
        .bearer_auth(&token_b)
        .json(&BlobsAckRequest {
            acks: vec![BlobAckItem {
                blob_kind: BlobKind::CoverArt,
                blob_id: "deadbeef".to_string(),
                state: BlobDeliveryState::NotNeeded,
            }],
        })
        .send()
        .await
        .unwrap();
    assert_eq!(ok_ack.status(), StatusCode::OK);
}
