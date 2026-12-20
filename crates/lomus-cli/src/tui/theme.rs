use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::BorderType;
use std::ffi::OsStr;
use std::sync::OnceLock;

/// Monochrome-safe symbolic glyphs shared across every view (`DESIGN.md` Visual Language).
pub mod glyphs {
    pub const FOCUS: &str = "▸";
    pub const CHECK_ON: &str = "[✓]";
    pub const CHECK_OFF: &str = "[ ]";
    pub const CHECK_MIXED: &str = "[~]";
    pub const SYNCED: &str = "●";
    pub const SYNCING: &str = "◐";
    pub const WARN: &str = "▲";
    pub const ERR: &str = "✗";
    pub const LOCAL_ONLY: &str = "○";
    pub const ALL_TRACKS: &str = "◆";
}

/// Evaluates `NO_COLOR` presence per `https://no-color.org/` (non-empty disables ANSI color).
pub fn is_no_color() -> bool {
    is_no_color_value(std::env::var_os("NO_COLOR").as_deref())
}

/// Pure helper evaluating an optional `NO_COLOR` environment value.
pub fn is_no_color_value(val: Option<&OsStr>) -> bool {
    val.is_some_and(|v| !v.is_empty())
}

/// Evaluates `LOMUS_NERD_FONTS` opt-in for Nerd Font OS/distro glyphs.
///
/// Defaults to `false` so SSH, Windows Terminal, and plain monospace fonts never render tofu
/// boxes (`DESIGN.md`: never require Nerd Fonts).
pub fn is_nerd_fonts() -> bool {
    is_nerd_fonts_value(std::env::var_os("LOMUS_NERD_FONTS").as_deref())
}

/// Pure helper evaluating an optional `LOMUS_NERD_FONTS` environment value.
pub fn is_nerd_fonts_value(val: Option<&OsStr>) -> bool {
    let Some(s) = val.and_then(OsStr::to_str) else {
        return false;
    };
    matches!(
        s.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

/// Parsed `ID` / `ID_LIKE` identifiers from `/etc/os-release`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OsReleaseIds {
    pub id: Option<String>,
    pub id_like: Vec<String>,
}

/// Parses `ID=` and `ID_LIKE=` entries from an `/etc/os-release` payload.
pub fn parse_os_release(content: &str) -> OsReleaseIds {
    let mut parsed = OsReleaseIds::default();
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((key, raw_val)) = trimmed.split_once('=') else {
            continue;
        };
        let val = raw_val
            .trim()
            .trim_matches('"')
            .trim_matches('\'')
            .trim()
            .to_ascii_lowercase();
        if val.is_empty() {
            continue;
        }
        match key.trim() {
            "ID" => parsed.id = Some(val),
            "ID_LIKE" => {
                parsed.id_like = val
                    .split_whitespace()
                    .map(|t| t.trim_matches('"').trim_matches('\'').to_string())
                    .filter(|t| !t.is_empty())
                    .collect();
            }
            _ => {}
        }
    }
    parsed
}

fn local_os_release() -> Option<&'static OsReleaseIds> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    static CACHE: OnceLock<Option<OsReleaseIds>> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            let content = std::fs::read_to_string("/etc/os-release").ok()?;
            Some(parse_os_release(&content))
        })
        .as_ref()
}

/// Canonical OS / Linux distribution icon family for Device rows and modals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DevicePlatform {
    Omarchy,
    Arch,
    NixOs,
    Debian,
    Ubuntu,
    Fedora,
    LinuxMint,
    OpenSuse,
    Manjaro,
    Gentoo,
    Alpine,
    PopOs,
    EndeavourOs,
    Linux,
    Windows,
    Android,
    MacOs,
    Unknown,
}

