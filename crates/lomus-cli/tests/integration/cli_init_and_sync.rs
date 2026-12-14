use clap::Parser;
use lomus_cli::{Cli, CliRunOptions, Command, run_from_with_options};
use lomus_core::{LocalStore, SyncMode};
use lomus_server::{ServerConfig, router};
use sqlx::PgPool;
use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::Path;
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
    let packed: u64 = (44100u64 << 44) | (1u64 << 41) | (15u64 << 36) | 44100u64;
    buf.extend_from_slice(&packed.to_be_bytes());
    buf.extend_from_slice(&md5);
    fs::write(path, buf).unwrap();
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn cli_init_and_sync_round_trip_two_devices(pool: PgPool) {
    let base_url = spawn_test_server(pool, "cli-secret").await;
    let tmp = TempDir::new().unwrap();

    let data_a = tmp.path().join("data_a");
    let lib_a = tmp.path().join("lib_a");
    let data_b = tmp.path().join("data_b");
    let lib_b = tmp.path().join("lib_b");
    fs::create_dir_all(&lib_a).unwrap();
    fs::create_dir_all(&lib_b).unwrap();

    write_minimal_flac(
        &lib_a.join("Jazz").join("Blue.flac"),
        [
            0xde, 0xad, 0xbe, 0xef, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a,
            0x0b, 0x0c,
        ],
    );

    // Initialize Device A via CLI args (forcing 0600 file fallback to test permissions deterministically).
    let init_a_out = run_from_with_options(
        [
            "lomus",
            "--data-dir",
            data_a.to_str().unwrap(),
            "init",
            "--server-url",
            &base_url,
            "--name",
            "linux-pc",
            "--platform",
            "linux",
            "--library-root",
            lib_a.to_str().unwrap(),
            "--bootstrap-secret",
            "cli-secret",
        ],
        CliRunOptions {
            use_os_keyring: false,
        },
    )
    .await
    .unwrap();
    assert!(init_a_out.contains("Initialized device"));
    assert!(data_a.join("credentials.json").exists());
    assert!(data_a.join("tls_identities.json").exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(data_a.join("tls_identities.json"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }

    let parsed_serve = Cli::try_parse_from([
        "lomus",
        "serve",
        "--bind",
        "127.0.0.1:41820",
        "--disable-mdns",
    ])
    .unwrap();
    assert!(matches!(
        parsed_serve.command,
        Some(Command::Serve {
            bind,
            disable_mdns: true,
            ..
        }) if bind == SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 41820)
    ));

    // Initialize Device B via CLI args.
    let no_keyring = CliRunOptions {
        use_os_keyring: false,
    };
    run_from_with_options(
        [
            "lomus",
            "--data-dir",
            data_b.to_str().unwrap(),
            "init",
            "--server-url",
            &base_url,
            "--name",
            "windows-laptop",
            "--platform",
            "windows",
            "--library-root",
            lib_b.to_str().unwrap(),
            "--bootstrap-secret",
            "cli-secret",
        ],
        no_keyring,
    )
    .await
    .unwrap();

    // Sync Device A, then Sync Device B.
    let sync_a_out = run_from_with_options(
        ["lomus", "--data-dir", data_a.to_str().unwrap(), "sync"],
        no_keyring,
    )
    .await
    .unwrap();
    assert!(sync_a_out.contains("pushed=3"));

    let sync_b_out = run_from_with_options(
        ["lomus", "--data-dir", data_b.to_str().unwrap(), "sync"],
        no_keyring,
    )
    .await
    .unwrap();
    assert!(sync_b_out.contains("pulled=3"));

    // Verify Device B's persisted SQLite Catalog mirror received the Track, Playlist, and Membership.
    let store_b = LocalStore::open(data_b.join("lomus.db")).unwrap();
    assert_eq!(store_b.get_last_pulled_seq().unwrap(), 3);
    assert_eq!(store_b.list_tracks().unwrap().len(), 1);
    assert_eq!(store_b.list_playlists().unwrap().len(), 1);
    assert_eq!(store_b.list_playlist_memberships().unwrap().len(), 1);
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn cli_persists_sync_mode_in_local_state_and_allows_sync_mode_override(pool: PgPool) {
    let base_url = spawn_test_server(pool, "cli-mode-secret").await;
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let lib_root = tmp.path().join("lib");
    fs::create_dir_all(&lib_root).unwrap();

    let no_keyring = CliRunOptions {
        use_os_keyring: false,
    };
    run_from_with_options(
        [
            "lomus",
            "--data-dir",
            data_dir.to_str().unwrap(),
            "init",
            "--server-url",
            &base_url,
            "--name",
            "linux-pc",
            "--platform",
            "linux",
            "--library-root",
            lib_root.to_str().unwrap(),
            "--bootstrap-secret",
            "cli-mode-secret",
        ],
        no_keyring,
    )
    .await
    .unwrap();

    // Defaults to Auto in local_state.
    let default_out = run_from_with_options(
        [
            "lomus",
            "--data-dir",
            data_dir.to_str().unwrap(),
            "config",
            "sync-mode",
        ],
        no_keyring,
    )
    .await
    .unwrap();
    assert!(default_out.contains("auto"), "got: {default_out}");
    let store = LocalStore::open(data_dir.join("lomus.db")).unwrap();
    assert_eq!(store.get_sync_mode().unwrap(), SyncMode::Auto);

    // Persistent Device config switches to Local-Only and survives `lomus sync` without `--mode`.
    let set_out = run_from_with_options(
        [
            "lomus",
            "--data-dir",
            data_dir.to_str().unwrap(),
            "config",
            "sync-mode",
            "local-only",
        ],
        no_keyring,
    )
    .await
    .unwrap();
    assert!(set_out.contains("local-only"), "got: {set_out}");
    assert_eq!(store.get_sync_mode().unwrap(), SyncMode::LocalOnly);

    let sync_persisted = run_from_with_options(
        ["lomus", "--data-dir", data_dir.to_str().unwrap(), "sync"],
        no_keyring,
    )
    .await
    .unwrap();
    assert!(
        sync_persisted.contains("mode=local-only"),
        "got: {sync_persisted}"
    );

    // Explicit `lomus sync --mode cloud-only` overrides for that invocation without clobbering config.
    let sync_override = run_from_with_options(
        [
            "lomus",
            "--data-dir",
            data_dir.to_str().unwrap(),
            "sync",
            "--mode",
            "cloud-only",
        ],
        no_keyring,
    )
    .await
    .unwrap();
    assert!(
        sync_override.contains("mode=cloud-only"),
        "got: {sync_override}"
    );
    assert_eq!(store.get_sync_mode().unwrap(), SyncMode::LocalOnly);
}
