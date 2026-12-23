//! 24-hour TTL update-check cache persisted atomically under the OS cache directory.

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Cache freshness window (24 hours).
pub const CACHE_TTL_SECS: i64 = 24 * 60 * 60;

/// Persisted state for update checks and TUI notice dismissal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateCache {
    pub checked_at: DateTime<Utc>,
    pub latest_version: String,
    pub dismissed_version: Option<String>,
    pub notes_url: String,
}

impl UpdateCache {
    /// Returns `true` when `checked_at` is within the 24-hour TTL relative to `now`.
    pub fn is_fresh(&self, now: DateTime<Utc>) -> bool {
        now >= self.checked_at && (now - self.checked_at) < Duration::seconds(CACHE_TTL_SECS)
    }
}

/// Resolves the OS cache path for `update-check.json`:
/// - Unix: `$XDG_CACHE_HOME/lomus/update-check.json` (fallback `$HOME/.cache/lomus/update-check.json`)
/// - Windows: `%LOCALAPPDATA%\lomus\cache\update-check.json`
pub fn default_cache_path() -> Option<PathBuf> {
    #[cfg(unix)]
    {
        if let Ok(xdg) = std::env::var("XDG_CACHE_HOME")
            && !xdg.trim().is_empty()
        {
            return Some(PathBuf::from(xdg).join("lomus").join("update-check.json"));
        }
        if let Ok(home) = std::env::var("HOME")
            && !home.trim().is_empty()
        {
            return Some(
                PathBuf::from(home)
                    .join(".cache")
                    .join("lomus")
                    .join("update-check.json"),
            );
        }
        None
    }
    #[cfg(windows)]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA")
            && !local.trim().is_empty()
        {
            return Some(
                PathBuf::from(local)
                    .join("lomus")
                    .join("cache")
                    .join("update-check.json"),
            );
        }
        None
    }
    #[cfg(not(any(unix, windows)))]
    {
        None
    }
}

/// Loads `update-check.json`, failing open (`None`) on missing, unreadable, or corrupt files.
pub fn load_cache(path: &Path) -> Option<UpdateCache> {
    let raw = fs::read_to_string(path).ok()?;
    if raw.trim().is_empty() {
        return None;
    }
    serde_json::from_str(&raw).ok()
}

/// Writes `update-check.json` atomically with standard umask permissions.
pub fn save_cache(path: &Path, cache: &UpdateCache) -> io::Result<()> {
    let body = serde_json::to_vec_pretty(cache)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    crate::fs_atomic::write_atomic(path, &body, None)
}

/// Atomically persists `dismissed_version` so the Notice Strip stays quiet until a newer release.
pub fn persist_dismissed_version(path: &Path, version: &str) -> io::Result<UpdateCache> {
    let mut cache = load_cache(path).unwrap_or_else(|| UpdateCache {
        checked_at: Utc::now(),
        latest_version: version.to_string(),
        dismissed_version: None,
        notes_url: String::new(),
    });
    cache.dismissed_version = Some(version.to_string());
    save_cache(path, &cache)?;
    Ok(cache)
}

/// Removes `update-check.json` if it exists (called after a successful upgrade).
pub fn clear_cache(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}
