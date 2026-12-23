//! 4-tier package-manager and read-only install guards.
//!
//! Detection order:
//! 1. `.disable-self-update` marker file in the executable directory.
//! 2. Compile-time `no-self-update` Cargo feature.
//! 3. Canonical (and raw) path checks for Homebrew, Nix, Scoop, and WinGet.
//! 4. Non-writable parent directory probe (never leaves stray files).

use std::fs;
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

/// Marker filename placed beside `lomus` to opt an installation out of self-update.
pub const DISABLE_MARKER_FILE: &str = ".disable-self-update";

/// Reason an installation must not be replaced by `lomus update`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManagedInstall {
    /// Disabled via `.disable-self-update` marker file (optional trimmed message).
    Disabled { message: Option<String> },
    /// Disabled at compile time via `--features no-self-update`.
    BuildDisabled,
    /// Installed via Homebrew (`/Cellar/`).
    Homebrew,
    /// Installed via Nix (`/nix/store/`).
    Nix,
    /// Installed via Scoop (`\scoop\apps\`).
    Scoop,
    /// Installed via WinGet (`\Microsoft\WinGet\Packages\` or `\Links\`).
    WinGet,
    /// Parent directory is not writable by the current user.
    ReadOnlyDir { dir: PathBuf },
}

impl ManagedInstall {
    /// Stable identifier emitted in `lomus update --check --json` (`managed_by`).
    pub fn kind_id(&self) -> &'static str {
        match self {
            Self::Disabled { .. } => "disabled",
            Self::BuildDisabled => "no-self-update",
            Self::Homebrew => "homebrew",
            Self::Nix => "nix",
            Self::Scoop => "scoop",
            Self::WinGet => "winget",
            Self::ReadOnlyDir { .. } => "read-only",
        }
    }

    /// Short human-readable label for CLI and TUI display.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Disabled { .. } => "disabled",
            Self::BuildDisabled => "package build",
            Self::Homebrew => "Homebrew",
            Self::Nix => "Nix",
            Self::Scoop => "Scoop",
            Self::WinGet => "WinGet",
            Self::ReadOnlyDir { .. } => "read-only directory",
        }
    }

    /// Recommended external upgrade command, if a canonical one exists.
    pub fn upgrade_command(&self) -> Option<&'static str> {
        match self {
            Self::Homebrew => Some("brew upgrade lomus"),
            Self::Scoop => Some("scoop update lomus"),
            Self::WinGet => Some("winget upgrade Owaisshaikh11.Lomus"),
            Self::Nix | Self::Disabled { .. } | Self::BuildDisabled | Self::ReadOnlyDir { .. } => {
                None
            }
        }
    }

    /// Actionable message telling the user how to upgrade without clobbering the install.
    pub fn upgrade_message(&self) -> String {
        match self {
            Self::Disabled { message: Some(msg) } => msg.clone(),
            Self::Disabled { message: None } => {
                "Self-update is disabled by a .disable-self-update marker in the install directory."
                    .to_string()
            }
            Self::BuildDisabled => {
                "This binary was built with self-update disabled; upgrade it via your package manager."
                    .to_string()
            }
            Self::Homebrew => "Managed by Homebrew — run: brew upgrade lomus".to_string(),
            Self::Nix => {
                "Managed by Nix — upgrade via your Nix profile, flake, or system configuration."
                    .to_string()
            }
            Self::Scoop => "Managed by Scoop — run: scoop update lomus".to_string(),
            Self::WinGet => {
                "Managed by WinGet — run: winget upgrade Owaisshaikh11.Lomus".to_string()
            }
            Self::ReadOnlyDir { dir } => format!(
                "Install directory {} is not writable; upgrade through the package manager or owner that installed lomus.",
                dir.display()
            ),
        }
    }
}

/// Checks whether the given executable path is externally managed or non-writable.
pub fn detect_managed_install(exe_path: &Path) -> Option<ManagedInstall> {
    let canonical = fs::canonicalize(exe_path).ok();
    detect_managed_install_with(
        exe_path,
        canonical.as_deref(),
        cfg!(feature = "no-self-update"),
    )
}

/// Testable 4-tier guard evaluation using explicit raw/canonical paths and feature flag.
pub fn detect_managed_install_with(
    exe_path: &Path,
    canonical_path: Option<&Path>,
    feature_disabled: bool,
) -> Option<ManagedInstall> {
    // Tier 1: .disable-self-update marker beside raw or canonical binary.
    if let Some(marker) = find_disable_marker(exe_path, canonical_path) {
        return Some(marker);
    }

    // Tier 2: compile-time no-self-update feature.
    if feature_disabled {
        return Some(ManagedInstall::BuildDisabled);
    }

    // Tier 3: package-manager path heuristics (check both canonical and raw paths).
    if let Some(canonical) = canonical_path
        && let Some(mgr) = match_package_manager_path(canonical)
    {
        return Some(mgr);
    }
    if let Some(mgr) = match_package_manager_path(exe_path) {
        return Some(mgr);
    }

    // Tier 4: probe parent directory writability without leaving stray files.
    let target_dir = canonical_path
        .and_then(Path::parent)
        .or_else(|| exe_path.parent())
        .filter(|dir| !dir.as_os_str().is_empty());
    if let Some(dir) = target_dir
        && !is_dir_writable(dir)
    {
        return Some(ManagedInstall::ReadOnlyDir {
            dir: dir.to_path_buf(),
        });
    }

    None
}

fn find_disable_marker(exe_path: &Path, canonical_path: Option<&Path>) -> Option<ManagedInstall> {
    let dirs = [exe_path.parent(), canonical_path.and_then(Path::parent)];
    for dir in dirs.into_iter().flatten() {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let marker = dir.join(DISABLE_MARKER_FILE);
        if marker.is_file() {
            let message = fs::read_to_string(&marker)
                .ok()
                .map(|raw| raw.trim().to_string())
                .filter(|s| !s.is_empty());
            return Some(ManagedInstall::Disabled { message });
        }
    }
    None
}

fn match_package_manager_path(path: &Path) -> Option<ManagedInstall> {
    // Normalize separators to `/` and lowercase for cross-platform matching.
    let normalized = path
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();
    if normalized.contains("/cellar/") {
        return Some(ManagedInstall::Homebrew);
    }
    if normalized.contains("/nix/store/") {
        return Some(ManagedInstall::Nix);
    }
    if normalized.contains("/scoop/apps/") {
        return Some(ManagedInstall::Scoop);
    }
    if normalized.contains("/microsoft/winget/packages/")
        || normalized.contains("/microsoft/winget/links/")
    {
        return Some(ManagedInstall::WinGet);
    }
    None
}

fn is_dir_writable(dir: &Path) -> bool {
    NamedTempFile::new_in(dir).is_ok()
}
