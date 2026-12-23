//! Tests for `lomus update --check`, caching, opt-outs, guards, CLI dispatch, and permissions.

use crate::support::{
    MockReleaseState, TEST_TARGET, base_opts, make_manifest, prepare_fake_exe, spawn_mock_server,
};
use axum::http::StatusCode;
use chrono::{Duration as ChronoDuration, Utc};
use lomus_cli::FileCredentialStore;
use lomus_cli::update::{
    DISABLE_MARKER_FILE, EXIT_ERROR, EXIT_OK, EXIT_UPDATE_AVAILABLE, ManagedInstall, UpdateCache,
    UpdateCheckReport, check_for_update_background, check_for_update_detailed,
    detect_managed_install_with, expected_archive_filename, is_update_check_disabled_from,
    load_cache, parse_updates_check_toml, persist_dismissed_version, run_update_command,
    save_cache, should_skip_background_check_with, validate_url,
};
use lomus_core::CredentialStore;
use semver::Version;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tempfile::TempDir;
use tokio::net::TcpListener;
use uuid::Uuid;

#[tokio::test]
async fn check_up_to_date_exits_zero_human_and_json() {
    let tmp = TempDir::new().unwrap();
    let archive_name =
        expected_archive_filename(&Version::parse("0.1.0").unwrap(), TEST_TARGET).unwrap();
    let placeholder = make_manifest(
        "https://github.com/Owaisshaikh11/lomus",
        "0.1.0",
        &archive_name,
        &"a".repeat(64),
    );
    let (base_url, _) =
        spawn_mock_server(MockReleaseState::json(&placeholder, String::new(), vec![])).await;

    let opts = base_opts(base_url, &tmp, "0.1.0", false);
    let _exe = prepare_fake_exe(&tmp, b"fake");
    let human = run_update_command(&opts, true, false).await;
    assert_eq!(human.exit_code, EXIT_OK);
    assert!(human.stdout.contains("Up to date"));
    assert!(human.stderr.is_empty());

    let json_out = run_update_command(&opts, true, true).await;
    assert_eq!(json_out.exit_code, EXIT_OK);
    let report: UpdateCheckReport = serde_json::from_str(&json_out.stdout).unwrap();
    assert_eq!(report.current, "0.1.0");
    assert_eq!(report.latest.as_deref(), Some("0.1.0"));
    assert!(!report.update_available);
    assert!(report.managed_by.is_none());
}

#[tokio::test]
async fn check_update_available_exits_ten_with_exact_json_fields() {
    let tmp = TempDir::new().unwrap();
    let archive_name =
        expected_archive_filename(&Version::parse("0.2.0").unwrap(), TEST_TARGET).unwrap();
    let manifest = make_manifest(
        "https://github.com/Owaisshaikh11/lomus",
        "0.2.0",
        &archive_name,
        &"b".repeat(64),
    );
    let (base_url, _) =
        spawn_mock_server(MockReleaseState::json(&manifest, String::new(), vec![])).await;

    let opts = base_opts(base_url, &tmp, "0.1.0", false);
    let _exe = prepare_fake_exe(&tmp, b"fake");
    let out = run_update_command(&opts, true, true).await;
    assert_eq!(out.exit_code, EXIT_UPDATE_AVAILABLE);
    let val: serde_json::Value = serde_json::from_str(&out.stdout).unwrap();
    assert_eq!(val["current"], "0.1.0");
    assert_eq!(val["latest"], "0.2.0");
    assert_eq!(val["update_available"], true);
    assert!(val["managed_by"].is_null());
    assert_eq!(
        val["notes_url"],
        "https://github.com/Owaisshaikh11/lomus/notes/v0.2.0"
    );
}

