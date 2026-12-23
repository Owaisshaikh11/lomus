//! Zero-quota `release-manifest.json` & `SHA256SUMS.txt` fetching and validation.

use reqwest::header::CONTENT_TYPE;
use reqwest::redirect::Policy;
use reqwest::{Client, Url};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Duration;
use thiserror::Error;

/// Fixed zero-quota static manifest URL on GitHub Releases (never hits `api.github.com`).
pub const DEFAULT_MANIFEST_URL: &str =
    "https://github.com/Owaisshaikh11/lomus/releases/latest/download/release-manifest.json";

/// Release download base URL template (`<base>/<tag>/<filename>`).
pub const DEFAULT_RELEASE_DOWNLOAD_BASE: &str =
    "https://github.com/Owaisshaikh11/lomus/releases/download";

/// Strict timeout for background update checks.
pub const BACKGROUND_CHECK_TIMEOUT: Duration = Duration::from_secs(3);

/// Timeout for explicit manifest/checksum fetches.
pub const DIRECT_MANIFEST_TIMEOUT: Duration = Duration::from_secs(15);

/// Timeout for streaming release archive downloads.
pub const ASSET_DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(180);

/// Parsed `release-manifest.json` payload matching `.github/workflows/release.yml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseManifest {
    pub version: String,
    pub tag: String,
    pub published_at: String,
    pub notes_url: String,
    pub assets: BTreeMap<String, ManifestAsset>,
}

/// Platform archive entry inside [`ReleaseManifest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestAsset {
    pub filename: String,
    pub sha256: String,
}

/// Errors encountered while fetching or validating release metadata.
#[derive(Debug, Error)]
pub enum ManifestError {
    #[error("refusing insecure URL `{0}` (HTTPS required)")]
    InsecureUrl(String),

    #[error("network request failed: {0}")]
    Network(#[from] reqwest::Error),

    #[error("server returned HTTP {status} for {url}")]
    HttpStatus { status: u16, url: String },

    #[error("unexpected HTML response (possible captive portal) from {0}")]
    CaptivePortal(String),

    #[error("invalid JSON in release manifest: {0}")]
    InvalidJson(#[from] serde_json::Error),

    #[error("invalid version `{0}` in release manifest")]
    InvalidVersion(String),

    #[error("invalid release manifest: {0}")]
    InvalidManifest(String),

    #[error("no release asset found for target `{0}`")]
    MissingAsset(String),

    #[error("SHA256SUMS.txt validation failed: {0}")]
    Sha256Sums(String),
}

/// Canonical release target triple for the compiled platform.
pub fn current_target_triple() -> Option<&'static str> {
    if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some("x86_64-unknown-linux-musl")
    } else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        Some("x86_64-pc-windows-msvc")
    } else {
        None
    }
}

/// Expected archive filename for a given version and target triple.
pub fn expected_archive_filename(version: &Version, target: &str) -> Option<String> {
    match target {
        "x86_64-unknown-linux-musl" => Some(format!("lomus-v{version}-{target}.tar.gz")),
        "x86_64-pc-windows-msvc" => Some(format!("lomus-v{version}-{target}.zip")),
        _ => None,
    }
}

/// Expected executable name inside the release archive for `target`.
pub fn expected_binary_name(target: &str) -> &'static str {
    if target.contains("windows") {
        "lomus.exe"
    } else {
        "lomus"
    }
}

/// Builds a `reqwest::Client` that enforces HTTPS (allowing loopback HTTP only when overridden)
/// across all redirect hops.
pub fn build_http_client(
    timeout: Duration,
    allow_loopback_http: bool,
) -> Result<Client, ManifestError> {
    let policy = Policy::custom(move |attempt| {
        if attempt.previous().len() >= 10 {
            return attempt.error("too many redirects");
        }
        if let Err(err) = validate_url(attempt.url().as_str(), allow_loopback_http) {
            return attempt.error(err);
        }
        attempt.follow()
    });

    let client = Client::builder()
        .timeout(timeout)
        .redirect(policy)
        .user_agent(concat!("lomus/", env!("CARGO_PKG_VERSION")))
        .build()?;
    Ok(client)
}

/// Validates that `raw` uses HTTPS, or loopback HTTP when `allow_loopback_http` is enabled.
pub fn validate_url(raw: &str, allow_loopback_http: bool) -> Result<Url, ManifestError> {
    let url = Url::parse(raw).map_err(|_| ManifestError::InsecureUrl(raw.to_string()))?;
    match url.scheme() {
        "https" => Ok(url),
        "http" if allow_loopback_http && is_loopback_host(&url) => Ok(url),
        _ => Err(ManifestError::InsecureUrl(raw.to_string())),
    }
}

fn is_loopback_host(url: &Url) -> bool {
    match url.host_str() {
        Some(host) => {
            let trimmed = host.trim_start_matches('[').trim_end_matches(']');
            trimmed.eq_ignore_ascii_case("localhost") || trimmed == "127.0.0.1" || trimmed == "::1"
        }
        None => false,
    }
}

