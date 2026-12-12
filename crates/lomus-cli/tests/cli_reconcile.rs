use lomus_cli::{CliRunOptions, run_from_with_confirm, run_from_with_options};
use lomus_core::LocalStore;
use lomus_server::{ServerConfig, router};
use sqlx::PgPool;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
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

async fn setup_paired_seeded_cli_env(
    pool: PgPool,
) -> (
    String,
    TempDir,
    std::path::PathBuf,
    std::path::PathBuf,
    std::path::PathBuf,
) {
    let base_url = spawn_test_server(pool, "cli-secret").await;
    let tmp = TempDir::new().unwrap();
    let data_a = tmp.path().join("data_a");
    let lib_a = tmp.path().join("lib_a");
    let data_b = tmp.path().join("data_b");
    let lib_b = tmp.path().join("lib_b");
    fs::create_dir_all(&lib_a).unwrap();
    fs::create_dir_all(&lib_b).unwrap();

    let opts = CliRunOptions {
        use_os_keyring: false,
    };

    run_from_with_options(
        [
            "lomus",
            "--data-dir",
            data_a.to_str().unwrap(),
            "init",
            "--server-url",
            &base_url,
            "--name",
            "dev-a",
            "--platform",
            "linux",
            "--library-root",
            lib_a.to_str().unwrap(),
            "--bootstrap-secret",
            "cli-secret",
        ],
        opts,
    )
    .await
    .unwrap();

    write_minimal_flac(&lib_a.join("Favorites").join("Alpha.flac"), [0x11; 16]);
    write_minimal_flac(&lib_a.join("Favorites").join("Doomed.flac"), [0x22; 16]);
    run_from_with_options(
        ["lomus", "--data-dir", data_a.to_str().unwrap(), "sync"],
        opts,
    )
    .await
    .unwrap();

    fs::remove_file(lib_a.join("Favorites").join("Doomed.flac")).unwrap();
    run_from_with_options(
        ["lomus", "--data-dir", data_a.to_str().unwrap(), "sync"],
        opts,
    )
    .await
    .unwrap();

    let pair_out = run_from_with_options(
        ["lomus", "--data-dir", data_a.to_str().unwrap(), "pair"],
        opts,
    )
    .await
    .unwrap();
    let code = pair_out
        .lines()
        .find_map(|line| line.strip_prefix("Code: "))
        .unwrap()
        .trim()
        .to_string();

    run_from_with_options(
        [
            "lomus",
            "--data-dir",
            data_b.to_str().unwrap(),
            "pair",
            "--code",
            &code,
            "--server-url",
            &base_url,
            "--name",
            "dev-b",
            "--platform",
            "linux",
            "--library-root",
            lib_b.to_str().unwrap(),
        ],
        opts,
    )
    .await
    .unwrap();

    // USB/SSD pre-seeded files on Device B.
    write_minimal_flac(&lib_b.join("OldMix").join("wrong_name.flac"), [0x11; 16]);
    write_minimal_flac(&lib_b.join("Favorites").join("Doomed.flac"), [0x22; 16]);
    write_minimal_flac(&lib_b.join("USB_Extras").join("unknown.flac"), [0x99; 16]);

    (base_url, tmp, data_b, lib_b, data_a)
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn cli_reconcile_shows_summary_aborts_on_decline_and_applies_on_confirm(pool: PgPool) {
    let (_base_url, _tmp, data_b, lib_b, _data_a) = setup_paired_seeded_cli_env(pool.clone()).await;
    let opts = CliRunOptions {
        use_os_keyring: false,
    };

    let saw_summary = AtomicBool::new(false);
    let declined_out = run_from_with_confirm(
        ["lomus", "--data-dir", data_b.to_str().unwrap(), "reconcile"],
        opts,
        |summary| {
            saw_summary.store(true, Ordering::SeqCst);
            assert_eq!(summary.matched_tracks, 1);
            assert_eq!(summary.tombstoned_files, 1);
            assert_eq!(summary.unknown_files, 1);
            false
        },
    )
    .await
    .unwrap();
    assert!(saw_summary.load(Ordering::SeqCst));
    assert!(declined_out.contains("aborted"));
    assert!(lib_b.join("OldMix").join("wrong_name.flac").is_file());
    assert!(lib_b.join("Favorites").join("Doomed.flac").is_file());

    let accepted_out = run_from_with_confirm(
        ["lomus", "--data-dir", data_b.to_str().unwrap(), "reconcile"],
        opts,
        |_| true,
    )
    .await
    .unwrap();
    assert!(accepted_out.contains("Reconciliation complete"));
    assert!(lib_b.join("Favorites").join("Alpha.flac").is_file());
    assert!(!lib_b.join("OldMix").join("wrong_name.flac").exists());
    assert!(!lib_b.join("Favorites").join("Doomed.flac").exists());
    assert!(lib_b.join("USB_Extras").join("unknown.flac").is_file());

    let store_b = LocalStore::open(data_b.join("lomus.db")).unwrap();
    assert_eq!(store_b.list_local_trash().unwrap().len(), 1);
    assert!(store_b.get_last_pulled_seq().unwrap() > 0);

    let dev_b_id = store_b.get_device_id().unwrap().unwrap();
    let pending_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM blob_deliveries WHERE device_id = $1 AND state = 'pending'",
    )
    .bind(dev_b_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(pending_count, 0);
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn cli_sync_auto_reconciles_with_prompt_and_yes_flag(pool: PgPool) {
    let (_base_url, _tmp, data_b, lib_b, _data_a) = setup_paired_seeded_cli_env(pool).await;
    let opts = CliRunOptions {
        use_os_keyring: false,
    };

    let declined_out = run_from_with_confirm(
        ["lomus", "--data-dir", data_b.to_str().unwrap(), "sync"],
        opts,
        |summary| {
            assert_eq!(summary.matched_tracks, 1);
            false
        },
    )
    .await
    .unwrap();
    assert!(declined_out.contains("aborted"));
    assert!(lib_b.join("OldMix").join("wrong_name.flac").is_file());

    let yes_out = run_from_with_options(
        [
            "lomus",
            "--data-dir",
            data_b.to_str().unwrap(),
            "sync",
            "--yes",
        ],
        opts,
    )
    .await
    .unwrap();
    assert!(yes_out.contains("Sync complete:"));
    assert!(yes_out.contains("reconciled_matched=1"));
    assert!(lib_b.join("Favorites").join("Alpha.flac").is_file());
    assert!(!lib_b.join("Favorites").join("Doomed.flac").exists());
    assert!(lib_b.join("USB_Extras").join("unknown.flac").is_file());
}