#[tokio::test]
async fn check_ignores_prerelease_manifest_version() {
    let tmp = TempDir::new().unwrap();
    let archive_name =
        expected_archive_filename(&Version::parse("0.2.0-beta.1").unwrap(), TEST_TARGET).unwrap();
    let manifest = make_manifest(
        "https://github.com/Owaisshaikh11/lomus",
        "0.2.0-beta.1",
        &archive_name,
        &"c".repeat(64),
    );
    let (base_url, _) =
        spawn_mock_server(MockReleaseState::json(&manifest, String::new(), vec![])).await;

    let opts = base_opts(base_url, &tmp, "0.1.0", false);
    let _exe = prepare_fake_exe(&tmp, b"fake");
    let out = run_update_command(&opts, true, true).await;
    assert_eq!(out.exit_code, EXIT_OK);
    let report: UpdateCheckReport = serde_json::from_str(&out.stdout).unwrap();
    assert!(!report.update_available);
    assert!(report.latest.is_none());
}

#[tokio::test]
async fn check_handles_http_500_captive_portal_malformed_json_and_network_error() {
    let tmp = TempDir::new().unwrap();

    // HTTP 500
    let (url_500, _) = spawn_mock_server(MockReleaseState {
        manifest_hits: Arc::new(AtomicUsize::new(0)),
        archive_hits: Arc::new(AtomicUsize::new(0)),
        manifest_status: StatusCode::INTERNAL_SERVER_ERROR,
        manifest_content_type: "text/plain".to_string(),
        manifest_body: "boom".to_string(),
        sums_body: String::new(),
        archive_bytes: vec![],
    })
    .await;
    let out_500 = run_update_command(&base_opts(url_500, &tmp, "0.1.0", false), true, false).await;
    assert_eq!(out_500.exit_code, EXIT_ERROR);
    assert!(out_500.stderr.contains("500"));

    // Captive portal HTML
    let (url_html, _) = spawn_mock_server(MockReleaseState {
        manifest_hits: Arc::new(AtomicUsize::new(0)),
        archive_hits: Arc::new(AtomicUsize::new(0)),
        manifest_status: StatusCode::OK,
        manifest_content_type: "text/html; charset=utf-8".to_string(),
        manifest_body: "<html><body>Sign in to Wi-Fi</body></html>".to_string(),
        sums_body: String::new(),
        archive_bytes: vec![],
    })
    .await;
    let out_html =
        run_update_command(&base_opts(url_html, &tmp, "0.1.0", false), true, false).await;
    assert_eq!(out_html.exit_code, EXIT_ERROR);
    assert!(
        out_html
            .stderr
            .to_ascii_lowercase()
            .contains("captive portal")
    );

    // Malformed JSON
    let (url_bad_json, _) = spawn_mock_server(MockReleaseState {
        manifest_hits: Arc::new(AtomicUsize::new(0)),
        archive_hits: Arc::new(AtomicUsize::new(0)),
        manifest_status: StatusCode::OK,
        manifest_content_type: "application/json".to_string(),
        manifest_body: "{not valid json".to_string(),
        sums_body: String::new(),
        archive_bytes: vec![],
    })
    .await;
    let out_json =
        run_update_command(&base_opts(url_bad_json, &tmp, "0.1.0", false), true, false).await;
    assert_eq!(out_json.exit_code, EXIT_ERROR);
    assert!(out_json.stderr.contains("JSON"));

    // Network failure (closed port) + background fail-open
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead_addr = listener.local_addr().unwrap();
    drop(listener);
    let dead_opts = base_opts(format!("http://{dead_addr}"), &tmp, "0.1.0", false);
    let out_net = run_update_command(&dead_opts, true, false).await;
    assert_eq!(out_net.exit_code, EXIT_ERROR);
    assert!(check_for_update_background(&dead_opts).await.is_none());
}

