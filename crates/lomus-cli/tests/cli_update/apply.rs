//! Tests for download verification, safe extraction, smoke checks, and binary replacement.

use crate::support::{
    MockReleaseState, TEST_TARGET, base_opts, make_manifest, make_raw_traversal_tar_gz,
    make_tar_gz, make_zip, prepare_fake_exe, sha256_hex, spawn_mock_server,
};
use axum::http::StatusCode;
use chrono::Utc;
use lomus_cli::update::{
    DISABLE_MARKER_FILE, EXIT_ERROR, EXIT_OK, UpdateCache,
    apply::{SwapRequest, extract_binary_to_temp, verify_extract_smoke_and_swap},
    expected_archive_filename, run_update_command, save_cache,
};
use semver::Version;
use std::fs;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tempfile::TempDir;

#[tokio::test]
async fn apply_aborts_on_sha256_mismatch_and_preserves_original_binary() {
    let tmp = TempDir::new().unwrap();
    let exe = prepare_fake_exe(&tmp, b"#!/bin/sh\necho 'lomus 0.1.0'\n");
    let archive_name =
        expected_archive_filename(&Version::parse("0.2.0").unwrap(), TEST_TARGET).unwrap();
    let archive_bytes = make_tar_gz(&[("lomus", b"#!/bin/sh\necho 'lomus 0.2.0'\n", 0o755, false)]);
    let wrong_sha = "e".repeat(64);
    let manifest = make_manifest(
        "https://github.com/Owaisshaikh11/lomus",
        "0.2.0",
        &archive_name,
        &wrong_sha,
    );
    let sums = format!("{wrong_sha}  {archive_name}\n");
    let (base_url, _) =
        spawn_mock_server(MockReleaseState::json(&manifest, sums, archive_bytes)).await;

    let mut opts = base_opts(base_url, &tmp, "0.1.0", false);
    opts.exe_path = Some(exe.clone());
    let out = run_update_command(&opts, false, false).await;
    assert_eq!(out.exit_code, EXIT_ERROR);
    assert!(out.stderr.contains("SHA-256 mismatch"));
    assert_eq!(
        fs::read_to_string(&exe).unwrap(),
        "#!/bin/sh\necho 'lomus 0.1.0'\n"
    );

    // Also test SHA256SUMS.txt disagreeing with release-manifest.json
    let archive_bytes2 =
        make_tar_gz(&[("lomus", b"#!/bin/sh\necho 'lomus 0.2.0'\n", 0o755, false)]);
    let real_sha = sha256_hex(&archive_bytes2);
    let manifest2 = make_manifest(
        "https://github.com/Owaisshaikh11/lomus",
        "0.2.0",
        &archive_name,
        &real_sha,
    );
    let mismatched_sums = format!("{}  {archive_name}\n", "f".repeat(64));
    let (base_url2, state2) = spawn_mock_server(MockReleaseState::json(
        &manifest2,
        mismatched_sums,
        archive_bytes2,
    ))
    .await;
    let mut opts2 = base_opts(base_url2, &tmp, "0.1.0", false);
    opts2.exe_path = Some(exe.clone());
    let out2 = run_update_command(&opts2, false, false).await;
    assert_eq!(out2.exit_code, EXIT_ERROR);
    assert!(out2.stderr.contains("SHA256SUMS.txt"));
    assert_eq!(state2.archive_hits.load(Ordering::SeqCst), 0);
}

