use super::render::{RenderEnv, render_playlists_pane, render_right_pane_content};
use crate::tui::help::centered_rect;
use crate::tui::state::preview_playlist_sanitization;
use crate::tui::text::truncate_end_graphemes;
use crate::tui::theme::Theme;
use lomus_core::MAX_PLAYLIST_NAME_BYTES;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Padding, Paragraph, Wrap};

pub(super) fn render_playlist_name_modal(
    frame: &mut Frame<'_>,
    area: Rect,
    title: &str,
    original_name: Option<&str>,
    raw_value: &str,
    error: Option<&str>,
    theme: Theme,
) {
    let popup_w = area
        .width
        .saturating_sub(6)
        .min(64)
        .max(area.width.saturating_sub(2).min(36));
    let popup_h = 11.min(area.height.saturating_sub(2));
    let popup = centered_rect(area, popup_w, popup_h);
    frame.render_widget(Clear, popup);

    let (border_type, border_style) = theme.pane_border(true);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .padding(Padding::horizontal(1))
        .title(Line::from(Span::styled(title, theme.accent)));

    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let (clean, byte_len) = preview_playlist_sanitization(raw_value);
    let budget = inner.width.saturating_sub(14) as usize;
    let shown_input = truncate_end_graphemes(raw_value, budget);
    let shown_preview = if clean.is_empty() {
        "<empty>".to_string()
    } else {
        truncate_end_graphemes(&clean, budget)
    };

    let mut lines = Vec::new();
    if let Some(orig) = original_name {
        lines.push(Line::from(vec![
            Span::styled("Current: ", theme.ink_secondary),
            Span::styled(truncate_end_graphemes(orig, budget), theme.ink_primary),
        ]));
    } else {
        lines.push(Line::from(Span::styled(
            "Enter cross-OS safe Playlist folder name:",
            theme.ink_secondary,
        )));
    }
    lines.push(Line::from(vec![
        Span::styled("Name:    ", theme.accent_soft),
        Span::styled(format!("[{shown_input}▏]"), theme.info),
    ]));
    let counter_style = if byte_len >= MAX_PLAYLIST_NAME_BYTES {
        theme.status_warning
    } else {
        theme.ink_muted
    };
    lines.push(Line::from(vec![
        Span::styled("Folder:  ", theme.ink_secondary),
        Span::styled(shown_preview, theme.ink_primary),
        Span::styled(
            format!("  ({byte_len}/{MAX_PLAYLIST_NAME_BYTES}B)"),
            counter_style,
        ),
    ]));
    lines.push(Line::default());
    if let Some(err) = error {
        lines.push(Line::from(Span::styled(
            truncate_end_graphemes(err, inner.width as usize),
            theme.status_error,
        )));
    } else {
        lines.push(Line::from(Span::styled(
            "Enter Save · Esc Cancel (NFC normalized, 64B UTF-8 max)",
            theme.ink_muted,
        )));
    }

    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

struct ConfirmModalSpec<'a> {
    title: &'a str,
    body: Vec<Line<'a>>,
    confirm_focused: bool,
    width: u16,
    height: u16,
    theme: Theme,
}

fn render_confirm_modal(frame: &mut Frame<'_>, area: Rect, spec: ConfirmModalSpec<'_>) {
    let clamped_h = spec.height.min(area.height.saturating_sub(2));
    let popup = centered_rect(area, spec.width, clamped_h);
    frame.render_widget(Clear, popup);

    let (border_type, border_style) = spec.theme.pane_border(true);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .padding(Padding::horizontal(1))
        .title(Line::from(Span::styled(
            spec.title,
            spec.theme.status_error,
        )));

    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let cancel_style = if !spec.confirm_focused {
        spec.theme.focused_row
    } else {
        spec.theme.ink_secondary
    };
    let confirm_style = if spec.confirm_focused {
        spec.theme.focused_row
    } else {
        spec.theme.status_error
    };

    let [body_rect, footer_rect] = ratatui::layout::Layout::default()
        .direction(ratatui::layout::Direction::Vertical)
        .constraints([
            ratatui::layout::Constraint::Min(1),
            ratatui::layout::Constraint::Length(2.min(inner.height)),
        ])
        .areas(inner);
    frame.render_widget(
        Paragraph::new(spec.body).wrap(Wrap { trim: false }),
        body_rect,
    );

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
            Span::styled(" [ Move to Trash ] ", confirm_style),
        ]),
        Line::from(Span::styled(
            truncate_end_graphemes(hint, max_w),
            spec.theme.ink_muted,
        )),
    ];
    frame.render_widget(Paragraph::new(footer), footer_rect);
}