impl DevicePlatform {
    /// Resolves a device platform icon family from a stored `platform` string.
    ///
    /// When `is_current_device` is `true` and the server only stores generic `"linux"`,
    /// refines the icon using the cached `/etc/os-release` (`ID`, then `ID_LIKE`) read once
    /// per process.
    pub fn resolve(raw: &str, is_current_device: bool) -> Self {
        let matched = Self::from_platform_str(raw);
        if matched == Self::Linux
            && is_current_device
            && let Some(os) = local_os_release()
        {
            return Self::from_os_release(os);
        }
        matched
    }

    /// Resolves strictly from a parsed `/etc/os-release` (`ID` first, then `ID_LIKE`).
    pub fn from_os_release(os: &OsReleaseIds) -> Self {
        if let Some(id) = os.id.as_deref() {
            let found = Self::from_platform_str(id);
            if found != Self::Unknown && found != Self::Linux {
                return found;
            }
        }
        for like in &os.id_like {
            let found = Self::from_platform_str(like);
            if found != Self::Unknown && found != Self::Linux {
                return found;
            }
        }
        Self::Linux
    }

    /// Matches a free-form `platform` string (e.g. `"linux-arch"`, `"Ubuntu 24.04"`, `"windows"`).
    ///
    /// Checks specific distributions before generic OS tokens so `"linux-arch"` resolves to
    /// [`Self::Arch`], and matches whole tokens so `"architect"` never false-matches Arch.
    pub fn from_platform_str(raw: &str) -> Self {
        let lowered = raw.trim().to_ascii_lowercase().replace('!', "");
        if lowered.is_empty() {
            return Self::Unknown;
        }
        let compact = lowered.replace(['-', ' '], "_");
        if compact.contains("pop_os") || compact.contains("popos") {
            return Self::PopOs;
        }
        if compact.contains("linux_mint") || compact.contains("linuxmint") {
            return Self::LinuxMint;
        }

        let tokens: Vec<&str> = lowered
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|t| !t.is_empty())
            .collect();

        for &token in &tokens {
            if let Some(distro) = Self::distro_from_token(token) {
                return distro;
            }
        }
        for &token in &tokens {
            if let Some(os) = Self::os_from_token(token) {
                return os;
            }
        }
        Self::Unknown
    }

    fn distro_from_token(token: &str) -> Option<Self> {
        match token {
            "omarchy" => Some(Self::Omarchy),
            "arch" | "archlinux" => Some(Self::Arch),
            "nixos" | "nix" => Some(Self::NixOs),
            "debian" => Some(Self::Debian),
            "ubuntu" => Some(Self::Ubuntu),
            "fedora" => Some(Self::Fedora),
            "linuxmint" | "mint" => Some(Self::LinuxMint),
            "opensuse" | "suse" => Some(Self::OpenSuse),
            "manjaro" => Some(Self::Manjaro),
            "gentoo" => Some(Self::Gentoo),
            "alpine" => Some(Self::Alpine),
            "popos" => Some(Self::PopOs),
            "endeavouros" | "endeavour" => Some(Self::EndeavourOs),
            _ => None,
        }
    }

    fn os_from_token(token: &str) -> Option<Self> {
        match token {
            "windows" | "win32" | "win" => Some(Self::Windows),
            "android" => Some(Self::Android),
            "macos" | "darwin" | "mac" | "osx" => Some(Self::MacOs),
            "linux" => Some(Self::Linux),
            _ => None,
        }
    }

    /// Returns the Nerd Font v3 glyph (when `nerd_fonts` is `true`) or a fixed 5-cell plain
    /// text tag (default).
    ///
    /// For Omarchy, Nerd Font mode uses `nf-linux-archlinux` (`U+F303`) instead of
    /// `omarchy.ttf`'s `U+E900`, which collides with Nerd Fonts v3's `nf-dev-cobol` glyph in
    /// terminals.
    pub fn icon(self, nerd_fonts: bool) -> &'static str {
        if nerd_fonts {
            match self {
                Self::Omarchy | Self::Arch => "\u{f303}",
                Self::NixOs => "\u{f313}",
                Self::Debian => "\u{f306}",
                Self::Ubuntu => "\u{f31b}",
                Self::Fedora => "\u{f30a}",
                Self::LinuxMint => "\u{f30e}",
                Self::OpenSuse => "\u{f314}",
                Self::Manjaro => "\u{f312}",
                Self::Gentoo => "\u{f30d}",
                Self::Alpine => "\u{f300}",
                Self::PopOs => "\u{f32a}",
                Self::EndeavourOs => "\u{f322}",
                Self::Linux => "\u{f17c}",
                Self::Windows => "\u{f17a}",
                Self::Android => "\u{f17b}",
                Self::MacOs => "\u{f179}",
                Self::Unknown => "\u{f0322}",
            }
        } else {
            match self {
                Self::Omarchy => "[OMR]",
                Self::Arch => "[ARC]",
                Self::NixOs => "[NIX]",
                Self::Debian => "[DEB]",
                Self::Ubuntu => "[UBU]",
                Self::Fedora => "[FED]",
                Self::LinuxMint => "[MNT]",
                Self::OpenSuse => "[SUS]",
                Self::Manjaro => "[MNJ]",
                Self::Gentoo => "[GEN]",
                Self::Alpine => "[ALP]",
                Self::PopOs => "[POP]",
                Self::EndeavourOs => "[END]",
                Self::Linux => "[LNX]",
                Self::Windows => "[WIN]",
                Self::Android => "[AND]",
                Self::MacOs => "[MAC]",
                Self::Unknown => "[DEV]",
            }
        }
    }
}

