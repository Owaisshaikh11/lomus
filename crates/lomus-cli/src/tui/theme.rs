use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::BorderType;
use std::ffi::OsStr;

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

/// Braun Nocturne style tokens with transparent canvas defaults and `NO_COLOR` parity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    pub no_color: bool,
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
    /// Builds the **Braun Nocturne** theme from the `NO_COLOR` environment variable.
    ///
    /// Checks `NO_COLOR` before any terminal capability inspection.
    pub fn from_env() -> Self {
        Self::new(is_no_color())
    }

    /// Constructs the theme explicitly for `no_color = true|false`.
    pub fn new(no_color: bool) -> Self {
        if no_color {
            Self {
                no_color: true,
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
}
