use lomus_core::{LibrarySnapshot, LocalStore, MAX_COVER_ART_BYTES, parse_image_dimensions};
use std::collections::HashMap;
use std::future::Future;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::{Command as StdCommand, Stdio};

/// Async image file picker port (`rfd` `xdg-portal` in production, deterministic mock in tests).
pub trait ImageFilePicker: Send + Sync {
    fn pick_image(
        &self,
        initial: Option<PathBuf>,
    ) -> Pin<Box<dyn Future<Output = Result<Option<PathBuf>, String>> + Send>>;
}

/// Production Cover Art file picker backed by `rfd::AsyncFileDialog`.
pub struct RfdImageFilePicker;

impl ImageFilePicker for RfdImageFilePicker {
    fn pick_image(
        &self,
        initial: Option<PathBuf>,
    ) -> Pin<Box<dyn Future<Output = Result<Option<PathBuf>, String>> + Send>> {
        Box::pin(async move {
            let mut dialog = rfd::AsyncFileDialog::new()
                .set_title("Select Cover Art Image")
                .add_filter("Images", &["png", "jpg", "jpeg", "webp", "gif"]);
            if let Some(dir) = initial.filter(|p| p.is_dir()) {
                dialog = dialog.set_directory(dir);
            }
            Ok(dialog
                .pick_file()
                .await
                .map(|handle| handle.path().to_path_buf()))
        })
    }
}

/// External OS handoff port (Audacious / OS player & file manager in production, spy in tests).
pub trait ExternalLauncher: Send + Sync {
    /// Launches an audio file in Audacious or the OS default player. Returns the launcher label.
    fn open_in_player(&self, path: &Path) -> Result<String, String>;

    /// Reveals a file (or opens its containing folder) in the OS file manager.
    fn show_in_folder(&self, path: &Path) -> Result<String, String>;
}

/// Cross-platform OS launcher preferring Audacious for audio playback and falling back to OS defaults.
pub struct SystemExternalLauncher;

impl ExternalLauncher for SystemExternalLauncher {
    fn open_in_player(&self, path: &Path) -> Result<String, String> {
        if !path.is_file() {
            return Err(format!("Local audio file not found: {}", path.display()));
        }

        if cfg!(target_os = "windows") {
            if spawn_detached("audacious", &[path.as_os_str()]) {
                return Ok("Audacious".to_string());
            }
            if spawn_detached(
                "cmd",
                &[
                    std::ffi::OsStr::new("/C"),
                    std::ffi::OsStr::new("start"),
                    std::ffi::OsStr::new(""),
                    path.as_os_str(),
                ],
            ) {
                return Ok("OS default player".to_string());
            }
        } else if cfg!(target_os = "macos") {
            if spawn_detached(
                "open",
                &[
                    std::ffi::OsStr::new("-a"),
                    std::ffi::OsStr::new("Audacious"),
                    path.as_os_str(),
                ],
            ) {
                return Ok("Audacious".to_string());
            }
            if spawn_detached("open", &[path.as_os_str()]) {
                return Ok("OS default player".to_string());
            }
        } else {
            if spawn_detached("audacious", &[path.as_os_str()]) {
                return Ok("Audacious".to_string());
            }
            if spawn_detached("xdg-open", &[path.as_os_str()]) {
                return Ok("OS default player".to_string());
            }
        }

        Err("No external player launcher available (tried Audacious and OS default)".to_string())
    }

    fn show_in_folder(&self, path: &Path) -> Result<String, String> {
        let target_dir = if path.is_dir() {
            path
        } else {
            path.parent()
                .ok_or_else(|| "Track has no parent folder".to_string())?
        };
        if !target_dir.exists() {
            return Err(format!("Folder not found: {}", target_dir.display()));
        }

        if cfg!(target_os = "windows") {
            let mut select_arg = std::ffi::OsString::from("/select,");
            select_arg.push(path.as_os_str());
            if spawn_detached("explorer", &[select_arg.as_os_str()]) {
                return Ok("Opened in Explorer".to_string());
            }
        } else if cfg!(target_os = "macos") {
            let arg = if path.is_file() {
                vec![std::ffi::OsStr::new("-R"), path.as_os_str()]
            } else {
                vec![target_dir.as_os_str()]
            };
            if spawn_detached("open", &arg) {
                return Ok("Revealed in Finder".to_string());
            }
        } else if spawn_detached("xdg-open", &[target_dir.as_os_str()]) {
            return Ok("Opened containing folder".to_string());
        }

        Err("No OS file manager launcher available".to_string())
    }
}

fn spawn_detached(program: &str, args: &[&std::ffi::OsStr]) -> bool {
    StdCommand::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
}

/// Resolves the first existing local audio file path for a Track relative to `library_root`.
pub fn resolve_track_local_path(
    library_root: Option<&Path>,
    local_paths: &[String],
) -> Option<PathBuf> {
    let root = library_root?;
    local_paths
        .iter()
        .map(|rel| root.join(rel))
        .find(|p| p.is_file())
        .or_else(|| local_paths.first().map(|rel| root.join(rel)))
}

/// Reads Cover Art image dimensions from local cached blobs, starting with a 64 KiB header read
/// and falling back up to [`MAX_COVER_ART_BYTES`] when metadata blocks precede JPEG SOF markers.
pub fn collect_cover_art_dimensions(
    store: &LocalStore,
    library_root: Option<&Path>,
    snapshot: &LibrarySnapshot,
) -> HashMap<String, (u32, u32)> {
    let mut dims = HashMap::new();
    let Some(root) = library_root else {
        return dims;
    };
    const FAST_HEADER_BYTES: u64 = 64 * 1024;
    for blob in &snapshot.cover_art_blobs {
        let Ok(Some((path, _))) = store.resolve_local_cover_art_path(root, &blob.art_hash) else {
            continue;
        };
        if let Some(d) = read_cover_art_dimensions(&path, FAST_HEADER_BYTES) {
            dims.insert(blob.art_hash.clone(), (d.width, d.height));
        }
    }
    dims
}

fn read_cover_art_dimensions(path: &Path, fast_limit: u64) -> Option<lomus_core::ImageDimensions> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    file.by_ref().take(fast_limit).read_to_end(&mut buf).ok()?;
    if let Some(d) = parse_image_dimensions(&buf) {
        return Some(d);
    }
    let remaining = (MAX_COVER_ART_BYTES as u64).saturating_sub(buf.len() as u64);
    if remaining == 0 || (buf.len() as u64) < fast_limit {
        return None;
    }
    file.take(remaining).read_to_end(&mut buf).ok()?;
    parse_image_dimensions(&buf)
}
