use super::{PairQrModalState, TrashEntryView, active_playlists, fingerprint_prefix};
use crate::tui::help::centered_rect;
use crate::tui::state::{Breakpoint, LibraryData};
use crate::tui::sync_view::{
    FleetRefreshState, FleetSnapshot, format_bytes_short, format_relative_age,
};
use crate::tui::text::{
    display_width, sanitize_terminal_text, truncate_end_graphemes, truncate_middle_graphemes,
};
use crate::tui::theme::{Theme, glyphs};
use chrono::{DateTime, Utc};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Padding, Paragraph, Wrap};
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
        "[p] Pair  [x] Revoke  [R] Reconcile"
    } else {
        "[p] Pair New Device  [x] Revoke  [R] Seed Reconcile  [f] Refresh"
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
        let fp = fingerprint_prefix(dev.tls_fingerprint.as_deref());
        let last_sync = dev
            .last_sync_at
            .map(|ts| format_relative_age(ts, now_utc))
            .unwrap_or_else(|| "never".to_string());

        let header_style = if is_selected && focused {
            theme.focused_row
        } else if is_selected {
            theme.accent_soft
        } else {
            theme.ink_primary
        };
        let status_tag = if is_revoking { " (revoking…)" } else { "" };
        let top_line = truncate_end_graphemes(
            &format!("{marker} {name} ({platform}){badge}{status_tag}"),
            max_w,
        );
        lines.push(Line::from(Span::styled(top_line, header_style)));

        let meta_line = truncate_end_graphemes(
            &format!(
                "    tls {fp}  ·  sync {last_sync}  ·  seq {}",
                dev.last_pulled_seq
            ),
            max_w,
        );
        lines.push(Line::from(Span::styled(meta_line, theme.ink_muted)));
        rendered_rows += 2;
    }

    frame.render_widget(Paragraph::new(lines), inner);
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
        "[r] Restore  [D] Purge"
    } else {
        "[r] Restore to Playlist(s)  [D] Purge Now"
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
        let name_budget = max_w.saturating_sub(4 + suffix.len());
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

/// Renders the `[p] Pair New Device` QR modal with quiet zone, plaintext URI, and countdown.
pub(super) fn render_pair_qr_modal(
    frame: &mut Frame<'_>,
    area: Rect,
    state: Option<&PairQrModalState>,
    server_url: &str,
    bp: Breakpoint,
    theme: Theme,
) {
    let popup_w = area.width.saturating_sub(4).clamp(36, 92);
    let popup_h = match state {
        Some(PairQrModalState::Ready(qr)) if bp != Breakpoint::Narrow => {
            (qr.qr_lines.len() as u16 + 6).clamp(16, area.height.saturating_sub(2))
        }
        Some(PairQrModalState::Ready(qr)) => {
            (qr.qr_lines.len() as u16 + 10).clamp(14, area.height.saturating_sub(2))
        }
        _ => 11.min(area.height.saturating_sub(2)),
    };
    let popup = centered_rect(area, popup_w, popup_h);
    frame.render_widget(Clear, popup);

    let (border_type, border_style) = theme.pane_border(true);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .padding(Padding::horizontal(1))
        .title(Line::from(Span::styled(" Pair New Device ", theme.accent)));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    match state {
        None | Some(PairQrModalState::Minting) => {
            let lines = vec![
                Line::default(),
                Line::from(vec![
                    Span::styled(format!("{} ", glyphs::SYNCING), theme.info),
                    Span::styled("Minting single-use pairing code…", theme.ink_primary),
                ]),
                Line::default(),
                Line::from(Span::styled("Esc Cancel", theme.ink_muted)),
            ];
            frame.render_widget(Paragraph::new(lines), inner);
        }
        Some(PairQrModalState::Error(err)) => {
            let lines = vec![
                Line::from(Span::styled(
                    format!("{} Could not mint pairing code.", glyphs::ERR),
                    theme.status_error,
                )),
                Line::from(Span::styled(
                    sanitize_terminal_text(err),
                    theme.ink_secondary,
                )),
                Line::default(),
                Line::from(Span::styled("[r] Retry   [Esc] Close", theme.info)),
            ];
            frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
        }
        Some(PairQrModalState::Ready(qr)) => {
            let secs_left = (qr.expires_at - Utc::now()).num_seconds().max(0);
            let mm = secs_left / 60;
            let ss = secs_left % 60;
            let expiry_line = if secs_left == 0 {
                Line::from(vec![
                    Span::styled(format!("{} ", glyphs::WARN), theme.status_warning),
                    Span::styled("Expired — close and press p", theme.status_warning),
                ])
            } else {
                Line::from(vec![
                    Span::styled(format!("{} ", glyphs::SYNCING), theme.info),
                    Span::styled(format!("{mm:02}:{ss:02} remaining"), theme.ink_primary),
                ])
            };
            let copy_label = if qr.copied {
                format!("{} Copied URI", glyphs::CHECK_ON)
            } else {
                "[c] Copy URI".to_string()
            };
            let qr_w = qr
                .qr_lines
                .iter()
                .map(|l| display_width(l))
                .max()
                .unwrap_or(0) as u16;

            if bp != Breakpoint::Narrow && inner.width >= qr_w + 30 && inner.height >= 8 {
                let [left_qr, right_meta] = Layout::default()
                    .direction(Direction::Horizontal)
                    .constraints([Constraint::Length(qr_w + 2), Constraint::Min(24)])
                    .areas(inner);
                let qr_lines: Vec<Line<'_>> = qr
                    .qr_lines
                    .iter()
                    .map(|l| Line::from(Span::styled(l.as_str(), theme.ink_primary)))
                    .collect();
                frame.render_widget(Paragraph::new(qr_lines), left_qr);

                let meta_w = right_meta.width as usize;
                let meta = vec![
                    Line::from(vec![
                        Span::styled("Server URL    ", theme.ink_muted),
                        Span::styled(
                            truncate_end_graphemes(server_url, meta_w.saturating_sub(14)),
                            theme.ink_secondary,
                        ),
                    ]),
                    Line::from(vec![
                        Span::styled("Pairing Code  ", theme.ink_muted),
                        Span::styled(sanitize_terminal_text(&qr.code), theme.accent_soft),
                    ]),
                    Line::from(vec![
                        Span::styled("Pair URI      ", theme.ink_muted),
                        Span::styled(
                            truncate_end_graphemes(&qr.uri, meta_w.saturating_sub(14)),
                            theme.ink_secondary,
                        ),
                    ]),
                    Line::from(vec![
                        Span::styled("Expiry        ", theme.ink_muted),
                        expiry_line.spans[0].clone(),
                        expiry_line.spans[1].clone(),
                    ]),
                    Line::default(),
                    Line::from(Span::styled(
                        "Single-use token. Scan on Android or paste URI.",
                        theme.ink_muted,
                    )),
                    Line::default(),
                    Line::from(vec![
                        Span::styled(
                            copy_label,
                            if qr.copied {
                                theme.status_synced
                            } else {
                                theme.info
                            },
                        ),
                        Span::raw("   "),
                        Span::styled("[Esc] Close", theme.ink_secondary),
                    ]),
                ];
                frame.render_widget(Paragraph::new(meta).wrap(Wrap { trim: false }), right_meta);
            } else {
                let max_w = inner.width as usize;
                let mut stacked = vec![
                    Line::from(vec![
                        Span::styled("Code: ", theme.ink_muted),
                        Span::styled(sanitize_terminal_text(&qr.code), theme.accent_soft),
                        Span::raw("  "),
                        expiry_line.spans[0].clone(),
                        expiry_line.spans[1].clone(),
                    ]),
                    Line::from(Span::styled(
                        truncate_end_graphemes(&format!("URL: {server_url}"), max_w),
                        theme.ink_secondary,
                    )),
                    Line::from(Span::styled(
                        truncate_end_graphemes(&qr.uri, max_w),
                        theme.ink_secondary,
                    )),
                    Line::from(vec![
                        Span::styled(copy_label, theme.info),
                        Span::raw("   "),
                        Span::styled("[Esc] Close", theme.ink_secondary),
                    ]),
                ];
                for line in &qr.qr_lines {
                    if stacked.len() >= inner.height as usize {
                        break;
                    }
                    stacked.push(Line::from(Span::styled(
                        truncate_end_graphemes(line, max_w),
                        theme.ink_primary,
                    )));
                }
                frame.render_widget(Paragraph::new(stacked), inner);
            }
        }
    }
}

/// Destructive confirmation modal for `[x] Revoke Device` (default `[Cancel]`).
pub(super) fn render_confirm_revoke_modal(
    frame: &mut Frame<'_>,
    area: Rect,
    device_name: &str,
    device_id: Uuid,
    platform: &str,
    confirm_focused: bool,
    theme: Theme,
) {
    let popup_w = area.width.saturating_sub(6).clamp(38, 66);
    let body = vec![
        Line::from(vec![
            Span::styled("Device: ", theme.ink_secondary),
            Span::styled(
                truncate_end_graphemes(device_name, popup_w.saturating_sub(14) as usize),
                theme.ink_primary,
            ),
            Span::styled(format!(" ({platform})"), theme.ink_muted),
        ]),
        Line::from(Span::styled(format!("ID: {device_id}"), theme.ink_muted)),
        Line::default(),
        Line::from(Span::styled(
            "This invalidates the Device token and cleans its device_sync_state and blob_deliveries so R2 and Tombstone GC never stall.",
            theme.ink_primary,
        )),
    ];
    render_destructive_confirm(
        frame,
        area,
        ConfirmModalSpec {
            title: " Revoke Paired Device ",
            body,
            confirm_label: " [ Revoke Device ] ",
            confirm_focused,
            width: popup_w,
            height: 12,
            theme,
        },
    );
}

/// Destructive confirmation modal for `[D] Purge Now` (default `[Cancel]`).
pub(super) fn render_confirm_purge_modal(
    frame: &mut Frame<'_>,
    area: Rect,
    filename: &str,
    original_playlist: &str,
    byte_size: i64,
    confirm_focused: bool,
    theme: Theme,
) {
    let popup_w = area.width.saturating_sub(6).clamp(38, 66);
    let budget = popup_w.saturating_sub(14) as usize;
    let body = vec![
        Line::from(vec![
            Span::styled("File:     ", theme.ink_secondary),
            Span::styled(
                truncate_middle_graphemes(filename, budget),
                theme.ink_primary,
            ),
        ]),
        Line::from(vec![
            Span::styled("Playlist: ", theme.ink_secondary),
            Span::styled(
                truncate_end_graphemes(original_playlist, budget),
                theme.ink_primary,
            ),
        ]),
        Line::from(vec![
            Span::styled("Size:     ", theme.ink_secondary),
            Span::styled(format_bytes_short(byte_size), theme.ink_secondary),
        ]),
        Line::default(),
        Line::from(Span::styled(
            "Permanently delete this file from .lomus/trash/ now? This skips the 30-day recovery window.",
            theme.status_warning,
        )),
    ];
    render_destructive_confirm(
        frame,
        area,
        ConfirmModalSpec {
            title: " Purge Trash Entry Now ",
            body,
            confirm_label: " [ Purge Now ] ",
            confirm_focused,
            width: popup_w,
            height: 13,
            theme,
        },
    );
}

/// Borrowed inputs for the target Playlist picker modal when restoring an orphaned Track.
pub(super) struct RestorePickerCtx<'a> {
    pub filename: &'a str,
    pub original_playlist: &'a str,
    pub data: &'a LibraryData,
    pub cursor: usize,
    pub selected_playlist_ids: &'a [Uuid],
    pub confirm_focused: bool,
    pub theme: Theme,
}

