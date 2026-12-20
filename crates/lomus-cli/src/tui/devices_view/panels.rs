use super::{TrashEntryView, fingerprint_prefix};
use crate::tui::state::Breakpoint;
use crate::tui::sync_view::{
    FleetRefreshState, FleetSnapshot, format_bytes_short, format_relative_age,
};
use crate::tui::text::{
    display_width, sanitize_terminal_text, truncate_end_graphemes, truncate_middle_graphemes,
};
use crate::tui::theme::{DevicePlatform, Theme, glyphs};
use chrono::{DateTime, Utc};
use lomus_core::protocol::DeviceInfo;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Padding, Paragraph, Wrap};
use uuid::Uuid;

/// Borrowed inputs for rendering the Paired Devices roster pane.
pub(super) struct DevicesPaneCtx<'a> {
    pub fleet: Option<&'a FleetSnapshot>,
    pub fleet_refresh: &'a FleetRefreshState,
    pub current_device_id: Option<Uuid>,
    pub cursor: usize,
    pub revoking_device_id: Option<Uuid>,
    pub focused: bool,
    pub bp: Breakpoint,
    pub now_utc: DateTime<Utc>,
    pub theme: Theme,
}

/// Renders the Paired Devices roster pane (left/top pane of View `4`).
pub(super) fn render_devices_pane(frame: &mut Frame<'_>, area: Rect, ctx: &DevicesPaneCtx<'_>) {
    let DevicesPaneCtx {
        fleet,
        fleet_refresh,
        current_device_id,
        cursor,
        revoking_device_id,
        focused,
        bp,
        now_utc,
        theme,
    } = *ctx;
    let device_count = fleet.map_or(0, |f| f.devices.len());
    let (border_type, border_style) = theme.pane_border(focused);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .padding(Padding::horizontal(1))
        .title(Line::from(Span::styled(
            format!(" PAIRED DEVICES ({device_count}) "),
            if focused {
                theme.accent
            } else {
                theme.ink_secondary
            },
        )));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let mut lines: Vec<Line<'_>> = Vec::new();
    let max_w = inner.width as usize;

    // Action bar kept directly visible on the first viewport.
    let actions = if bp == Breakpoint::Narrow {
        "[p] Pair  [x] Revoke  [R] Match"
    } else {
        "[p] Pair New Device  [x] Revoke  [R] Match Local Files  [f] Refresh"
    };
    lines.push(Line::from(Span::styled(
        truncate_end_graphemes(actions, max_w),
        theme.info,
    )));

    match fleet_refresh {
        FleetRefreshState::Loading => {
            lines.push(Line::from(vec![
                Span::styled(format!("{} ", glyphs::SYNCING), theme.info),
                Span::styled("Refreshing paired Devices…", theme.ink_secondary),
            ]));
        }
        FleetRefreshState::Error(err) => {
            lines.push(Line::from(Span::styled(
                truncate_end_graphemes(
                    &format!("{} Fleet refresh failed: {err}", glyphs::ERR),
                    max_w,
                ),
                theme.status_error,
            )));
        }
        FleetRefreshState::Idle => {}
    }

    let Some(snapshot) = fleet else {
        if !matches!(fleet_refresh, FleetRefreshState::Loading) {
            lines.push(Line::default());
            lines.push(Line::from(Span::styled(
                format!(
                    "{} No remote Devices loaded yet — press p to pair or f to refresh.",
                    glyphs::LOCAL_ONLY
                ),
                theme.ink_muted,
            )));
        }
        frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
        return;
    };

    if snapshot.devices.is_empty() {
        lines.push(Line::default());
        lines.push(Line::from(Span::styled(
            format!(
                "{} No remote Devices paired yet — press p to pair.",
                glyphs::LOCAL_ONLY
            ),
            theme.ink_muted,
        )));
        frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
        return;
    }

    let remote_count = snapshot
        .devices
        .iter()
        .filter(|d| current_device_id != Some(d.device_id))
        .count();
    if remote_count == 0 {
        lines.push(Line::from(Span::styled(
            format!(
                "{} No remote Devices paired yet — press p to pair.",
                glyphs::LOCAL_ONLY
            ),
            theme.ink_muted,
        )));
    }
    lines.push(Line::default());

    let row_budget = inner.height.saturating_sub(lines.len() as u16) as usize;
    let start = if row_budget == 0 || cursor < row_budget / 2 {
        0
    } else {
        (cursor + 1).saturating_sub(row_budget / 2).min(
            snapshot
                .devices
                .len()
                .saturating_sub((row_budget / 2).max(1)),
        )
    };

    let mut rendered_rows = 0usize;
    for (idx, dev) in snapshot.devices.iter().enumerate().skip(start) {
        if rendered_rows + 2 > row_budget && rendered_rows > 0 {
            break;
        }
        let is_selected = idx == cursor;
        let is_current = current_device_id == Some(dev.device_id);
        let is_revoking = revoking_device_id == Some(dev.device_id);
        let marker = if is_selected && focused {
            glyphs::FOCUS
        } else {
            " "
        };
        let badge = if is_current { " [this device]" } else { "" };
        let name = sanitize_terminal_text(&dev.name);
        let platform = sanitize_terminal_text(&dev.platform);
        let platform_kind = DevicePlatform::resolve(&dev.platform, is_current);
        let icon = platform_kind.icon(theme.nerd_fonts);
        let fp = fingerprint_prefix(dev.tls_fingerprint.as_deref());
        let last_sync = dev
            .last_sync_at
            .map(|ts| format_relative_age(ts, now_utc))
            .unwrap_or_else(|| "never".to_string());
        let platform_suffix = if matches!(bp, Breakpoint::Narrow | Breakpoint::TooSmall) {
            String::new()
        } else {
            format!(" ({platform})")
        };

        if is_selected {
            let row_style = if focused {
                theme.focused_row
            } else {
                theme.accent_soft
            };
            let top_line = truncate_end_graphemes(
                &format!("{marker} {icon} {name}{platform_suffix}{badge}"),
                max_w,
            );
            lines.push(Line::from(Span::styled(top_line, row_style)));
        } else {
            let prefix = format!("{marker} ");
            let icon_seg = format!("{icon} ");
            let icon_style = if is_current {
                theme.accent_soft
            } else {
                theme.ink_secondary
            };
            let used = display_width(&prefix) + display_width(&icon_seg);
            let rest = truncate_end_graphemes(
                &format!("{name}{platform_suffix}{badge}"),
                max_w.saturating_sub(used),
            );
            let mut spans = vec![
                Span::styled(prefix, theme.ink_primary),
                Span::styled(icon_seg, icon_style),
            ];
            let name_w = display_width(&name);
            let rest_w = display_width(&rest);
            if rest_w >= name_w && rest.starts_with(&name) {
                let after_name = &rest[name.len()..];
                spans.push(Span::styled(name, theme.ink_primary));
                if !platform_suffix.is_empty() && after_name.starts_with(&platform_suffix) {
                    let after_plat = &after_name[platform_suffix.len()..];
                    spans.push(Span::styled(platform_suffix, theme.ink_muted));
                    if !after_plat.is_empty() {
                        spans.push(Span::styled(after_plat.to_string(), theme.accent_soft));
                    }
                } else if !after_name.is_empty() {
                    let style = if !platform_suffix.is_empty() {
                        theme.ink_muted
                    } else {
                        theme.accent_soft
                    };
                    spans.push(Span::styled(after_name.to_string(), style));
                }
            } else {
                spans.push(Span::styled(rest, theme.ink_primary));
            }
            lines.push(Line::from(spans));
        }

        let (status_label, status_style) =
            device_status_badge(dev, is_revoking, snapshot.current_seq, theme);
        let indent = "    ";
        let status_text =
            truncate_end_graphemes(&status_label, max_w.saturating_sub(display_width(indent)));
        let tail_raw = if matches!(bp, Breakpoint::Narrow | Breakpoint::TooSmall) {
            format!("  ·  sync {last_sync}  ·  rev {}", dev.last_pulled_seq)
        } else {
            format!(
                "  ·  fp {fp}  ·  sync {last_sync}  ·  rev {}",
                dev.last_pulled_seq
            )
        };
        let tail_budget = max_w.saturating_sub(display_width(indent) + display_width(&status_text));
        let mut meta_spans = vec![Span::raw(indent), Span::styled(status_text, status_style)];
        if tail_budget > 0 {
            meta_spans.push(Span::styled(
                truncate_end_graphemes(&tail_raw, tail_budget),
                theme.ink_muted,
            ));
        }
        lines.push(Line::from(meta_spans));
        rendered_rows += 2;
    }

    frame.render_widget(Paragraph::new(lines), inner);
}

