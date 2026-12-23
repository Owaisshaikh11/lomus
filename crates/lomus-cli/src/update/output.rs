//! Terminal scrollback formatting mirroring `scripts/install.sh` (Braun Nocturne palette).

use super::UpdateCheckReport;
use super::guard::ManagedInstall;
use std::io::{self, IsTerminal, Write};
use std::path::Path;
use std::time::{Duration, Instant};

const RESET: &str = "\x1b[0m";

/// Status line severity matching `scripts/install.sh` (`▸`, `●`, `▲`, `✗`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusKind {
    Step,
    Ok,
    Warn,
    Error,
}

#[derive(Debug, Clone, Copy)]
struct Palette {
    accent: &'static str,
    ok: &'static str,
    warn: &'static str,
    err: &'static str,
    dim: &'static str,
    reset: &'static str,
}

impl Palette {
    fn plain() -> Self {
        Self {
            accent: "",
            ok: "",
            warn: "",
            err: "",
            dim: "",
            reset: "",
        }
    }

    fn truecolor() -> Self {
        Self {
            accent: "\x1b[38;2;94;168;255m", // #5ea8ff
            ok: "\x1b[38;2;78;154;101m",     // #4e9a65
            warn: "\x1b[38;2;224;165;38m",   // #e0a526
            err: "\x1b[38;2;217;83;79m",     // #d9534f
            dim: "\x1b[38;2;110;119;135m",   // #6e7787
            reset: RESET,
        }
    }

    fn ansi16() -> Self {
        Self {
            accent: "\x1b[94m",
            ok: "\x1b[32m",
            warn: "\x1b[33m",
            err: "\x1b[31m",
            dim: "\x1b[2m",
            reset: RESET,
        }
    }

