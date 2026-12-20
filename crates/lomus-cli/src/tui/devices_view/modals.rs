use super::{PairQrModalState, active_playlists};
use crate::tui::help::centered_rect;
use crate::tui::state::{Breakpoint, LibraryData};
use crate::tui::sync_view::format_bytes_short;
use crate::tui::text::{
    display_width, sanitize_terminal_text, truncate_end_graphemes, truncate_middle_graphemes,
};
use crate::tui::theme::{DevicePlatform, Theme, glyphs};
use chrono::Utc;
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Padding, Paragraph, Wrap};
use uuid::Uuid;

/// Renders the `[p] Pair New Device` QR modal with quiet zone, plaintext URI, and countdown.
pub(super) fn render_pair_qr_modal(
    frame: &mut Frame<'_>,
    area: Rect,
    state: Option<&PairQrModalState>,
    server_url: &str,
    bp: Breakpoint,
    theme: Theme,
) {
    let popup_w = area
        .width
        .saturating_sub(4)
        .min(92)
        .max(area.width.saturating_sub(2).min(36));
    let max_h = area.height.saturating_sub(2);
    let popup_h = match state {
        Some(PairQrModalState::Ready(qr)) if bp != Breakpoint::Narrow => {
            (qr.qr_lines.len() as u16 + 8).min(max_h)
        }
        Some(PairQrModalState::Ready(qr)) => (qr.qr_lines.len() as u16 + 12).min(max_h),
        _ => 11.min(max_h),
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
            let clean_server_url = sanitize_terminal_text(server_url);
            let clean_uri = sanitize_terminal_text(&qr.uri);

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

                let meta = vec![
                    Line::from(vec![
                        Span::styled("Server URL    ", theme.ink_muted),
                        Span::styled(clean_server_url, theme.ink_secondary),
                    ]),
                    Line::from(vec![
                        Span::styled("Pairing Code  ", theme.ink_muted),
                        Span::styled(sanitize_terminal_text(&qr.code), theme.accent_soft),
                    ]),
                    Line::from(vec![
                        Span::styled("Pair URI      ", theme.ink_muted),
                        Span::styled(clean_uri, theme.ink_secondary),
                    ]),
                    Line::from(vec![
                        Span::styled("Expiry        ", theme.ink_muted),
                        expiry_line.spans[0].clone(),
                        expiry_line.spans[1].clone(),
                    ]),
                    Line::default(),
                    Line::from(Span::styled(
                        "Single-use token. Scan on Android or copy full URI.",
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
                let url_text = format!("URL: {clean_server_url}");
                let header_rows = 2u16
                    .saturating_add(wrapped_rows(&url_text, max_w))
                    .saturating_add(wrapped_rows(&clean_uri, max_w))
                    .min(inner.height);
                let [meta_rect, qr_rect] = Layout::default()
                    .direction(Direction::Vertical)
                    .constraints([Constraint::Length(header_rows), Constraint::Min(0)])
                    .areas(inner);
                let meta = vec![
                    Line::from(vec![
                        Span::styled("Code: ", theme.ink_muted),
                        Span::styled(sanitize_terminal_text(&qr.code), theme.accent_soft),
                        Span::raw("  "),
                        expiry_line.spans[0].clone(),
                        expiry_line.spans[1].clone(),
                    ]),
                    Line::from(Span::styled(url_text, theme.ink_secondary)),
                    Line::from(Span::styled(clean_uri, theme.ink_secondary)),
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
                frame.render_widget(Paragraph::new(meta).wrap(Wrap { trim: false }), meta_rect);
                if qr_rect.height > 0 {
                    let qr_lines: Vec<Line<'_>> = qr
                        .qr_lines
                        .iter()
                        .take(qr_rect.height as usize)
                        .map(|line| {
                            Line::from(Span::styled(
                                truncate_end_graphemes(line, max_w),
                                theme.ink_primary,
                            ))
                        })
                        .collect();
                    frame.render_widget(Paragraph::new(qr_lines), qr_rect);
                }
            }
        }
    }
}

fn wrapped_rows(text: &str, width: usize) -> u16 {
    if width == 0 {
        return 1;
    }
    let w = display_width(text).max(1);
    w.div_ceil(width).min(u16::MAX as usize) as u16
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
    let popup_w = area
        .width
        .saturating_sub(6)
        .max(area.width.saturating_sub(2).min(38))
        .min(66);
    let clean_name = sanitize_terminal_text(device_name);
    let clean_platform = sanitize_terminal_text(platform);
    let icon = DevicePlatform::from_platform_str(platform).icon(theme.nerd_fonts);
    let body = vec![
        Line::from(vec![
            Span::styled("Device: ", theme.ink_secondary),
            Span::styled(format!("{icon} "), theme.ink_secondary),
            Span::styled(
                truncate_end_graphemes(&clean_name, popup_w.saturating_sub(20) as usize),
                theme.ink_primary,
            ),
            Span::styled(format!(" ({clean_platform})"), theme.ink_muted),
        ]),
        Line::from(Span::styled(format!("ID: {device_id}"), theme.ink_muted)),
        Line::default(),
        Line::from(Span::styled(
            "This invalidates the Device token and clears its sync state and pending deliveries so storage and Tombstone cleanup never stall.",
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
    let popup_w = area
        .width
        .saturating_sub(6)
        .max(area.width.saturating_sub(2).min(38))
        .min(66);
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
    let popup_w = area
        .width
        .saturating_sub(6)
        .max(area.width.saturating_sub(2).min(38))
        .min(64);
    let max_h = area.height.saturating_sub(2);
    let popup_h = (playlists.len() as u16 + 10).max(12.min(max_h)).min(max_h);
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
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let max_w = inner.width as usize;
    let [top_rect, footer_rect] = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(1), Constraint::Length(2.min(inner.height))])
        .areas(inner);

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

    let list_budget = top_rect.height.saturating_sub(lines.len() as u16) as usize;
    let list_start = if list_budget == 0 || cursor < list_budget {
        0
    } else {
        cursor + 1 - list_budget
    };
    for (idx, (pid, name)) in playlists
        .iter()
        .enumerate()
        .skip(list_start)
        .take(list_budget)
    {
        let checked = selected_playlist_ids.contains(pid);
        let mark = if checked {
            glyphs::CHECK_ON
        } else {
            glyphs::CHECK_OFF
        };
        let arrow = if idx == cursor { glyphs::FOCUS } else { " " };
        let style = if idx == cursor {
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
    frame.render_widget(Paragraph::new(lines), top_rect);

    let cancel_style = if !confirm_focused {
        theme.focused_row
    } else {
        theme.ink_secondary
    };
    let restore_style = if confirm_focused {
        theme.focused_row
    } else {
        theme.accent_soft
    };
    let hint = if max_w < 50 {
        "Space toggle · Tab/h/l choose · Enter ok · Esc"
    } else {
        "Space toggle · Tab/h/l Cancel/Restore · Enter confirm · Esc close"
    };
    let footer_lines = vec![
        Line::from(vec![
            Span::raw(" "),
            Span::styled(" [ Cancel ] ", cancel_style),
            Span::raw("   "),
            Span::styled(" [ Restore ] ", restore_style),
        ]),
        Line::from(Span::styled(
            truncate_end_graphemes(hint, max_w),
            theme.ink_muted,
        )),
    ];
    frame.render_widget(Paragraph::new(footer_lines), footer_rect);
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
        body,
        confirm_label,
        confirm_focused,
        width,
        height,
        theme,
    } = spec;
    let clamped_h = height.min(area.height.saturating_sub(2));
    let popup = centered_rect(area, width, clamped_h);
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
    if inner.width == 0 || inner.height == 0 {
        return;
    }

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

    let [body_rect, footer_rect] = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(1), Constraint::Length(2.min(inner.height))])
        .areas(inner);
    frame.render_widget(Paragraph::new(body).wrap(Wrap { trim: false }), body_rect);

    let max_w = inner.width as usize;
    let gap = if max_w < 34 { " " } else { "   " };
    let hint = if max_w < 46 {
        "Tab/←/→ choose · Enter ok · Esc cancel"
    } else {
        "Tab/Left/Right choose · Enter confirm · Esc cancel"
    };
    let footer = vec![
        Line::from(vec![
            Span::styled(" [ Cancel ] ", cancel_style),
            Span::raw(gap),
            Span::styled(confirm_label, confirm_style),
        ]),
        Line::from(Span::styled(
            truncate_end_graphemes(hint, max_w),
            theme.ink_muted,
        )),
    ];
    frame.render_widget(Paragraph::new(footer), footer_rect);
}