#[test]
fn extract_rejects_path_traversal_and_symlinks() {
    let tmp = TempDir::new().unwrap();

    // tar.gz with traversal entry
    let bad_tar = tmp.path().join("bad.tar.gz");
    fs::write(&bad_tar, make_raw_traversal_tar_gz("../evil", b"nope")).unwrap();
    assert!(extract_binary_to_temp(&bad_tar, "bad.tar.gz", TEST_TARGET, tmp.path()).is_err());

    // tar.gz with symlink lomus
    let sym_tar = tmp.path().join("sym.tar.gz");
    fs::write(&sym_tar, make_tar_gz(&[("lomus", b"", 0o777, true)])).unwrap();
    assert!(extract_binary_to_temp(&sym_tar, "sym.tar.gz", TEST_TARGET, tmp.path()).is_err());

    // zip with traversal entry
    let bad_zip = tmp.path().join("bad.zip");
    fs::write(&bad_zip, make_zip(&[("../lomus.exe", b"nope", None)])).unwrap();
    assert!(
        extract_binary_to_temp(&bad_zip, "bad.zip", "x86_64-pc-windows-msvc", tmp.path()).is_err()
    );

    // zip with symlink mode
    let sym_zip = tmp.path().join("sym.zip");
    fs::write(
        &sym_zip,
        make_zip(&[("lomus.exe", b"target", Some(0o120777))]),
    )
    .unwrap();
    assert!(
        extract_binary_to_temp(&sym_zip, "sym.zip", "x86_64-pc-windows-msvc", tmp.path()).is_err()
    );

    // happy-path zip extraction
    let good_zip = tmp.path().join("good.zip");
    fs::write(
        &good_zip,
        make_zip(&[("lomus.exe", b"MZ-fake", Some(0o755))]),
    )
    .unwrap();
    let extracted =
        extract_binary_to_temp(&good_zip, "good.zip", "x86_64-pc-windows-msvc", tmp.path())
            .unwrap();
    assert_eq!(fs::read(&extracted).unwrap(), b"MZ-fake");
}

#[cfg(unix)]
#[tokio::test]
async fn apply_aborts_on_smoke_check_failure_and_preserves_original_binary() {
    let tmp = TempDir::new().unwrap();
    let original = b"#!/bin/sh\necho 'lomus 0.1.0'\n";
    let exe = prepare_fake_exe(&tmp, original);
    let expected = Version::parse("0.2.0").unwrap();

    // Non-zero exit
    let bad_exit_tar = tmp.path().join("bad-exit.tar.gz");
    fs::write(
        &bad_exit_tar,
        make_tar_gz(&[("lomus", b"#!/bin/sh\nexit 42\n", 0o755, false)]),
    )
    .unwrap();
    let err = verify_extract_smoke_and_swap(&SwapRequest {
        archive_path: &bad_exit_tar,
        archive_filename: "bad-exit.tar.gz",
        target_triple: TEST_TARGET,
        expected_version: &expected,
        target_exe: &exe,
        use_self_replace: false,
    })
    .await
    .unwrap_err();
    assert!(err.to_string().contains("smoke check"));
    assert_eq!(fs::read(&exe).unwrap(), original);

    // Wrong version output
    let wrong_ver_tar = tmp.path().join("wrong-ver.tar.gz");
    fs::write(
        &wrong_ver_tar,
        make_tar_gz(&[("lomus", b"#!/bin/sh\necho 'lomus 9.9.9'\n", 0o755, false)]),
    )
    .unwrap();
    let err2 = verify_extract_smoke_and_swap(&SwapRequest {
        archive_path: &wrong_ver_tar,
        archive_filename: "wrong-ver.tar.gz",
        target_triple: TEST_TARGET,
        expected_version: &expected,
        target_exe: &exe,
        use_self_replace: false,
    })
    .await
    .unwrap_err();
    assert!(err2.to_string().contains("expected `lomus 0.2.0`"));
    assert_eq!(fs::read(&exe).unwrap(), original);

    // Chatty stderr (>64 KiB) must drain concurrently without deadlocking before timeout.
    let chatty_tar = tmp.path().join("chatty.tar.gz");
    let chatty_script =
        b"#!/bin/sh\nhead -c 100000 /dev/zero | tr '\\0' 'x' >&2\necho 'lomus 0.2.0'\n";
    fs::write(
        &chatty_tar,
        make_tar_gz(&[("lomus", chatty_script, 0o755, false)]),
    )
    .unwrap();
    verify_extract_smoke_and_swap(&SwapRequest {
        archive_path: &chatty_tar,
        archive_filename: "chatty.tar.gz",
        target_triple: TEST_TARGET,
        expected_version: &expected,
        target_exe: &exe,
        use_self_replace: false,
    })
    .await
    .expect("chatty stderr must not deadlock smoke check");
}