/// Target Playlist picker shown when restoring a Track whose original Playlist no longer exists.
pub(super) fn render_restore_playlist_picker_modal(
    frame: &mut Frame<'_>,
    area: Rect,
    ctx: &RestorePickerCtx<'_>,
) {
    let RestorePickerCtx {
        filename,
        original_playlist,
        data,
        cursor,
        selected_playlist_ids,
        confirm_focused,
        theme,
    } = *ctx;
    let playlists = active_playlists(data);
    let popup_w = area.width.saturating_sub(6).clamp(38, 64);
    let popup_h = (playlists.len() as u16 + 10).clamp(12, area.height.saturating_sub(2));
    let popup = centered_rect(area, popup_w, popup_h);
    frame.render_widget(Clear, popup);

    let (border_type, border_style) = theme.pane_border(true);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .padding(Padding::horizontal(1))
        .title(Line::from(Span::styled(
            " Restore to Playlist(s) ",
            theme.accent,
        )));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let max_w = inner.width as usize;
    let mut lines = vec![
        Line::from(Span::styled(
            truncate_middle_graphemes(filename, max_w),
            theme.ink_primary,
        )),
        Line::from(Span::styled(
            truncate_end_graphemes(
                &format!(
                    "Original Playlist \"{original_playlist}\" no longer exists. Pick target(s):"
                ),
                max_w,
            ),
            theme.status_warning,
        )),
        Line::default(),
    ];

    let list_budget = inner.height.saturating_sub(6) as usize;
    for (idx, (pid, name)) in playlists.iter().enumerate().take(list_budget) {
        let checked = selected_playlist_ids.contains(pid);
        let mark = if checked {
            glyphs::CHECK_ON
        } else {
            glyphs::CHECK_OFF
        };
        let arrow = if idx == cursor { glyphs::FOCUS } else { " " };
        let style = if idx == cursor && !confirm_focused {
            theme.focused_row
        } else if checked {
            theme.accent_soft
        } else {
            theme.ink_primary
        };
        lines.push(Line::from(Span::styled(
            truncate_end_graphemes(&format!("{arrow} {mark} {name}"), max_w),
            style,
        )));
    }

    lines.push(Line::default());
    let restore_style = if !confirm_focused {
        theme.accent
    } else {
        theme.ink_secondary
    };
    let cancel_style = if confirm_focused {
        theme.focused_row
    } else {
        theme.ink_secondary
    };
    lines.push(Line::from(vec![
        Span::styled(" [ Restore ] ", restore_style),
        Span::raw("   "),
        Span::styled(" [ Cancel ] ", cancel_style),
    ]));
    lines.push(Line::from(Span::styled(
        "Space toggle · Tab Cancel/Restore · Enter confirm · Esc close",
        theme.ink_muted,
    )));

    frame.render_widget(Paragraph::new(lines), inner);
}