/// Braun Nocturne style tokens with transparent canvas defaults and `NO_COLOR` parity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    pub no_color: bool,
    pub nerd_fonts: bool,
    pub ink_primary: Style,
    pub ink_secondary: Style,
    pub ink_muted: Style,
    pub border_quiet: Style,
    pub border_active: Style,
    pub accent: Style,
    pub accent_soft: Style,
    pub info: Style,
    pub status_synced: Style,
    pub status_warning: Style,
    pub status_error: Style,
    pub focused_row: Style,
    pub selected_row: Style,
    pub tab_active: Style,
    pub batch_badge: Style,
    pub keycap: Style,
}

impl Theme {
    /// Builds the **Braun Nocturne** theme from `NO_COLOR` and `LOMUS_NERD_FONTS`.
    ///
    /// Checks `NO_COLOR` before any terminal capability inspection.
    pub fn from_env() -> Self {
        Self::with_options(is_no_color(), is_nerd_fonts())
    }

    /// Semantic style for a `Monoton` wordmark animation lane, keeping raw colors inside `theme.rs`.
    pub fn wordmark_lane(self, lane: u8, has_tip: bool) -> Style {
        if self.no_color {
            return if has_tip || lane >= 3 {
                Style::default()
                    .fg(Color::Reset)
                    .bg(Color::Reset)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::Reset).bg(Color::Reset)
            };
        }
        if has_tip {
            return self.info;
        }
        match lane {
            0 => Style::default().fg(Color::Blue).bg(Color::Reset),
            1 => Style::default().fg(Color::LightBlue).bg(Color::Reset),
            2 => Style::default().fg(Color::Cyan).bg(Color::Reset),
            _ => self.ink_primary.add_modifier(Modifier::BOLD),
        }
    }

    /// Constructs the theme explicitly for `no_color = true|false` with plain-text device tags.
    pub fn new(no_color: bool) -> Self {
        Self::with_options(no_color, false)
    }

    /// Constructs the theme explicitly for `no_color` and `nerd_fonts`.
    pub fn with_options(no_color: bool, nerd_fonts: bool) -> Self {
        if no_color {
            Self {
                no_color: true,
                nerd_fonts,
                ink_primary: Style::default().fg(Color::Reset).bg(Color::Reset),
                ink_secondary: Style::default().fg(Color::Reset).bg(Color::Reset),
                ink_muted: Style::default()
                    .fg(Color::Reset)
                    .bg(Color::Reset)
                    .add_modifier(Modifier::DIM),
                border_quiet: Style::default()
                    .fg(Color::Reset)
                    .bg(Color::Reset)
                    .add_modifier(Modifier::DIM),
                border_active: Style::default()
                    .fg(Color::Reset)
                    .bg(Color::Reset)
                    .add_modifier(Modifier::BOLD),
                accent: Style::default()
                    .fg(Color::Reset)
                    .bg(Color::Reset)
                    .add_modifier(Modifier::BOLD),
                accent_soft: Style::default()
                    .fg(Color::Reset)
                    .bg(Color::Reset)
                    .add_modifier(Modifier::BOLD),
                info: Style::default()
                    .fg(Color::Reset)
                    .bg(Color::Reset)
                    .add_modifier(Modifier::BOLD),
                status_synced: Style::default().fg(Color::Reset).bg(Color::Reset),
                status_warning: Style::default()
                    .fg(Color::Reset)
                    .bg(Color::Reset)
                    .add_modifier(Modifier::BOLD),
                status_error: Style::default()
                    .fg(Color::Reset)
                    .bg(Color::Reset)
                    .add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
                focused_row: Style::default()
                    .fg(Color::Reset)
                    .bg(Color::Reset)
                    .add_modifier(Modifier::REVERSED | Modifier::BOLD),
                selected_row: Style::default()
                    .fg(Color::Reset)
                    .bg(Color::Reset)
                    .add_modifier(Modifier::BOLD),
                tab_active: Style::default()
                    .fg(Color::Reset)
                    .bg(Color::Reset)
                    .add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
                batch_badge: Style::default()
                    .fg(Color::Reset)
                    .bg(Color::Reset)
                    .add_modifier(Modifier::BOLD | Modifier::REVERSED),
                keycap: Style::default()
                    .fg(Color::Reset)
                    .bg(Color::Reset)
                    .add_modifier(Modifier::BOLD),
            }
        } else {
            Self {
                no_color: false,
                nerd_fonts,
                ink_primary: Style::default().fg(Color::Reset).bg(Color::Reset),
                ink_secondary: Style::default().fg(Color::Gray).bg(Color::Reset),
                ink_muted: Style::default()
                    .fg(Color::DarkGray)
                    .bg(Color::Reset)
                    .add_modifier(Modifier::DIM),
                border_quiet: Style::default().fg(Color::DarkGray).bg(Color::Reset),
                border_active: Style::default()
                    .fg(Color::Blue)
                    .bg(Color::Reset)
                    .add_modifier(Modifier::BOLD),
                accent: Style::default()
                    .fg(Color::Blue)
                    .bg(Color::Reset)
                    .add_modifier(Modifier::BOLD),
                accent_soft: Style::default()
                    .fg(Color::LightBlue)
                    .bg(Color::Reset)
                    .add_modifier(Modifier::BOLD),
                info: Style::default()
                    .fg(Color::Cyan)
                    .bg(Color::Reset)
                    .add_modifier(Modifier::BOLD),
                status_synced: Style::default().fg(Color::Green).bg(Color::Reset),
                status_warning: Style::default()
                    .fg(Color::Yellow)
                    .bg(Color::Reset)
                    .add_modifier(Modifier::BOLD),
                status_error: Style::default()
                    .fg(Color::Red)
                    .bg(Color::Reset)
                    .add_modifier(Modifier::BOLD),
                focused_row: Style::default()
                    .fg(Color::LightBlue)
                    .bg(Color::Reset)
                    .add_modifier(Modifier::REVERSED | Modifier::BOLD),
                selected_row: Style::default()
                    .fg(Color::Cyan)
                    .bg(Color::Reset)
                    .add_modifier(Modifier::BOLD),
                tab_active: Style::default()
                    .fg(Color::LightBlue)
                    .bg(Color::Reset)
                    .add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
                batch_badge: Style::default()
                    .fg(Color::Cyan)
                    .bg(Color::Reset)
                    .add_modifier(Modifier::BOLD),
                keycap: Style::default()
                    .fg(Color::Cyan)
                    .bg(Color::Reset)
                    .add_modifier(Modifier::BOLD),
            }
        }
    }

    /// Returns the border style and type enforcing the **One Heavy Border Rule**.
    pub fn pane_border(self, is_focused: bool) -> (BorderType, Style) {
        if is_focused {
            (BorderType::Thick, self.border_active)
        } else {
            (BorderType::Rounded, self.border_quiet)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_color_evaluation_respects_spec() {
        assert!(!is_no_color_value(None));
        assert!(!is_no_color_value(Some(OsStr::new(""))));
        assert!(is_no_color_value(Some(OsStr::new("1"))));
        assert!(is_no_color_value(Some(OsStr::new("true"))));
    }

    #[test]
    fn no_color_theme_uses_reset_colors_only_and_preserves_hierarchy() {
        let theme = Theme::new(true);
        let styles = [
            theme.ink_primary,
            theme.ink_secondary,
            theme.ink_muted,
            theme.border_quiet,
            theme.border_active,
            theme.accent,
            theme.accent_soft,
            theme.info,
            theme.status_synced,
            theme.status_warning,
            theme.status_error,
            theme.focused_row,
            theme.selected_row,
            theme.tab_active,
            theme.batch_badge,
            theme.keycap,
        ];
        for s in styles {
            assert_eq!(s.fg, Some(Color::Reset));
            assert_eq!(s.bg, Some(Color::Reset));
        }
        assert!(theme.border_active.add_modifier.contains(Modifier::BOLD));
        assert!(theme.focused_row.add_modifier.contains(Modifier::REVERSED));
        assert!(
            theme
                .status_error
                .add_modifier
                .contains(Modifier::UNDERLINED)
        );
    }

    #[test]
    fn color_theme_never_uses_opaque_black_or_white_fills() {
        let theme = Theme::new(false);
        let styles = [
            theme.ink_primary,
            theme.ink_secondary,
            theme.ink_muted,
            theme.border_quiet,
            theme.border_active,
            theme.accent,
            theme.accent_soft,
            theme.info,
            theme.status_synced,
            theme.status_warning,
            theme.status_error,
            theme.focused_row,
            theme.selected_row,
            theme.tab_active,
            theme.batch_badge,
            theme.keycap,
        ];
        for s in styles {
            assert_ne!(s.fg, Some(Color::Black));
            assert_ne!(s.fg, Some(Color::White));
            assert_eq!(s.bg, Some(Color::Reset));
        }
        let (focused_type, _) = theme.pane_border(true);
        let (quiet_type, _) = theme.pane_border(false);
        assert_eq!(focused_type, BorderType::Thick);
        assert_eq!(quiet_type, BorderType::Rounded);
    }

    #[test]
    fn nerd_fonts_env_opt_in_is_strict() {
        assert!(!is_nerd_fonts_value(None));
        assert!(!is_nerd_fonts_value(Some(OsStr::new(""))));
        assert!(!is_nerd_fonts_value(Some(OsStr::new("0"))));
        assert!(!is_nerd_fonts_value(Some(OsStr::new("false"))));
        assert!(is_nerd_fonts_value(Some(OsStr::new("1"))));
        assert!(is_nerd_fonts_value(Some(OsStr::new("true"))));
        assert!(is_nerd_fonts_value(Some(OsStr::new("YES"))));
        assert!(is_nerd_fonts_value(Some(OsStr::new("on"))));
    }

    #[test]
    fn parse_os_release_handles_quotes_comments_and_id_like() {
        let content = r#"
# comment
NAME="Omarchy"
ID="omarchy"
ID_LIKE=arch
"#;
        let parsed = parse_os_release(content);
        assert_eq!(parsed.id.as_deref(), Some("omarchy"));
        assert_eq!(parsed.id_like, vec!["arch"]);

        let multi = "ID='cachyos'\nID_LIKE=\"arch linux\"\n";
        let parsed = parse_os_release(multi);
        assert_eq!(
            DevicePlatform::from_os_release(&parsed),
            DevicePlatform::Arch
        );
    }

    #[test]
    fn device_platform_matching_prefers_distros_and_avoids_false_positives() {
        assert_eq!(
            DevicePlatform::from_platform_str("omarchy"),
            DevicePlatform::Omarchy
        );
        assert_eq!(
            DevicePlatform::from_platform_str("linux-arch"),
            DevicePlatform::Arch
        );
        assert_eq!(
            DevicePlatform::from_platform_str("Ubuntu 24.04"),
            DevicePlatform::Ubuntu
        );
        assert_eq!(
            DevicePlatform::from_platform_str("Pop!_OS"),
            DevicePlatform::PopOs
        );
        assert_eq!(
            DevicePlatform::from_platform_str("Linux Mint 22"),
            DevicePlatform::LinuxMint
        );
        assert_eq!(
            DevicePlatform::from_platform_str("nixos"),
            DevicePlatform::NixOs
        );
        assert_eq!(
            DevicePlatform::from_platform_str("debian"),
            DevicePlatform::Debian
        );
        assert_eq!(
            DevicePlatform::from_platform_str("fedora"),
            DevicePlatform::Fedora
        );
        assert_eq!(
            DevicePlatform::from_platform_str("opensuse-tumbleweed"),
            DevicePlatform::OpenSuse
        );
        assert_eq!(
            DevicePlatform::from_platform_str("manjaro"),
            DevicePlatform::Manjaro
        );
        assert_eq!(
            DevicePlatform::from_platform_str("gentoo"),
            DevicePlatform::Gentoo
        );
        assert_eq!(
            DevicePlatform::from_platform_str("alpine"),
            DevicePlatform::Alpine
        );
        assert_eq!(
            DevicePlatform::from_platform_str("endeavouros"),
            DevicePlatform::EndeavourOs
        );
        assert_eq!(
            DevicePlatform::from_platform_str("windows"),
            DevicePlatform::Windows
        );
        assert_eq!(
            DevicePlatform::from_platform_str("android"),
            DevicePlatform::Android
        );
        assert_eq!(
            DevicePlatform::from_platform_str("darwin"),
            DevicePlatform::MacOs
        );
        assert_eq!(
            DevicePlatform::from_platform_str("linux"),
            DevicePlatform::Linux
        );
        // Word-boundary safety: must not false-match "arch", "pop", or "nix".
        assert_eq!(
            DevicePlatform::from_platform_str("architect"),
            DevicePlatform::Unknown
        );
        assert_eq!(
            DevicePlatform::from_platform_str("popcorn"),
            DevicePlatform::Unknown
        );
        assert_eq!(
            DevicePlatform::from_platform_str("unix"),
            DevicePlatform::Unknown
        );
    }

    #[test]
    fn device_platform_icons_are_fixed_width_and_avoid_cobol_collision() {
        let all = [
            DevicePlatform::Omarchy,
            DevicePlatform::Arch,
            DevicePlatform::NixOs,
            DevicePlatform::Debian,
            DevicePlatform::Ubuntu,
            DevicePlatform::Fedora,
            DevicePlatform::LinuxMint,
            DevicePlatform::OpenSuse,
            DevicePlatform::Manjaro,
            DevicePlatform::Gentoo,
            DevicePlatform::Alpine,
            DevicePlatform::PopOs,
            DevicePlatform::EndeavourOs,
            DevicePlatform::Linux,
            DevicePlatform::Windows,
            DevicePlatform::Android,
            DevicePlatform::MacOs,
            DevicePlatform::Unknown,
        ];
        for p in all {
            let tag = p.icon(false);
            assert_eq!(tag.len(), 5, "fallback tag {tag} for {p:?} must be 5 cells");
            let nf = p.icon(true);
            assert_ne!(
                nf, "\u{e900}",
                "must never emit U+E900 (collides with nf-dev-cobol)"
            );
            assert_eq!(
                crate::tui::text::display_width(nf),
                1,
                "nerd/geometric icon for {p:?} must be single-cell width"
            );
        }
    }
}
