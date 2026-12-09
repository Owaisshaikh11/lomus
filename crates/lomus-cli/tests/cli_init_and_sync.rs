use clap::Parser;
use lomus_cli::{Cli, Command, run_from};
use lomus_core::LocalStore;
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

    // Initialize Device A via CLI args.
    let init_a_out = run_from([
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
    ])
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
        Command::Serve {
            bind,
            disable_mdns: true,
            ..
        } if bind == SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 41820)
    ));

    // Initialize Device B via CLI args.
    run_from([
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
    ])
    .await
    .unwrap();

    // Sync Device A, then Sync Device B.
    let sync_a_out = run_from(["lomus", "--data-dir", data_a.to_str().unwrap(), "sync"])
        .await
        .unwrap();
    assert!(sync_a_out.contains("pushed=3"));

    let sync_b_out = run_from(["lomus", "--data-dir", data_b.to_str().unwrap(), "sync"])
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