struct ConfirmModalSpec<'a> {
    title: &'a str,
    body: Vec<Line<'a>>,
    confirm_label: &'a str,
    confirm_focused: bool,
    width: u16,
    height: u16,
    theme: Theme,
}

fn render_destructive_confirm(frame: &mut Frame<'_>, area: Rect, spec: ConfirmModalSpec<'_>) {
    let ConfirmModalSpec {
        title,
        mut body,
        confirm_label,
        confirm_focused,
        width,
        height,
        theme,
    } = spec;
    let popup = centered_rect(area, width, height);
    frame.render_widget(Clear, popup);

    let (border_type, border_style) = theme.pane_border(true);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .padding(Padding::horizontal(1))
        .title(Line::from(Span::styled(title, theme.status_error)));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let cancel_style = if !confirm_focused {
        theme.focused_row
    } else {
        theme.ink_secondary
    };
    let confirm_style = if confirm_focused {
        theme.focused_row
    } else {
        theme.status_error
    };

    body.push(Line::default());
    body.push(Line::from(vec![
        Span::raw("  "),
        Span::styled(" [ Cancel ] ", cancel_style),
        Span::raw("   "),
        Span::styled(confirm_label, confirm_style),
    ]));
    body.push(Line::from(Span::styled(
        "Tab/Left/Right choose · Enter confirm · Esc cancel",
        theme.ink_muted,
    )));
    frame.render_widget(Paragraph::new(body).wrap(Wrap { trim: false }), inner);
}