/// Resolves the `release-manifest.json` URL (or `<base>/release-manifest.json` for overrides).
pub fn manifest_url(base_url_override: Option<&str>) -> String {
    match base_url_override {
        Some(base) => format!("{}/release-manifest.json", base.trim_end_matches('/')),
        None => DEFAULT_MANIFEST_URL.to_string(),
    }
}

/// Resolves a release asset URL (pinned to `<tag>` on GitHub to avoid mid-update races).
pub fn release_asset_url(base_url_override: Option<&str>, tag: &str, filename: &str) -> String {
    match base_url_override {
        Some(base) => format!("{}/{filename}", base.trim_end_matches('/')),
        None => format!("{DEFAULT_RELEASE_DOWNLOAD_BASE}/{tag}/{filename}"),
    }
}

/// Parses a SemVer string (with optional leading `v`), returning `Ok(None)` for prereleases.
pub fn parse_stable_semver(raw: &str) -> Result<Option<Version>, ManifestError> {
    let stripped = raw.trim().strip_prefix('v').unwrap_or(raw.trim());
    let version =
        Version::parse(stripped).map_err(|_| ManifestError::InvalidVersion(raw.to_string()))?;
    if !version.pre.is_empty() {
        return Ok(None);
    }
    Ok(Some(version))
}

async fn fetch_text_checked(
    client: &Client,
    url: &str,
    allow_loopback_http: bool,
    reject_html_content_type: bool,
) -> Result<String, ManifestError> {
    let parsed_url = validate_url(url, allow_loopback_http)?;
    let response = client.get(parsed_url.clone()).send().await?;
    let status = response.status();
    if !status.is_success() {
        return Err(ManifestError::HttpStatus {
            status: status.as_u16(),
            url: parsed_url.to_string(),
        });
    }
    if reject_html_content_type {
        let is_html = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|ct| ct.to_ascii_lowercase().contains("text/html"));
        if is_html {
            return Err(ManifestError::CaptivePortal(parsed_url.to_string()));
        }
    }
    let body = response.text().await?;
    if body.trim_start().starts_with('<') {
        return Err(ManifestError::CaptivePortal(parsed_url.to_string()));
    }
    Ok(body)
}

/// Fetches and validates `release-manifest.json`.
pub async fn fetch_manifest(
    client: &Client,
    url: &str,
    allow_loopback_http: bool,
) -> Result<ReleaseManifest, ManifestError> {
    let body = fetch_text_checked(client, url, allow_loopback_http, true).await?;
    let manifest: ReleaseManifest = serde_json::from_str(&body)?;
    validate_manifest(&manifest, allow_loopback_http)?;
    Ok(manifest)
}

/// Validates manifest invariants (SemVer, matching tag, HTTPS `notes_url`, hex SHA-256, filenames).
pub fn validate_manifest(
    manifest: &ReleaseManifest,
    allow_loopback_http: bool,
) -> Result<Version, ManifestError> {
    let version = Version::parse(manifest.version.trim())
        .map_err(|_| ManifestError::InvalidVersion(manifest.version.clone()))?;
    let expected_tag = format!("v{version}");
    if manifest.tag != expected_tag {
        return Err(ManifestError::InvalidManifest(format!(
            "tag `{}` does not match version `{expected_tag}`",
            manifest.tag
        )));
    }
    validate_url(&manifest.notes_url, allow_loopback_http)?;

    for (target, asset) in &manifest.assets {
        if !is_valid_sha256_hex(&asset.sha256) {
            return Err(ManifestError::InvalidManifest(format!(
                "invalid sha256 digest for target `{target}`"
            )));
        }
        if let Some(expected_name) = expected_archive_filename(&version, target)
            && asset.filename != expected_name
        {
            return Err(ManifestError::InvalidManifest(format!(
                "unexpected archive filename `{}` for target `{target}` (expected `{expected_name}`)",
                asset.filename
            )));
        }
    }

    Ok(version)
}

/// Fetches `SHA256SUMS.txt` and returns its raw text.
pub async fn fetch_sha256sums(
    client: &Client,
    url: &str,
    allow_loopback_http: bool,
) -> Result<String, ManifestError> {
    fetch_text_checked(client, url, allow_loopback_http, false).await
}

/// Looks up the expected lowercase SHA-256 digest for `filename` inside `SHA256SUMS.txt`.
pub fn lookup_sha256sum(content: &str, filename: &str) -> Result<String, ManifestError> {
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.splitn(2, |c: char| c.is_ascii_whitespace());
        let Some(digest) = parts.next() else {
            continue;
        };
        let Some(rest) = parts.next() else {
            continue;
        };
        let entry_name = rest.trim().strip_prefix('*').unwrap_or(rest.trim());
        if entry_name == filename {
            if !is_valid_sha256_hex(digest) {
                return Err(ManifestError::Sha256Sums(format!(
                    "malformed digest for `{filename}`"
                )));
            }
            return Ok(digest.to_ascii_lowercase());
        }
    }
    Err(ManifestError::Sha256Sums(format!(
        "entry `{filename}` not found in SHA256SUMS.txt"
    )))
}

fn is_valid_sha256_hex(raw: &str) -> bool {
    raw.len() == 64 && raw.bytes().all(|b| b.is_ascii_hexdigit())
}
