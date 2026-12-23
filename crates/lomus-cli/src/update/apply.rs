//! Safe same-directory archive download, SHA-256 verification, extraction,
//! `<staged_bin> --version` smoke check, and atomic `self-replace` swap.

use super::manifest::{ManifestAsset, ManifestError, expected_binary_name, validate_url};
use flate2::read::GzDecoder;
use futures::StreamExt;
use reqwest::Client;
use semver::Version;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, BufReader, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use tar::{Archive, EntryType};
use tempfile::{NamedTempFile, TempPath};
use thiserror::Error;
use zip::ZipArchive;

/// Maximum bytes retained from smoke-check stdout/stderr (remaining output is drained).
const SMOKE_CHECK_OUTPUT_CAP: usize = 64 * 1024;

/// Errors emitted while downloading, verifying, extracting, smoke-checking, or swapping.
#[derive(Debug, Error)]
pub enum ApplyError {
    #[error("{0}")]
    Manifest(#[from] ManifestError),

    #[error("network download failed: {0}")]
    Network(#[from] reqwest::Error),

    #[error("server returned HTTP {status} while downloading {url}")]
    HttpStatus { status: u16, url: String },

    #[error(
        "SHA-256 mismatch for {filename}: expected {expected}, got {actual} (aborting without modifying installed binary)"
    )]
    Sha256Mismatch {
        filename: String,
        expected: String,
        actual: String,
    },

    #[error(
        "SHA256SUMS.txt disagrees with release-manifest.json for {filename}: sums={sums}, manifest={manifest}"
    )]
    Sha256CrossCheckMismatch {
        filename: String,
        sums: String,
        manifest: String,
    },

    #[error("unsafe archive entry `{0}`")]
    UnsafeArchiveEntry(String),

    #[error("archive did not contain expected executable `{0}`")]
    MissingBinary(String),

    #[error("archive contained duplicate executable `{0}`")]
    DuplicateBinary(String),

    #[error("unsupported archive format for `{0}`")]
    UnsupportedArchive(String),

    #[error("failed to extract archive: {0}")]
    Archive(String),

    #[error("smoke check `{command}` failed: {detail}")]
    SmokeCheck { command: String, detail: String },

    #[error("failed to determine executable directory for `{0}`")]
    MissingParentDir(PathBuf),

    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
}

/// Result summary returned after a verified binary replacement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplyResult {
    pub bytes_downloaded: u64,
    pub sha256: String,
    pub target_exe: PathBuf,
}

/// Downloads an archive into a same-directory temp file while computing SHA-256 incrementally.
pub async fn download_archive_verified<F>(
    client: &Client,
    url: &str,
    allow_loopback_http: bool,
    target_dir: &Path,
    asset: &ManifestAsset,
    sums_sha256: &str,
    mut on_progress: F,
) -> Result<(TempPath, u64, String), ApplyError>
where
    F: FnMut(u64, Option<u64>),
{
    let manifest_sha = asset.sha256.to_ascii_lowercase();
    let sums_sha = sums_sha256.to_ascii_lowercase();
    if manifest_sha != sums_sha {
        return Err(ApplyError::Sha256CrossCheckMismatch {
            filename: asset.filename.clone(),
            sums: sums_sha,
            manifest: manifest_sha,
        });
    }

    let parsed_url = validate_url(url, allow_loopback_http)?;
    let response = client.get(parsed_url.clone()).send().await?;
    let status = response.status();
    if !status.is_success() {
        return Err(ApplyError::HttpStatus {
            status: status.as_u16(),
            url: parsed_url.to_string(),
        });
    }

    let total = response.content_length();
    let mut tmp = NamedTempFile::new_in(target_dir)?;
    let mut hasher = Sha256::new();
    let mut downloaded = 0u64;
    let mut stream = response.bytes_stream();

    while let Some(chunk) = stream.next().await {
        let bytes = chunk?;
        hasher.update(&bytes);
        tmp.write_all(&bytes)?;
        downloaded += bytes.len() as u64;
        on_progress(downloaded, total);
    }
    tmp.flush()?;
    tmp.as_file().sync_all()?;

    let actual_sha = hex::encode(hasher.finalize());
    if actual_sha != manifest_sha {
        return Err(ApplyError::Sha256Mismatch {
            filename: asset.filename.clone(),
            expected: manifest_sha,
            actual: actual_sha,
        });
    }

    Ok((tmp.into_temp_path(), downloaded, actual_sha))
}

