//! Self-update checking, package-manager guards, caching, and safe binary replacement.
//!
//! Designed to be reused directly by `lomus update` and the future Desktop TUI (#138).

pub mod apply;
pub mod cache;
pub mod config;
pub mod guard;
pub mod manifest;
pub mod output;

pub use cache::{
    CACHE_TTL_SECS, UpdateCache, clear_cache, default_cache_path, load_cache,
    persist_dismissed_version, save_cache,
};
pub use config::{
    ENV_NO_UPDATE_CHECK, is_update_check_disabled, is_update_check_disabled_from, parse_env_bool,
    parse_updates_check_toml, resolve_config_path, should_skip_background_check,
    should_skip_background_check_with,
};
pub use guard::{
    DISABLE_MARKER_FILE, ManagedInstall, detect_managed_install, detect_managed_install_with,
};
pub use manifest::{
    ASSET_DOWNLOAD_TIMEOUT, BACKGROUND_CHECK_TIMEOUT, DEFAULT_MANIFEST_URL,
    DEFAULT_RELEASE_DOWNLOAD_BASE, DIRECT_MANIFEST_TIMEOUT, ManifestAsset, ManifestError,
    ReleaseManifest, current_target_triple, expected_archive_filename, expected_binary_name,
    fetch_manifest, fetch_sha256sums, lookup_sha256sum, manifest_url, parse_stable_semver,
    release_asset_url, validate_manifest, validate_url,
};
pub use output::{DownloadProgress, StatusKind, UpdatePrinter, format_bytes};

use apply::{ApplyError, SwapRequest, download_archive_verified, verify_extract_smoke_and_swap};
use chrono::Utc;
use semver::Version;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;
use thiserror::Error;

/// Exit code when up-to-date or update completed cleanly.
pub const EXIT_OK: u8 = 0;

/// Exit code when an update check or apply fails.
pub const EXIT_ERROR: u8 = 1;

/// Exit code when `lomus update --check` detects a newer stable release.
pub const EXIT_UPDATE_AVAILABLE: u8 = 10;

/// JSON payload emitted by `lomus update --check --json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateCheckReport {
    pub current: String,
    pub latest: Option<String>,
    pub update_available: bool,
    pub managed_by: Option<String>,
    pub notes_url: Option<String>,
}

/// Structured output + exit code returned by CLI update commands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateCommandOutput {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: u8,
}

/// Configuration options for update checks and upgrades (injectable for mock `axum` tests).
#[derive(Debug, Clone)]
pub struct UpdateOptions {
    pub current_version: Version,
    pub target_triple: Option<String>,
    pub base_url_override: Option<String>,
    pub cache_path: Option<PathBuf>,
    pub explicit_data_dir: Option<PathBuf>,
    pub exe_path: Option<PathBuf>,
    pub use_cache: bool,
    pub honor_opt_out: bool,
    pub timeout: Duration,
    pub use_self_replace: bool,
    pub printer: UpdatePrinter,
}

impl UpdateOptions {
    /// Production defaults for explicit CLI commands (`lomus update` / `lomus update --check`).
    pub fn for_cli(explicit_data_dir: Option<PathBuf>, use_cache: bool) -> Self {
        let current_version =
            Version::parse(env!("CARGO_PKG_VERSION")).expect("CARGO_PKG_VERSION is valid SemVer");
        Self {
            current_version,
            target_triple: current_target_triple().map(str::to_string),
            base_url_override: None,
            cache_path: default_cache_path(),
            explicit_data_dir,
            exe_path: std::env::current_exe().ok(),
            use_cache,
            honor_opt_out: true,
            timeout: DIRECT_MANIFEST_TIMEOUT,
            use_self_replace: true,
            printer: UpdatePrinter::detect(),
        }
    }

