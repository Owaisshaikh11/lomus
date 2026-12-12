use std::fs;
use std::io;
use std::path::Path;
use std::thread;
use std::time::{Duration, UNIX_EPOCH};
use uuid::Uuid;

/// OS-edge adapter for filesystem mutations and sharing-violation detection/retry policy.
pub trait FsOps: Send + Sync {
    fn rename_file(&self, from: &Path, to: &Path) -> io::Result<()>;
    fn rename_dir(&self, from: &Path, to: &Path) -> io::Result<()>;
    fn remove_file(&self, path: &Path) -> io::Result<()> {
        fs::remove_file(path)
    }

    fn is_sharing_violation(&self, err: &io::Error) -> bool {
        is_os_sharing_violation(err)
    }

    /// Retry backoff schedule (3 retries totaling ~1s by default).
    fn retry_delays(&self) -> Vec<Duration> {
        vec![
            Duration::from_millis(330),
            Duration::from_millis(335),
            Duration::from_millis(335),
        ]
    }
}

/// Production [`FsOps`] backed by `std::fs` and OS sharing-violation error codes.
#[derive(Debug, Default, Clone, Copy)]
pub struct RealFsOps;

impl FsOps for RealFsOps {
    fn rename_file(&self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }

    fn rename_dir(&self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        fs::remove_file(path)
    }
}

/// Returns `true` for OS file-lock / sharing-violation errors (Windows `ERROR_SHARING_VIOLATION` /
/// `ERROR_LOCK_VIOLATION` or Unix `EBUSY` / `ResourceBusy`).
pub fn is_os_sharing_violation(err: &io::Error) -> bool {
    if err.kind() == io::ErrorKind::ResourceBusy {
        return true;
    }
    #[cfg(windows)]
    if matches!(err.raw_os_error(), Some(32 | 33)) {
        return true;
    }
    #[cfg(unix)]
    if matches!(err.raw_os_error(), Some(16 | 26)) {
        // EBUSY (16) or ETXTBSY (26)
        return true;
    }
    false
}

/// Runs `op` with up to `fs_ops.retry_delays().len()` retries when `is_sharing_violation` holds.
///
/// Returns `(result, attempts_made)`.
pub fn retry_on_sharing_violation<F>(fs_ops: &dyn FsOps, mut op: F) -> (io::Result<()>, usize)
where
    F: FnMut() -> io::Result<()>,
{
    let delays = fs_ops.retry_delays();
    let mut attempts = 0usize;

    loop {
        attempts += 1;
        match op() {
            Ok(()) => return (Ok(()), attempts),
            Err(err) => {
                if fs_ops.is_sharing_violation(&err) && attempts <= delays.len() {
                    thread::sleep(delays[attempts - 1]);
                    continue;
                }
                return (Err(err), attempts);
            }
        }
    }
}

/// Returns `true` when `from` differs only in case from `to`.
pub(crate) fn is_case_only_rename(from: &Path, to: &Path) -> bool {
    let Some(from_name) = from.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    let Some(to_name) = to.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    from_name != to_name && from_name.to_lowercase() == to_name.to_lowercase()
}

/// Returns `true` when `from` exists and `to` is either absent or a case-only rename target.
pub(crate) fn can_rename_target(from: &Path, to: &Path) -> bool {
    from.exists() && (!to.exists() || is_case_only_rename(from, to))
}

/// Renames `from` to `to` with sharing-violation retry, using a two-step temp hop for case-only
/// renames so case-insensitive filesystems (NTFS, APFS, Android FAT/FUSE) update casing reliably.
pub(crate) fn rename_path_with_retry(
    fs_ops: &dyn FsOps,
    from: &Path,
    to: &Path,
    is_dir: bool,
) -> (io::Result<()>, usize) {
    if from == to {
        return (Ok(()), 0);
    }

    let do_rename = |src: &Path, dst: &Path| {
        if is_dir {
            fs_ops.rename_dir(src, dst)
        } else {
            fs_ops.rename_file(src, dst)
        }
    };

    if is_case_only_rename(from, to) {
        let hop = from.with_file_name(format!(".lomus-rename-{}.tmp", Uuid::new_v4()));
        let (res1, a1) = retry_on_sharing_violation(fs_ops, || do_rename(from, &hop));
        if let Err(err) = res1 {
            return (Err(err), a1);
        }
        let (res2, a2) = retry_on_sharing_violation(fs_ops, || do_rename(&hop, to));
        if let Err(err) = res2 {
            let _ = do_rename(&hop, from);
            return (Err(err), a1 + a2);
        }
        return (Ok(()), a1 + a2);
    }

    retry_on_sharing_violation(fs_ops, || do_rename(from, to))
}

pub(crate) fn read_file_stat(path: &Path) -> io::Result<(i64, i64)> {
    let meta = fs::metadata(path)?;
    let file_size = meta.len() as i64;
    let mtime_ns = meta
        .modified()?
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0);
    Ok((file_size, mtime_ns))
}