/// Extracts the single expected binary from a verified `.tar.gz` or `.zip` archive into a
/// same-directory temp file, applies `0o755` on Unix, and closes the write handle before exec.
pub fn extract_binary_to_temp(
    archive_path: &Path,
    archive_filename: &str,
    target_triple: &str,
    target_dir: &Path,
) -> Result<TempPath, ApplyError> {
    let bin_name = expected_binary_name(target_triple);
    let mut staged = NamedTempFile::new_in(target_dir)?;

    if archive_filename.ends_with(".tar.gz") {
        extract_from_tar_gz(archive_path, bin_name, staged.as_file_mut())?;
    } else if archive_filename.ends_with(".zip") {
        extract_from_zip(archive_path, bin_name, staged.as_file_mut())?;
    } else {
        return Err(ApplyError::UnsupportedArchive(archive_filename.to_string()));
    }

    staged.flush()?;
    staged.as_file().sync_all()?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        staged
            .as_file()
            .set_permissions(fs::Permissions::from_mode(0o755))?;
    }

    // Close write descriptor before executing `<staged_bin> --version` to avoid ETXTBSY on Linux.
    Ok(staged.into_temp_path())
}

fn validate_archive_entry_path(raw: &Path) -> Result<Vec<String>, ApplyError> {
    let mut parts = Vec::new();
    for component in raw.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(seg) => parts.push(seg.to_string_lossy().into_owned()),
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(ApplyError::UnsafeArchiveEntry(
                    raw.to_string_lossy().into_owned(),
                ));
            }
        }
    }
    Ok(parts)
}

fn extract_from_tar_gz(
    archive_path: &Path,
    expected_bin: &str,
    out: &mut File,
) -> Result<(), ApplyError> {
    let file = File::open(archive_path)?;
    let decoder = GzDecoder::new(BufReader::new(file));
    let mut archive = Archive::new(decoder);
    let mut found = false;

    let entries = archive
        .entries()
        .map_err(|err| ApplyError::Archive(err.to_string()))?;
    for entry_result in entries {
        let mut entry = entry_result.map_err(|err| ApplyError::Archive(err.to_string()))?;
        let entry_path = entry
            .path()
            .map_err(|err| ApplyError::Archive(err.to_string()))?
            .into_owned();
        let parts = validate_archive_entry_path(&entry_path)?;
        let entry_type = entry.header().entry_type();

        if parts.len() == 1 && parts[0] == expected_bin {
            validate_single_binary_entry(
                matches!(entry_type, EntryType::Symlink | EntryType::Link) || !entry_type.is_file(),
                &entry_path.to_string_lossy(),
                expected_bin,
                &mut found,
            )?;
            io::copy(&mut entry, out)?;
        }
    }

    if !found {
        return Err(ApplyError::MissingBinary(expected_bin.to_string()));
    }
    Ok(())
}

fn extract_from_zip(
    archive_path: &Path,
    expected_bin: &str,
    out: &mut File,
) -> Result<(), ApplyError> {
    let file = File::open(archive_path)?;
    let mut archive = ZipArchive::new(BufReader::new(file))
        .map_err(|err| ApplyError::Archive(err.to_string()))?;
    let mut found = false;

    for idx in 0..archive.len() {
        let mut entry = archive
            .by_index(idx)
            .map_err(|err| ApplyError::Archive(err.to_string()))?;
        let raw_name = entry
            .name()
            .map_err(|err| ApplyError::Archive(err.to_string()))?
            .into_owned();
        let parts = validate_archive_entry_path(Path::new(&raw_name))?;
        let is_symlink = entry.is_symlink()
            || entry
                .unix_mode()
                .is_some_and(|mode| (mode & 0o170000) == 0o120000);

        if parts.len() == 1 && parts[0] == expected_bin {
            validate_single_binary_entry(
                is_symlink || entry.is_dir(),
                &raw_name,
                expected_bin,
                &mut found,
            )?;
            let mut limited = (&mut entry).take(512 * 1024 * 1024);
            io::copy(&mut limited, out)?;
        }
    }

    if !found {
        return Err(ApplyError::MissingBinary(expected_bin.to_string()));
    }
    Ok(())
}

fn validate_single_binary_entry(
    is_unsafe: bool,
    raw_name: &str,
    expected_bin: &str,
    found: &mut bool,
) -> Result<(), ApplyError> {
    if is_unsafe {
        return Err(ApplyError::UnsafeArchiveEntry(raw_name.to_string()));
    }
    if *found {
        return Err(ApplyError::DuplicateBinary(expected_bin.to_string()));
    }
    *found = true;
    Ok(())
}