pub(super) fn render_confirm_tombstone_playlist_modal(
    frame: &mut Frame<'_>,
    area: Rect,
    playlist_name: &str,
    membership_count: usize,
    orphan_count: usize,
    confirm_focused: bool,
    theme: Theme,
) {
    let popup_w = area
        .width
        .saturating_sub(6)
        .min(64)
        .max(area.width.saturating_sub(2).min(36));
    let clean_name = truncate_end_graphemes(playlist_name, popup_w.saturating_sub(18) as usize);
    let body = vec![
        Line::from(vec![
            Span::styled("Playlist: ", theme.ink_secondary),
            Span::styled(clean_name, theme.ink_primary),
        ]),
        Line::from(Span::styled(
            format!("{membership_count} Playlist Membership(s) will be removed."),
            theme.ink_primary,
        )),
        Line::from(Span::styled(
            format!("{orphan_count} unique Track(s) will move to .lomus/trash/."),
            if orphan_count > 0 {
                theme.status_warning
            } else {
                theme.ink_secondary
            },
        )),
    ];
    render_confirm_modal(
        frame,
        area,
        ConfirmModalSpec {
            title: " Move Playlist to Trash ",
            body,
            confirm_focused,
            width: popup_w,
            height: 11,
            theme,
        },
    );
}

pub(super) fn render_confirm_batch_tombstone_modal(
    frame: &mut Frame<'_>,
    area: Rect,
    track_count: usize,
    confirm_focused: bool,
    theme: Theme,
) {
    let popup_w = area
        .width
        .saturating_sub(6)
        .min(58)
        .max(area.width.saturating_sub(2).min(34));
    let body = vec![Line::from(Span::styled(
        format!(
            "Quarantine {track_count} selected Track(s) into .lomus/trash/ and remove their Catalog memberships?"
        ),
        theme.ink_primary,
    ))];
    render_confirm_modal(
        frame,
        area,
        ConfirmModalSpec {
            title: " Move Selected Tracks to Trash ",
            body,
            confirm_focused,
            width: popup_w,
            height: 9,
            theme,
        },
    );
}

pub(super) fn render_narrow_playlist_drawer(
    frame: &mut Frame<'_>,
    area: Rect,
    env: &RenderEnv<'_>,
) {
    let popup = centered_rect(
        area,
        area.width
            .saturating_sub(4)
            .min(56)
            .max(area.width.saturating_sub(2).min(32)),
        area.height
            .saturating_sub(4)
            .min(18)
            .max(area.height.saturating_sub(2).min(8)),
    );
    frame.render_widget(Clear, popup);
    // Highlight Playlists pane inside modal drawer using Browse rendering logic.
    render_playlists_pane(frame, popup, env, true);
}

pub(super) fn render_detail_drawer(frame: &mut Frame<'_>, area: Rect, env: &RenderEnv<'_>) {
    let popup = centered_rect(
        area,
        area.width
            .saturating_sub(4)
            .min(68)
            .max(area.width.saturating_sub(2).min(36)),
        area.height
            .saturating_sub(3)
            .min(24)
            .max(area.height.saturating_sub(2).min(10)),
    );
    frame.render_widget(Clear, popup);
    render_right_pane_content(frame, popup, env, true);
}