    fn detect(is_tty: bool) -> Self {
        if !is_tty || crate::tui::theme::is_no_color() {
            return Self::plain();
        }
        if matches!(std::env::var("TERM").ok().as_deref(), Some("dumb")) {
            return Self::plain();
        }
        match std::env::var("COLORTERM")
            .ok()
            .as_deref()
            .map(|s| s.to_ascii_lowercase())
            .as_deref()
        {
            Some("truecolor") | Some("24bit") => Self::truecolor(),
            _ => Self::ansi16(),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Glyphs {
    step: &'static str,
    ok: &'static str,
    warn: &'static str,
    err: &'static str,
    up: &'static str,
    arrow: &'static str,
}

impl Glyphs {
    fn utf8() -> Self {
        Self {
            step: "▸",
            ok: "●",
            warn: "▲",
            err: "✗",
            up: "↑",
            arrow: "→",
        }
    }

    fn ascii() -> Self {
        Self {
            step: "[>]",
            ok: "[+]",
            warn: "[!]",
            err: "[x]",
            up: "^",
            arrow: "->",
        }
    }

    fn detect() -> Self {
        if is_utf8_output() {
            Self::utf8()
        } else {
            Self::ascii()
        }
    }
}

fn is_utf8_output() -> bool {
    #[cfg(windows)]
    {
        std::env::var("WT_SESSION").is_ok()
            || std::env::var("ConEmuANSI").is_ok()
            || std::env::var("TERM_PROGRAM").is_ok()
    }
    #[cfg(not(windows))]
    {
        let locale = std::env::var("LC_ALL")
            .or_else(|_| std::env::var("LC_CTYPE"))
            .or_else(|_| std::env::var("LANG"))
            .unwrap_or_default()
            .to_ascii_lowercase();
        locale.is_empty() || locale.contains("utf-8") || locale.contains("utf8")
    }
}

/// Formatter for `lomus update` scrollback output.
#[derive(Debug, Clone, Copy)]
pub struct UpdatePrinter {
    palette: Palette,
    glyphs: Glyphs,
    is_tty: bool,
}

impl UpdatePrinter {
    /// Builds a printer honoring TTY detection, `NO_COLOR`, `TERM=dumb`, `COLORTERM`, and locale.
    pub fn detect() -> Self {
        let is_tty = io::stdout().is_terminal();
        Self {
            palette: Palette::detect(is_tty),
            glyphs: Glyphs::detect(),
            is_tty,
        }
    }

    /// Plain ASCII printer with no ANSI escapes (used in tests and non-TTY output).
    pub fn plain() -> Self {
        Self {
            palette: Palette::plain(),
            glyphs: Glyphs::utf8(),
            is_tty: false,
        }
    }

    /// Returns `true` when this printer targets an interactive TTY.
    pub fn is_tty(&self) -> bool {
        self.is_tty
    }

    /// Formats a single status line matching `scripts/install.sh`'s 10-char label layout.
    pub fn status_line(&self, kind: StatusKind, label: &str, detail: &str) -> String {
        let (glyph, color) = match kind {
            StatusKind::Step => (self.glyphs.step, self.palette.accent),
            StatusKind::Ok => (self.glyphs.ok, self.palette.ok),
            StatusKind::Warn => (self.glyphs.warn, self.palette.warn),
            StatusKind::Error => (self.glyphs.err, self.palette.err),
        };
        format!("{color}{glyph}{} {label:<10} {detail}", self.palette.reset)
    }

    /// Formats a dim secondary detail line (such as release notes URL).
    pub fn note_line(&self, label: &str, value: &str) -> String {
        format!(
            "{}  {label}: {value}{}",
            self.palette.dim, self.palette.reset
        )
    }

    /// Formats the human-readable output of `lomus update --check`.
    pub fn format_check_report(&self, report: &UpdateCheckReport, opt_out: bool) -> String {
        if opt_out {
            return self.status_line(
                StatusKind::Ok,
                "Skipped",
                &format!("v{} (update checks disabled)", report.current),
            );
        }
        if report.update_available
            && let Some(latest) = &report.latest
        {
            let mut lines = vec![format!(
                "{}{}{} {:<10} v{} {} v{}",
                self.palette.accent,
                self.glyphs.up,
                self.palette.reset,
                "Available",
                report.current,
                self.glyphs.arrow,
                latest
            )];
            if let Some(manager) = &report.managed_by {
                lines.push(self.status_line(
                    StatusKind::Warn,
                    "Managed",
                    &format!("managed by {manager}; run `lomus update` for instructions"),
                ));
            }
            if let Some(notes) = &report.notes_url {
                lines.push(self.note_line("Notes", notes));
            }
            return lines.join("\n");
        }
        self.status_line(
            StatusKind::Ok,
            "Up to date",
            &format!("v{} is the latest release", report.current),
        )
    }

    /// Formats the managed-install warning without mutating anything.
    pub fn format_managed_install(&self, install: &ManagedInstall) -> String {
        self.status_line(StatusKind::Warn, "Managed", &install.upgrade_message())
    }

    /// Formats the final success line after replacing the binary.
    pub fn format_updated(&self, from: &str, to: &str, exe_path: &Path, notes_url: &str) -> String {
        let mut lines = vec![self.status_line(
            StatusKind::Ok,
            "Updated",
            &format!(
                "v{from} {} v{to} ({})",
                self.glyphs.arrow,
                exe_path.display()
            ),
        )];
        if !notes_url.is_empty() {
            lines.push(self.note_line("Notes", notes_url));
        }
        lines.join("\n")
    }

    /// Creates a rate-limited single-line TTY download progress reporter.
    pub fn progress_reporter(&self, filename: String) -> DownloadProgress {
        DownloadProgress {
            printer: *self,
            filename,
            last_draw: None,
            active: self.is_tty,
        }
    }
}

/// Formats byte sizes as human-readable MiB / KiB strings.
pub fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    if bytes as f64 >= MIB {
        format!("{:.1} MiB", bytes as f64 / MIB)
    } else if bytes as f64 >= KIB {
        format!("{:.1} KiB", bytes as f64 / KIB)
    } else {
        format!("{bytes} B")
    }
}

/// Live single-line download progress bar for interactive TTYs (no-op on piped stdout).
pub struct DownloadProgress {
    printer: UpdatePrinter,
    filename: String,
    last_draw: Option<Instant>,
    active: bool,
}

impl DownloadProgress {
    /// Emits a throttled `\r` progress line on TTY stdout.
    pub fn update(&mut self, downloaded: u64, total: Option<u64>) {
        if !self.active {
            return;
        }
        let now = Instant::now();
        let finished = total.is_some_and(|t| downloaded >= t);
        if !finished
            && let Some(prev) = self.last_draw
            && now.duration_since(prev) < Duration::from_millis(80)
        {
            return;
        }
        self.last_draw = Some(now);

        let detail = match total {
            Some(t) if t > 0 => {
                let pct = ((downloaded as f64 / t as f64) * 100.0).min(100.0);
                format!(
                    "{}  {} / {} ({pct:.0}%)",
                    self.filename,
                    format_bytes(downloaded),
                    format_bytes(t)
                )
            }
            _ => format!("{}  {}", self.filename, format_bytes(downloaded)),
        };
        let line = self
            .printer
            .status_line(StatusKind::Step, "Download", &detail);
        let mut stdout = io::stdout().lock();
        let _ = write!(stdout, "\r\x1b[2K{line}");
        let _ = stdout.flush();
    }

    /// Clears the live progress line and prints the final static download line.
    pub fn finish(&mut self, total_bytes: u64) -> String {
        let final_line = self.printer.status_line(
            StatusKind::Step,
            "Download",
            &format!("{} ({})", self.filename, format_bytes(total_bytes)),
        );
        if self.active {
            let mut stdout = io::stdout().lock();
            let _ = writeln!(stdout, "\r\x1b[2K{final_line}");
            let _ = stdout.flush();
        }
        final_line
    }

    /// Clears the live progress line on error so the error line starts cleanly.
    pub fn clear(&mut self) {
        if self.active {
            let mut stdout = io::stdout().lock();
            let _ = write!(stdout, "\r\x1b[2K");
            let _ = stdout.flush();
        }
    }
}
