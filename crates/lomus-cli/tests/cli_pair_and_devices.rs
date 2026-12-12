use lomus_cli::{CliRunOptions, run_from_with_options};
use lomus_core::LocalStore;
use lomus_server::{ServerConfig, router};
use sqlx::PgPool;
use std::fs;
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
async fn cli_pair_devices_list_and_revoke_flow(pool: PgPool) {
    let base_url = spawn_test_server(pool, "cli-pair-secret").await;
    let tmp = TempDir::new().unwrap();
    let opts = CliRunOptions {
        use_os_keyring: false,
    };

    let data_a = tmp.path().join("data_a");
    let lib_a = tmp.path().join("lib_a");
    let data_b = tmp.path().join("data_b");
    let lib_b = tmp.path().join("lib_b");
    fs::create_dir_all(&lib_a).unwrap();
    fs::create_dir_all(&lib_b).unwrap();
    write_minimal_flac(&lib_a.join("Mix").join("Track.flac"), [0x55; 16]);

    // 1. Initialize Device A via bootstrap secret.
    run_from_with_options(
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
            "cli-pair-secret",
        ],
        opts,
    )
    .await
    .unwrap();

    // 2. Device A mints a pairing code + terminal QR via `lomus pair`.
    let pair_mint_out = run_from_with_options(
        ["lomus", "--data-dir", data_a.to_str().unwrap(), "pair"],
        opts,
    )
    .await
    .unwrap();
    assert!(
        pair_mint_out.contains('▀') || pair_mint_out.contains('▄') || pair_mint_out.contains('█'),
        "expected terminal QR blocks in output:\n{pair_mint_out}"
    );
    assert!(pair_mint_out.contains("lomus://pair?"));
    let code = pair_mint_out
        .lines()
        .find_map(|line| line.strip_prefix("Code: "))
        .map(str::trim)
        .expect("Code: line in lomus pair output");

    // 3. Device B redeems the pairing code via `lomus pair --code ...`.
    let pair_redeem_out = run_from_with_options(
        [
            "lomus",
            "--data-dir",
            data_b.to_str().unwrap(),
            "pair",
            "--server-url",
            &base_url,
            "--code",
            code,
            "--name",
            "windows-laptop",
            "--platform",
            "windows",
            "--library-root",
            lib_b.to_str().unwrap(),
        ],
        opts,
    )
    .await
    .unwrap();
    assert!(pair_redeem_out.contains("Paired device windows-laptop"));

    // 4. Device A pushes Track; Device B stays behind, then `lomus devices list` shows fleet health.
    run_from_with_options(
        ["lomus", "--data-dir", data_a.to_str().unwrap(), "sync"],
        opts,
    )
    .await
    .unwrap();

    let list_out = run_from_with_options(
        [
            "lomus",
            "--data-dir",
            data_a.to_str().unwrap(),
            "devices",
            "list",
        ],
        opts,
    )
    .await
    .unwrap();
    assert!(list_out.contains("linux-pc"), "got:\n{list_out}");
    assert!(list_out.contains("windows-laptop"), "got:\n{list_out}");
    assert!(list_out.contains("pending_blobs=1"), "got:\n{list_out}");

    // 5. Device A revokes Device B by name via `lomus devices revoke windows-laptop`.
    let revoke_out = run_from_with_options(
        [
            "lomus",
            "--data-dir",
            data_a.to_str().unwrap(),
            "devices",
            "revoke",
            "windows-laptop",
        ],
        opts,
    )
    .await
    .unwrap();
    assert!(revoke_out.contains("Revoked device"), "got:\n{revoke_out}");

    let list_after = run_from_with_options(
        [
            "lomus",
            "--data-dir",
            data_a.to_str().unwrap(),
            "devices",
            "list",
        ],
        opts,
    )
    .await
    .unwrap();
    assert!(list_after.contains("linux-pc"));
    assert!(!list_after.contains("windows-laptop"));

    // 6. Revoked Device B can no longer sync.
    let store_b = LocalStore::open(data_b.join("lomus.db")).unwrap();
    assert!(store_b.get_device_id().unwrap().is_some());
    let revoked_sync = run_from_with_options(
        ["lomus", "--data-dir", data_b.to_str().unwrap(), "sync"],
        opts,
    )
    .await;
    assert!(revoked_sync.is_err());
}