#[cfg(unix)]
#[tokio::test]
async fn apply_happy_path_swaps_binary_bypasses_cache_and_clears_cache() {
    let tmp = TempDir::new().unwrap();
    let exe = prepare_fake_exe(&tmp, b"#!/bin/sh\necho 'lomus 0.1.0'\n");
    let archive_name =
        expected_archive_filename(&Version::parse("0.2.0").unwrap(), TEST_TARGET).unwrap();
    let new_bin = b"#!/bin/sh\necho 'lomus 0.2.0'\n";
    let archive_bytes = make_tar_gz(&[("lomus", new_bin, 0o755, false)]);
    let digest = sha256_hex(&archive_bytes);
    let manifest = make_manifest(
        "https://github.com/Owaisshaikh11/lomus",
        "0.2.0",
        &archive_name,
        &digest,
    );
    let sums = format!("{digest}  {archive_name}\n");
    let (base_url, state) =
        spawn_mock_server(MockReleaseState::json(&manifest, sums, archive_bytes)).await;

    let mut opts = base_opts(base_url, &tmp, "0.1.0", true);
    opts.exe_path = Some(exe.clone());

    // Pre-seed a fresh cache claiming 0.1.0 — direct `lomus update` must ignore it and fetch fresh.
    let cache_path = opts.cache_path.clone().unwrap();
    save_cache(
        &cache_path,
        &UpdateCache {
            checked_at: Utc::now(),
            latest_version: "0.1.0".to_string(),
            dismissed_version: None,
            notes_url: "https://github.com/Owaisshaikh11/lomus/notes/v0.1.0".to_string(),
        },
    )
    .unwrap();

    let out = run_update_command(&opts, false, false).await;
    assert_eq!(out.exit_code, EXIT_OK, "stderr: {}", out.stderr);
    assert_eq!(state.manifest_hits.load(Ordering::SeqCst), 1);
    assert_eq!(state.archive_hits.load(Ordering::SeqCst), 1);
    assert!(out.stdout.contains("Verified"));
    assert!(out.stdout.contains("Checked"));
    assert!(out.stdout.contains("Updated"));
    assert!(out.stdout.contains("Notes:"));
    assert_eq!(fs::read(&exe).unwrap(), new_bin);
    assert!(
        !cache_path.exists(),
        "cache should be cleared after upgrade"
    );

    let run_ver = Command::new(&exe).arg("--version").output().unwrap();
    assert!(run_ver.status.success());
    assert_eq!(
        String::from_utf8_lossy(&run_ver.stdout).trim(),
        "lomus 0.2.0"
    );
}

#[tokio::test]
async fn apply_managed_install_returns_upgrade_hint_without_downloading() {
    let tmp = TempDir::new().unwrap();
    let exe = prepare_fake_exe(&tmp, b"old");
    fs::write(
        exe.parent().unwrap().join(DISABLE_MARKER_FILE),
        "Managed externally",
    )
    .unwrap();
    let (base_url, state) = spawn_mock_server(MockReleaseState {
        manifest_hits: Arc::new(AtomicUsize::new(0)),
        archive_hits: Arc::new(AtomicUsize::new(0)),
        manifest_status: StatusCode::INTERNAL_SERVER_ERROR,
        manifest_content_type: "text/plain".to_string(),
        manifest_body: String::new(),
        sums_body: String::new(),
        archive_bytes: vec![],
    })
    .await;

    let mut opts = base_opts(base_url, &tmp, "0.1.0", false);
    opts.exe_path = Some(exe);
    let out = run_update_command(&opts, false, false).await;
    assert_eq!(out.exit_code, EXIT_OK);
    assert!(out.stdout.contains("Managed externally"));
    assert_eq!(state.manifest_hits.load(Ordering::SeqCst), 0);
    assert_eq!(state.archive_hits.load(Ordering::SeqCst), 0);
}