    /// Defaults for silent background checks (3s timeout, 24h cache, plain output).
    pub fn for_background(explicit_data_dir: Option<PathBuf>) -> Self {
        let mut opts = Self::for_cli(explicit_data_dir, true);
        opts.timeout = BACKGROUND_CHECK_TIMEOUT;
        opts.printer = UpdatePrinter::plain();
        opts
    }

    fn allow_loopback_http(&self) -> bool {
        self.base_url_override.is_some()
    }
}

/// Errors returned by [`check_for_update`].
#[derive(Debug, Error)]
pub enum UpdateError {
    #[error("{0}")]
    Manifest(#[from] ManifestError),

    #[error("{0}")]
    Apply(#[from] ApplyError),

    #[error("unsupported platform target for self-update")]
    UnsupportedPlatform,

    #[error("failed to locate the current lomus executable")]
    MissingExecutable,
}

/// Outcome of [`check_for_update_detailed`] indicating whether the check was skipped via opt-out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckOutcome {
    pub report: UpdateCheckReport,
    pub skipped_by_opt_out: bool,
    pub cache_hit: bool,
}

/// Checks for a newer stable release, honoring opt-out rules and the 24h TTL cache when enabled.
pub async fn check_for_update(opts: &UpdateOptions) -> Result<UpdateCheckReport, UpdateError> {
    Ok(check_for_update_detailed(opts).await?.report)
}

/// Same as [`check_for_update`], returning opt-out and cache-hit metadata for CLI/test inspection.
pub async fn check_for_update_detailed(opts: &UpdateOptions) -> Result<CheckOutcome, UpdateError> {
    let managed = opts.exe_path.as_deref().and_then(detect_managed_install);
    let managed_by = managed.as_ref().map(|m| m.kind_id().to_string());

    if opts.honor_opt_out && is_update_check_disabled(opts.explicit_data_dir.as_deref()) {
        return Ok(CheckOutcome {
            report: UpdateCheckReport {
                current: opts.current_version.to_string(),
                latest: None,
                update_available: false,
                managed_by,
                notes_url: None,
            },
            skipped_by_opt_out: true,
            cache_hit: false,
        });
    }

    let now = Utc::now();
    if opts.use_cache
        && let Some(cache_path) = opts.cache_path.as_deref()
        && let Some(cached) = load_cache(cache_path)
        && cached.is_fresh(now)
    {
        let latest_ver = parse_stable_semver(&cached.latest_version).ok().flatten();
        let update_available = latest_ver
            .as_ref()
            .is_some_and(|latest| latest > &opts.current_version);
        return Ok(CheckOutcome {
            report: UpdateCheckReport {
                current: opts.current_version.to_string(),
                latest: latest_ver.map(|v| v.to_string()),
                update_available,
                managed_by,
                notes_url: (!cached.notes_url.is_empty()).then_some(cached.notes_url),
            },
            skipped_by_opt_out: false,
            cache_hit: true,
        });
    }

    let allow_loopback = opts.allow_loopback_http();
    let client = manifest::build_http_client(opts.timeout, allow_loopback)?;
    let url = manifest_url(opts.base_url_override.as_deref());
    let manifest = fetch_manifest(&client, &url, allow_loopback).await?;

    // Ignore prerelease tags cleanly so users only receive stable SemVer releases.
    let latest_ver = parse_stable_semver(&manifest.version)?;
    let (latest_str, update_available, notes_url) = match latest_ver {
        Some(ver) => {
            let available = ver > opts.current_version;
            (
                Some(ver.to_string()),
                available,
                Some(manifest.notes_url.clone()),
            )
        }
        None => (None, false, None),
    };

    if let Some(cache_path) = opts.cache_path.as_deref()
        && let Some(latest_for_cache) = latest_str.as_deref()
    {
        let existing_dismissed = load_cache(cache_path).and_then(|c| c.dismissed_version);
        let entry = UpdateCache {
            checked_at: now,
            latest_version: latest_for_cache.to_string(),
            dismissed_version: existing_dismissed,
            notes_url: manifest.notes_url,
        };
        // Cache persistence is best-effort and must never break an update check.
        let _ = save_cache(cache_path, &entry);
    }

    Ok(CheckOutcome {
        report: UpdateCheckReport {
            current: opts.current_version.to_string(),
            latest: latest_str,
            update_available,
            managed_by,
            notes_url,
        },
        skipped_by_opt_out: false,
        cache_hit: false,
    })
}

/// Silent, fail-open background check helper for TUI startup (#138).
///
/// Automatically skips when `CI` is set, stdout/stderr are non-interactive TTYs,
/// running under tests, or opted out via env/config.
pub async fn check_for_update_background(opts: &UpdateOptions) -> Option<UpdateCheckReport> {
    if should_skip_background_check() {
        return None;
    }
    let mut bg = opts.clone();
    bg.timeout = BACKGROUND_CHECK_TIMEOUT;
    bg.use_cache = true;
    bg.honor_opt_out = true;
    check_for_update(&bg).await.ok()
}

/// Executes `lomus update --check [--json]` or direct `lomus update`.
pub async fn run_update_command(
    opts: &UpdateOptions,
    check_only: bool,
    json: bool,
) -> UpdateCommandOutput {
    if check_only {
        return run_check_subcommand(opts, json).await;
    }
    run_apply_subcommand(opts).await
}

async fn run_check_subcommand(opts: &UpdateOptions, json: bool) -> UpdateCommandOutput {
    match check_for_update_detailed(opts).await {
        Ok(outcome) => {
            let exit_code = if outcome.report.update_available {
                EXIT_UPDATE_AVAILABLE
            } else {
                EXIT_OK
            };
            let stdout = if json {
                match serde_json::to_string_pretty(&outcome.report) {
                    Ok(rendered) => rendered,
                    Err(err) => {
                        return UpdateCommandOutput {
                            stdout: String::new(),
                            stderr: format!("error: failed to serialize update report: {err}"),
                            exit_code: EXIT_ERROR,
                        };
                    }
                }
            } else {
                opts.printer
                    .format_check_report(&outcome.report, outcome.skipped_by_opt_out)
            };
            UpdateCommandOutput {
                stdout,
                stderr: String::new(),
                exit_code,
            }
        }
        Err(err) => UpdateCommandOutput {
            stdout: String::new(),
            stderr: opts
                .printer
                .status_line(StatusKind::Error, "Failed", &err.to_string()),
            exit_code: EXIT_ERROR,
        },
    }
}

async fn run_apply_subcommand(opts: &UpdateOptions) -> UpdateCommandOutput {
    let exe_path = match opts.exe_path.clone() {
        Some(path) => path,
        None => {
            return UpdateCommandOutput {
                stdout: String::new(),
                stderr: opts.printer.status_line(
                    StatusKind::Error,
                    "Failed",
                    &UpdateError::MissingExecutable.to_string(),
                ),
                exit_code: EXIT_ERROR,
            };
        }
    };

    // Guard check MUST run before downloading or touching anything.
    if let Some(managed) = detect_managed_install(&exe_path) {
        return UpdateCommandOutput {
            stdout: opts.printer.format_managed_install(&managed),
            stderr: String::new(),
            exit_code: EXIT_OK,
        };
    }

    match apply_upgrade(opts, &exe_path).await {
        Ok(lines) => UpdateCommandOutput {
            stdout: lines.join("\n"),
            stderr: String::new(),
            exit_code: EXIT_OK,
        },
        Err(err) => UpdateCommandOutput {
            stdout: String::new(),
            stderr: opts
                .printer
                .status_line(StatusKind::Error, "Failed", &err.to_string()),
            exit_code: EXIT_ERROR,
        },
    }
}

fn emit_or_buffer(printer: &UpdatePrinter, lines: &mut Vec<String>, line: String) {
    if printer.is_tty() {
        println!("{line}");
    } else {
        lines.push(line);
    }
}

async fn apply_upgrade(opts: &UpdateOptions, exe_path: &Path) -> Result<Vec<String>, UpdateError> {
    let target = opts
        .target_triple
        .as_deref()
        .ok_or(UpdateError::UnsupportedPlatform)?;
    let allow_loopback = opts.allow_loopback_http();
    let manifest_client = manifest::build_http_client(DIRECT_MANIFEST_TIMEOUT, allow_loopback)?;
    let m_url = manifest_url(opts.base_url_override.as_deref());
    let mut lines = Vec::new();
    emit_or_buffer(
        &opts.printer,
        &mut lines,
        opts.printer
            .status_line(StatusKind::Step, "Checking", "release-manifest.json"),
    );

    let manifest = fetch_manifest(&manifest_client, &m_url, allow_loopback).await?;

    let Some(latest_ver) = parse_stable_semver(&manifest.version)? else {
        lines.push(opts.printer.status_line(
            StatusKind::Ok,
            "Up to date",
            &format!("v{} is the latest stable release", opts.current_version),
        ));
        return Ok(lines);
    };

    if latest_ver <= opts.current_version {
        lines.push(opts.printer.status_line(
            StatusKind::Ok,
            "Up to date",
            &format!("v{} is the latest release", opts.current_version),
        ));
        return Ok(lines);
    }

    let asset = manifest
        .assets
        .get(target)
        .ok_or_else(|| ManifestError::MissingAsset(target.to_string()))?;

    let sums_url = release_asset_url(
        opts.base_url_override.as_deref(),
        &manifest.tag,
        "SHA256SUMS.txt",
    );
    let sums_body = fetch_sha256sums(&manifest_client, &sums_url, allow_loopback).await?;
    let sums_sha = lookup_sha256sum(&sums_body, &asset.filename)?;

    let target_dir = exe_path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .ok_or_else(|| ApplyError::MissingParentDir(exe_path.to_path_buf()))?;

    let dl_client = manifest::build_http_client(ASSET_DOWNLOAD_TIMEOUT, allow_loopback)?;
    let archive_url = release_asset_url(
        opts.base_url_override.as_deref(),
        &manifest.tag,
        &asset.filename,
    );

    let mut progress = opts.printer.progress_reporter(asset.filename.clone());
    let download_res = download_archive_verified(
        &dl_client,
        &archive_url,
        allow_loopback,
        target_dir,
        asset,
        &sums_sha,
        |downloaded, total| progress.update(downloaded, total),
    )
    .await;

    let (archive_tmp, bytes_downloaded, _sha) = match download_res {
        Ok(ok) => ok,
        Err(err) => {
            progress.clear();
            return Err(err.into());
        }
    };
    let dl_line = progress.finish(bytes_downloaded);
    if !opts.printer.is_tty() {
        lines.push(dl_line);
    }
    emit_or_buffer(
        &opts.printer,
        &mut lines,
        opts.printer.status_line(
            StatusKind::Ok,
            "Verified",
            "SHA-256 matched manifest & SHA256SUMS.txt",
        ),
    );

    verify_extract_smoke_and_swap(&SwapRequest {
        archive_path: &archive_tmp,
        archive_filename: &asset.filename,
        target_triple: target,
        expected_version: &latest_ver,
        target_exe: exe_path,
        use_self_replace: opts.use_self_replace,
    })
    .await?;

    emit_or_buffer(
        &opts.printer,
        &mut lines,
        opts.printer
            .status_line(StatusKind::Ok, "Checked", &format!("lomus {latest_ver}")),
    );

    if let Some(cache_path) = opts.cache_path.as_deref() {
        let _ = clear_cache(cache_path);
    }

    lines.push(opts.printer.format_updated(
        &opts.current_version.to_string(),
        &latest_ver.to_string(),
        exe_path,
        &manifest.notes_url,
    ));

    Ok(lines)
}