fn device_status_badge(
    dev: &DeviceInfo,
    is_revoking: bool,
    current_seq: Option<i64>,
    theme: Theme,
) -> (String, Style) {
    if is_revoking {
        (format!("{} revoking", glyphs::SYNCING), theme.info)
    } else if dev.last_sync_at.is_none() {
        (
            format!("{} never synced", glyphs::LOCAL_ONLY),
            theme.ink_muted,
        )
    } else if dev.pending_blob_deliveries > 0 {
        (
            format!("{} pending {}", glyphs::WARN, dev.pending_blob_deliveries),
            theme.status_warning,
        )
    } else if current_seq.is_some_and(|seq| dev.last_pulled_seq < seq) {
        (format!("{} behind", glyphs::WARN), theme.status_warning)
    } else {
        (format!("{} synced", glyphs::SYNCED), theme.status_synced)
    }
}

/// Borrowed inputs for the reusable 30-day `<Library Root>/.lomus/trash/` recovery pane.
pub struct TrashPaneCtx<'a> {
    pub entries: &'a [TrashEntryView],
    pub cursor: usize,
    pub busy_track: Option<Uuid>,
    pub focused: bool,
    pub bp: Breakpoint,
    pub theme: Theme,
}

/// Reusable 30-day `<Library Root>/.lomus/trash/` recovery pane shared by Views `3` and `4`.
pub fn render_trash_pane(frame: &mut Frame<'_>, area: Rect, ctx: &TrashPaneCtx<'_>) {
    let TrashPaneCtx {
        entries,
        cursor,
        busy_track,
        focused,
        bp,
        theme,
    } = *ctx;
    let (border_type, border_style) = theme.pane_border(focused);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .padding(Padding::horizontal(1))
        .title(Line::from(Span::styled(
            format!(" .LOMUS/TRASH ({}) ", entries.len()),
            if focused {
                theme.accent
            } else {
                theme.ink_secondary
            },
        )));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let max_w = inner.width as usize;
    let mut lines: Vec<Line<'_>> = Vec::new();
    let actions = if bp == Breakpoint::Narrow {
        "[r] Restore  [D] Delete"
    } else {
        "[r] Restore to Playlist(s)  [D] Delete Permanently"
    };
    lines.push(Line::from(Span::styled(
        truncate_end_graphemes(actions, max_w),
        theme.info,
    )));

    if entries.is_empty() {
        lines.push(Line::default());
        lines.push(Line::from(Span::styled(
            truncate_end_graphemes(
                &format!(
                    "{} .lomus/trash/ is empty (deleted Tracks remain recoverable for 30 days).",
                    glyphs::LOCAL_ONLY
                ),
                max_w,
            ),
            theme.ink_muted,
        )));
        frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
        return;
    }

    lines.push(Line::default());
    let row_budget = inner.height.saturating_sub(lines.len() as u16) as usize;
    let items_per_screen = (row_budget / 2).max(1);
    let start = if cursor < items_per_screen {
        0
    } else {
        cursor + 1 - items_per_screen
    };

    for (idx, entry) in entries.iter().enumerate().skip(start) {
        if lines.len() + 2 > inner.height as usize && idx > start {
            break;
        }
        let is_selected = idx == cursor;
        let is_busy = busy_track == Some(entry.track_id);
        let marker = if is_selected && focused {
            glyphs::FOCUS
        } else {
            " "
        };
        let suffix = if is_busy { " ◐" } else { "" };
        let name_budget = max_w.saturating_sub(2 + display_width(suffix));
        let name = truncate_middle_graphemes(&entry.canonical_filename, name_budget);
        let style = if is_selected && focused {
            theme.focused_row
        } else if is_selected {
            theme.accent_soft
        } else {
            theme.ink_primary
        };
        lines.push(Line::from(Span::styled(
            format!("{marker} {name}{suffix}"),
            style,
        )));

        let expiry = if entry.days_remaining <= 0 {
            "expiring".to_string()
        } else {
            format!("{}d left", entry.days_remaining)
        };
        let playlist_note = if entry.original_playlist_exists {
            sanitize_terminal_text(&entry.original_playlist)
        } else {
            format!(
                "{} (deleted)",
                sanitize_terminal_text(&entry.original_playlist)
            )
        };
        let deleted_on = entry.trashed_at.format("%Y-%m-%d");
        let size = format_bytes_short(entry.byte_size);
        let meta = if bp == Breakpoint::Narrow {
            format!("    {playlist_note} · {expiry} · {size}")
        } else {
            format!("    {playlist_note} · {expiry} · {size} · {deleted_on}")
        };
        let meta_style = if entry.days_remaining <= 3 {
            theme.status_warning
        } else {
            theme.ink_muted
        };
        lines.push(Line::from(Span::styled(
            truncate_end_graphemes(&meta, max_w),
            meta_style,
        )));
    }

    frame.render_widget(Paragraph::new(lines), inner);
}
