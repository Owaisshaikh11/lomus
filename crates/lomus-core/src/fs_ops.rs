use std::fs;
use std::io;
use std::path::Path;
use std::thread;
use std::time::Duration;

/// OS-edge adapter for filesystem mutations and sharing-violation detection/retry policy.
pub trait FsOps: Send + Sync {
    fn rename_file(&self, from: &Path, to: &Path) -> io::Result<()>;
    fn rename_dir(&self, from: &Path, to: &Path) -> io::Result<()>;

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