#[tokio::test]
async fn cache_ttl_hit_skips_http_expired_refetches_and_dismissal_persists() {
    let tmp = TempDir::new().unwrap();
    let archive_name =
        expected_archive_filename(&Version::parse("0.2.0").unwrap(), TEST_TARGET).unwrap();
    let manifest = make_manifest(
        "https://github.com/Owaisshaikh11/lomus",
        "0.2.0",
        &archive_name,
        &"d".repeat(64),
    );
    let (base_url, state) =
        spawn_mock_server(MockReleaseState::json(&manifest, String::new(), vec![])).await;
    let opts = base_opts(base_url, &tmp, "0.1.0", true);
    let cache_path = opts.cache_path.clone().unwrap();

    // First call fetches and populates cache.
    let first = check_for_update_detailed(&opts).await.unwrap();
    assert!(!first.cache_hit);
    assert!(first.report.update_available);
    assert_eq!(state.manifest_hits.load(Ordering::SeqCst), 1);

    // Persist dismissal atomically.
    let dismissed = persist_dismissed_version(&cache_path, "0.2.0").unwrap();
    assert_eq!(dismissed.dismissed_version.as_deref(), Some("0.2.0"));

    // Cache file must follow process umask (matching a sibling `fs::write`), not be forced to 0o600.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let ref_file = cache_path.parent().unwrap().join("umask-ref.json");
        fs::write(&ref_file, b"{}").unwrap();
        let ref_mode = fs::metadata(&ref_file).unwrap().permissions().mode() & 0o777;
        let cache_mode = fs::metadata(&cache_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(cache_mode, ref_mode);
    }

    // Second call hits fresh 24h cache — zero extra HTTP requests.
    let second = check_for_update_detailed(&opts).await.unwrap();
    assert!(second.cache_hit);
    assert_eq!(state.manifest_hits.load(Ordering::SeqCst), 1);

    // Expire cache (>24h) and confirm refetch preserves dismissed_version.
    let mut expired = load_cache(&cache_path).unwrap();
    expired.checked_at = Utc::now() - ChronoDuration::hours(25);
    save_cache(&cache_path, &expired).unwrap();

    let third = check_for_update_detailed(&opts).await.unwrap();
    assert!(!third.cache_hit);
    assert_eq!(state.manifest_hits.load(Ordering::SeqCst), 2);
    let reloaded: UpdateCache = load_cache(&cache_path).unwrap();
    assert_eq!(reloaded.dismissed_version.as_deref(), Some("0.2.0"));
}

#[tokio::test]
async fn opt_out_config_env_precedence_and_ci_background_skip() {
    let tmp = TempDir::new().unwrap();
    let cfg_path = tmp.path().join("data").join("config.toml");
    fs::create_dir_all(cfg_path.parent().unwrap()).unwrap();
    fs::write(
        &cfg_path,
        "# leading comment\n[ui]\ncheck = false\n[updates]\ncheck = false # inline comment\nunknown_key = \"ok\"\n",
    )
    .unwrap();

    // Verify dotted-key scoping and inline table support.
    assert_eq!(
        parse_updates_check_toml("[ui]\nupdates.check = false\n"),
        None
    );
    assert_eq!(
        parse_updates_check_toml("updates.check = false\n"),
        Some(false)
    );
    assert_eq!(
        parse_updates_check_toml("updates = { check = false, other = 1 }\n"),
        Some(false)
    );

    // Config disables checks.
    assert!(is_update_check_disabled_from(None, Some(&cfg_path)));
    // Env=0/false re-enables (env beats config).
    assert!(!is_update_check_disabled_from(Some("0"), Some(&cfg_path)));
    assert!(!is_update_check_disabled_from(
        Some("false"),
        Some(&cfg_path)
    ));
    // Env=1/true disables even without config.
    assert!(is_update_check_disabled_from(Some("1"), None));
    assert!(is_update_check_disabled_from(Some("true"), None));

    // CI=1 skips background checks.
    assert!(should_skip_background_check_with(
        Some("1"),
        true,
        true,
        false
    ));
    assert!(should_skip_background_check_with(None, false, true, false));
    assert!(!should_skip_background_check_with(None, true, true, false));
    assert!(!should_skip_background_check_with(
        Some("0"),
        true,
        true,
        false
    ));

    // Explicit --check honors config.toml `[updates] check = false` and skips HTTP.
    let (base_url, state) = spawn_mock_server(MockReleaseState {
        manifest_hits: Arc::new(AtomicUsize::new(0)),
        archive_hits: Arc::new(AtomicUsize::new(0)),
        manifest_status: StatusCode::INTERNAL_SERVER_ERROR,
        manifest_content_type: "text/plain".to_string(),
        manifest_body: "should not be hit".to_string(),
        sums_body: String::new(),
        archive_bytes: vec![],
    })
    .await;
    let opts = base_opts(base_url, &tmp, "0.1.0", false);
    let _exe = prepare_fake_exe(&tmp, b"fake");
    let out = run_update_command(&opts, true, true).await;
    assert_eq!(out.exit_code, EXIT_OK);
    assert_eq!(state.manifest_hits.load(Ordering::SeqCst), 0);
    let report: UpdateCheckReport = serde_json::from_str(&out.stdout).unwrap();
    assert!(!report.update_available);
    assert!(report.latest.is_none());
}

