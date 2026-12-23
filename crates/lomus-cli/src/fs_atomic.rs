//! Atomic same-directory file writes shared by credentials and update cache state.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Removes a partially written temp file on drop unless defused after `fs::rename`.
struct TempCleanup(Option<PathBuf>);

impl Drop for TempCleanup {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = fs::remove_file(path);
        }
    }
}

/// Writes `bytes` to `path` atomically using a unique same-directory temp file,
/// `sync_all`, and rename.
///
/// On Unix, permissions are supplied at open time via `OpenOptionsExt::mode`
/// (never via post-open `set_permissions`):
/// - `Some(mode)` (e.g. `0o600` for credentials) creates the temp file directly with that mode.
/// - `None` uses `0o666`, so the process umask applies for non-secret files.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8], unix_mode: Option<u32>) -> io::Result<()> {
    let parent = match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };
    fs::create_dir_all(parent)?;

    let stem = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file");
    let pid = std::process::id();

    let (tmp_path, mut file) = loop {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".{stem}.tmp.{pid}.{seq}"));
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(unix_mode.unwrap_or(0o666));
        }
        #[cfg(not(unix))]
        let _ = unix_mode;

        match opts.open(&candidate) {
            Ok(file) => break (candidate, file),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    };

    let mut cleanup = TempCleanup(Some(tmp_path.clone()));
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp_path, path)?;
    cleanup.0 = None;
    Ok(())
}