/// Timeout for the `<staged_bin> --version` smoke check.
const SMOKE_CHECK_TIMEOUT: Duration = Duration::from_secs(10);

fn drain_pipe_capped<R: Read + Send + 'static>(pipe: Option<R>) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let Some(mut reader) = pipe else {
            return String::new();
        };
        let mut captured = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if captured.len() < SMOKE_CHECK_OUTPUT_CAP {
                        let remaining = SMOKE_CHECK_OUTPUT_CAP - captured.len();
                        captured.extend_from_slice(&chunk[..n.min(remaining)]);
                    }
                }
            }
        }
        String::from_utf8_lossy(&captured).into_owned()
    })
}

/// Runs `<staged_bin> --version` and verifies exit 0 and exact `lomus <expected_version>` output.
pub async fn smoke_check_binary(
    staged_path: &Path,
    expected_version: &Version,
) -> Result<(), ApplyError> {
    let path = staged_path.to_path_buf();
    let expected = format!("lomus {expected_version}");
    tokio::task::spawn_blocking(move || smoke_check_blocking(&path, &expected))
        .await
        .map_err(|err| ApplyError::SmokeCheck {
            command: format!("{} --version", staged_path.display()),
            detail: err.to_string(),
        })?
}

fn smoke_check_blocking(staged_path: &Path, expected: &str) -> Result<(), ApplyError> {
    let cmd_label = format!("{} --version", staged_path.display());
    let mut child = Command::new(staged_path)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| ApplyError::SmokeCheck {
            command: cmd_label.clone(),
            detail: err.to_string(),
        })?;

    // Drain both pipes concurrently so a chatty binary cannot fill the 64 KiB pipe buffer and stall.
    let stdout_handle = drain_pipe_capped(child.stdout.take());
    let stderr_handle = drain_pipe_capped(child.stderr.take());

    let deadline = Instant::now() + SMOKE_CHECK_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stdout_handle.join();
                    let _ = stderr_handle.join();
                    return Err(ApplyError::SmokeCheck {
                        command: cmd_label,
                        detail: "timed out after 10s".to_string(),
                    });
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_handle.join();
                let _ = stderr_handle.join();
                return Err(ApplyError::SmokeCheck {
                    command: cmd_label,
                    detail: err.to_string(),
                });
            }
        }
    };

    let stdout_buf = stdout_handle.join().unwrap_or_default();
    let stderr_buf = stderr_handle.join().unwrap_or_default();

    if !status.success() {
        let stderr = stderr_buf.trim();
        let detail = if stderr.is_empty() {
            format!("exited with status {status}")
        } else {
            format!("exited with status {status}: {stderr}")
        };
        return Err(ApplyError::SmokeCheck {
            command: cmd_label,
            detail,
        });
    }

    let actual = stdout_buf.trim();
    if actual != expected {
        return Err(ApplyError::SmokeCheck {
            command: cmd_label,
            detail: format!("expected `{expected}`, got `{actual}`"),
        });
    }
    Ok(())
}

/// Parameters for [`verify_extract_smoke_and_swap`].
pub struct SwapRequest<'a> {
    pub archive_path: &'a Path,
    pub archive_filename: &'a str,
    pub target_triple: &'a str,
    pub expected_version: &'a Version,
    pub target_exe: &'a Path,
    pub use_self_replace: bool,
}

/// Verifies, extracts, smoke-checks, and swaps a release archive onto `target_exe`.
///
/// When `use_self_replace` is `true` (production), replaces the running executable via
/// `self_replace::self_replace`. When `false` (temp-dir tests), atomically renames the
/// staged binary onto `target_exe` so the test runner binary is never touched.
pub async fn verify_extract_smoke_and_swap(req: &SwapRequest<'_>) -> Result<(), ApplyError> {
    let target_dir = req
        .target_exe
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .ok_or_else(|| ApplyError::MissingParentDir(req.target_exe.to_path_buf()))?;

    let staged = extract_binary_to_temp(
        req.archive_path,
        req.archive_filename,
        req.target_triple,
        target_dir,
    )?;
    smoke_check_binary(&staged, req.expected_version).await?;

    if req.use_self_replace {
        self_replace::self_replace(&staged)?;
    } else {
        staged.persist(req.target_exe).map_err(|err| err.error)?;
    }
    Ok(())
}