#[test]
fn all_four_package_manager_guard_tiers_work_and_never_suggest_sudo() {
    let tmp = TempDir::new().unwrap();

    // Tier 1: .disable-self-update marker with custom message
    let marker_dir = tmp.path().join("marker");
    fs::create_dir_all(&marker_dir).unwrap();
    fs::write(
        marker_dir.join(DISABLE_MARKER_FILE),
        "Managed by mise — run: mise up lomus\n",
    )
    .unwrap();
    let m1 = detect_managed_install_with(&marker_dir.join("lomus"), None, false).unwrap();
    assert_eq!(
        m1,
        ManagedInstall::Disabled {
            message: Some("Managed by mise — run: mise up lomus".to_string())
        }
    );
    assert!(!m1.upgrade_message().contains("sudo lomus update"));

    // Tier 2: compile-time no-self-update feature
    let m2 = detect_managed_install_with(Path::new("/tmp/nonexistent/lomus"), None, true).unwrap();
    assert_eq!(m2, ManagedInstall::BuildDisabled);
    assert_eq!(m2.kind_id(), "no-self-update");

    // Tier 3: Homebrew, Nix, Scoop, WinGet (including symlink raw -> canonical)
    let brew = detect_managed_install_with(
        Path::new("/opt/homebrew/bin/lomus"),
        Some(Path::new("/opt/homebrew/Cellar/lomus/0.1.0/bin/lomus")),
        false,
    )
    .unwrap();
    assert_eq!(brew, ManagedInstall::Homebrew);
    assert!(brew.upgrade_message().contains("brew upgrade lomus"));

    let nix = detect_managed_install_with(
        Path::new("/home/user/.nix-profile/bin/lomus"),
        Some(Path::new("/nix/store/abc-lomus-0.1.0/bin/lomus")),
        false,
    )
    .unwrap();
    assert_eq!(nix, ManagedInstall::Nix);

    let scoop = detect_managed_install_with(
        Path::new(r"C:\Users\me\scoop\apps\lomus\current\lomus.exe"),
        None,
        false,
    )
    .unwrap();
    assert_eq!(scoop, ManagedInstall::Scoop);
    assert!(scoop.upgrade_message().contains("scoop update lomus"));

    let winget_pkg = detect_managed_install_with(
        Path::new(
            r"C:\Users\me\AppData\Local\Microsoft\WinGet\Packages\Owaisshaikh11.Lomus\lomus.exe",
        ),
        None,
        false,
    )
    .unwrap();
    assert_eq!(winget_pkg, ManagedInstall::WinGet);

    let winget_link = detect_managed_install_with(
        Path::new(r"C:\Users\me\AppData\Local\Microsoft\WinGet\Links\lomus.exe"),
        None,
        false,
    )
    .unwrap();
    assert_eq!(winget_link, ManagedInstall::WinGet);
    assert!(winget_link.upgrade_message().contains("winget upgrade"));

    // Tier 4: non-writable parent directory
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let ro_dir = tmp.path().join("readonly");
        fs::create_dir_all(&ro_dir).unwrap();
        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o555)).unwrap();
        let ro_res = detect_managed_install_with(&ro_dir.join("lomus"), None, false);
        // Root (UID 0 in some containers) can still write to 0o555 dirs.
        if let Some(install) = ro_res {
            assert_eq!(install.kind_id(), "read-only");
            assert!(!install.upgrade_message().contains("sudo lomus update"));
        }
        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[tokio::test]
