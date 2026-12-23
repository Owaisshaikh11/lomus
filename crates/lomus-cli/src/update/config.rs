//! Minimal read-only `[updates].check` reader and background-check opt-out helpers.
//!
//! This helper is intentionally scoped to the `[updates].check` key only and will be
//! replaced by the shared `config` loader once #126's full `config.toml` implementation lands.

use std::fs;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};

/// Environment variable that disables or re-enables update checks (beats `config.toml`).
pub const ENV_NO_UPDATE_CHECK: &str = "LOMUS_NO_UPDATE_CHECK";

/// Strict boolean parser matching #126's env var contract.
pub fn parse_env_bool(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

/// Resolves the #126-compatible `config.toml` path without creating any directories or files.
///
/// Precedence:
/// 1. `LOMUS_CONFIG` (if set and non-empty)
/// 2. `<data-dir>/config.toml` (when `--data-dir` / `LOMUS_DATA_DIR` was explicitly provided)
/// 3. `$XDG_CONFIG_HOME/lomus/config.toml` (fallback `$HOME/.config/lomus/config.toml`) on Unix,
///    or `%APPDATA%\lomus\config.toml` on Windows.
pub fn resolve_config_path(explicit_data_dir: Option<&Path>) -> Option<PathBuf> {
    if let Ok(path) = std::env::var("LOMUS_CONFIG")
        && !path.trim().is_empty()
    {
        return Some(PathBuf::from(path));
    }
    if let Some(dir) = explicit_data_dir {
        return Some(dir.join("config.toml"));
    }
    #[cfg(unix)]
    {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
            && !xdg.trim().is_empty()
        {
            return Some(PathBuf::from(xdg).join("lomus").join("config.toml"));
        }
        if let Ok(home) = std::env::var("HOME")
            && !home.trim().is_empty()
        {
            return Some(
                PathBuf::from(home)
                    .join(".config")
                    .join("lomus")
                    .join("config.toml"),
            );
        }
        None
    }
    #[cfg(windows)]
    {
        if let Ok(appdata) = std::env::var("APPDATA")
            && !appdata.trim().is_empty()
        {
            return Some(PathBuf::from(appdata).join("lomus").join("config.toml"));
        }
        None
    }
    #[cfg(not(any(unix, windows)))]
    {
        None
    }
}

/// Returns `true` when update checks are disabled via `LOMUS_NO_UPDATE_CHECK` or
/// `[updates] check = false` in `config.toml`.
///
/// Precedence: `LOMUS_NO_UPDATE_CHECK` beats `config.toml` `[updates].check` beats default `true`.
pub fn is_update_check_disabled(explicit_data_dir: Option<&Path>) -> bool {
    let env_val = std::env::var(ENV_NO_UPDATE_CHECK).ok();
    let config_path = resolve_config_path(explicit_data_dir);
    is_update_check_disabled_from(env_val.as_deref(), config_path.as_deref())
}

/// Pure helper evaluating opt-out precedence from an optional env value and config path.
pub fn is_update_check_disabled_from(
    env_no_update_check: Option<&str>,
    config_path: Option<&Path>,
) -> bool {
    if let Some(raw) = env_no_update_check
        && let Some(disabled) = parse_env_bool(raw)
    {
        return disabled;
    }
    if let Some(path) = config_path
        && let Ok(content) = fs::read_to_string(path)
        && let Some(check_enabled) = parse_updates_check_toml(&content)
    {
        return !check_enabled;
    }
    false
}

/// Extracts `[updates].check` (bool) from TOML text, ignoring unknown tables, keys, and comments.
pub fn parse_updates_check_toml(content: &str) -> Option<bool> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Section {
        Root,
        Updates,
        Other,
    }

    let mut section = Section::Root;
    let mut result = None;

    for raw_line in content.lines() {
        let line = strip_toml_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix('[')
            && let Some(header) = rest.strip_suffix(']')
        {
            let name = header.trim();
            // Reject array-of-tables (`[[...]]`) and match exact `[updates]`.
            section = if !name.starts_with('[') && name == "updates" {
                Section::Updates
            } else {
                Section::Other
            };
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();

        match (section, key) {
            (Section::Updates, "check") | (Section::Root, "updates.check") => {
                if let Some(parsed) = parse_toml_bool(value) {
                    result = Some(parsed);
                }
            }
            (Section::Root, "updates") => {
                if let Some(inner) = value.strip_prefix('{').and_then(|v| v.strip_suffix('}')) {
                    for entry in inner.split(',') {
                        let Some((ik, iv)) = entry.split_once('=') else {
                            continue;
                        };
                        if ik.trim() == "check"
                            && let Some(parsed) = parse_toml_bool(iv.trim())
                        {
                            result = Some(parsed);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    result
}

fn parse_toml_bool(value: &str) -> Option<bool> {
    match value {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if in_double && ch == '\\' {
            escaped = true;
            continue;
        }
        match ch {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '#' if !in_single && !in_double => return &line[..idx],
            _ => {}
        }
    }
    line
}

/// Returns `true` when automatic background update checks must be skipped
/// (under CI, non-interactive stdout/stderr, or unit tests).
pub fn should_skip_background_check() -> bool {
    let ci_env = std::env::var("CI").ok();
    let stdout_tty = std::io::stdout().is_terminal();
    let stderr_tty = std::io::stderr().is_terminal();
    should_skip_background_check_with(ci_env.as_deref(), stdout_tty, stderr_tty, cfg!(test))
}

/// Pure helper evaluating background-check auto-skip conditions.
pub fn should_skip_background_check_with(
    ci_env: Option<&str>,
    stdout_tty: bool,
    stderr_tty: bool,
    is_test: bool,
) -> bool {
    if is_test || !stdout_tty || !stderr_tty {
        return true;
    }
    if let Some(val) = ci_env {
        let trimmed = val.trim();
        if !trimmed.is_empty() && !matches!(parse_env_bool(trimmed), Some(false)) {
            return true;
        }
    }
    false
}