async fn cli_update_check_does_not_create_data_dir_or_sqlite() {
    let tmp = TempDir::new().unwrap();
    let missing_data_dir = tmp.path().join("never-created-data-dir");
    assert!(!missing_data_dir.exists());

    let bin_out = Command::new(env!("CARGO_BIN_EXE_lomus"))
        .args([
            "--data-dir",
            missing_data_dir.to_str().unwrap(),
            "update",
            "--check",
            "--json",
        ])
        .env("LOMUS_NO_UPDATE_CHECK", "1")
        .env("RUST_LOG", "debug")
        .output()
        .expect("run lomus binary");

    assert_eq!(bin_out.status.code(), Some(0));
    assert!(!missing_data_dir.exists());
    assert!(!missing_data_dir.join("lomus.db").exists());

    // Stdout must remain pure JSON even when RUST_LOG=debug is set.
    let parsed: UpdateCheckReport =
        serde_json::from_slice(&bin_out.stdout).expect("stdout must be pure JSON");
    assert!(!parsed.update_available);
    assert!(parsed.latest.is_none());

    // Also test non-JSON `--check` with `LOMUS_CONFIG` pointing to `[updates] check = false`
    // while `--data-dir` points to a non-existent directory (must stay non-existent).
    let cfg = tmp.path().join("custom-config.toml");
    fs::write(&cfg, "[updates]\ncheck = false\n").unwrap();
    let cfg_out = Command::new(env!("CARGO_BIN_EXE_lomus"))
        .args([
            "--data-dir",
            missing_data_dir.to_str().unwrap(),
            "update",
            "--check",
        ])
        .env("LOMUS_CONFIG", &cfg)
        .env_remove("LOMUS_NO_UPDATE_CHECK")
        .output()
        .expect("run lomus binary with LOMUS_CONFIG");
    assert_eq!(cfg_out.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&cfg_out.stdout).contains("Skipped"));
    assert!(!missing_data_dir.exists());
    assert!(!missing_data_dir.join("lomus.db").exists());

    // Also verify `LOMUS_NO_UPDATE_CHECK=1` skips even when `LOMUS_CONFIG` has `check = true`.
    fs::write(&cfg, "[updates]\ncheck = true\n").unwrap();
    let env_override_out = Command::new(env!("CARGO_BIN_EXE_lomus"))
        .args([
            "--data-dir",
            missing_data_dir.to_str().unwrap(),
            "update",
            "--check",
            "--json",
        ])
        .env("LOMUS_CONFIG", &cfg)
        .env("LOMUS_NO_UPDATE_CHECK", "1")
        .output()
        .expect("run lomus binary with env override");
    assert_eq!(env_override_out.status.code(), Some(0));
    let parsed_override: UpdateCheckReport =
        serde_json::from_slice(&env_override_out.stdout).expect("pure json");
    assert!(parsed_override.latest.is_none());
    assert!(!missing_data_dir.exists());
}

#[test]
fn https_enforcement_and_credentials_atomic_mode() {
    assert!(validate_url("https://github.com/Owaisshaikh11/lomus", false).is_ok());
    assert!(validate_url("http://github.com/Owaisshaikh11/lomus", false).is_err());
    assert!(validate_url("http://github.com/Owaisshaikh11/lomus", true).is_err());
    assert!(validate_url("http://127.0.0.1:8080/release-manifest.json", false).is_err());
    assert!(validate_url("http://127.0.0.1:8080/release-manifest.json", true).is_ok());
    assert!(validate_url("http://localhost:8080/release-manifest.json", true).is_ok());
    assert!(validate_url("http://[::1]:8080/release-manifest.json", true).is_ok());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let tmp = TempDir::new().unwrap();
        let creds_path = tmp.path().join("credentials.json");
        let store = FileCredentialStore::new(&creds_path);
        store.save_token(Uuid::new_v4(), "secret-token").unwrap();
        let mode = fs::metadata(&creds_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
}
