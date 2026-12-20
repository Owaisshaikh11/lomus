use crate::tui::help::centered_rect;
use crate::tui::state::ModalKind;
use crate::tui::text::{sanitize_terminal_text, truncate_middle_graphemes};
use crate::tui::theme::Theme;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Padding, Paragraph, Wrap};

/// Renders the confirmation dialog for `Consolidate & Keep Selected` (default focus `[Cancel]`).
pub fn render_consolidate_modal(
    frame: &mut Frame<'_>,
    area: Rect,
    modal: &ModalKind,
    theme: Theme,
) {
    let ModalKind::ConfirmConsolidateDuplicates {
        kept_filename,
        dropped_filenames,
        merged_playlist_count,
        backfill_fields,
        confirm_focused,
        ..
    } = modal
    else {
        return;
    };

    let width = area
        .width
        .saturating_sub(4)
        .min(72)
        .max(area.width.saturating_sub(2).min(36));
    let max_h = area.height.saturating_sub(2);
    let height = (11 + dropped_filenames.len().min(4) as u16).min(max_h);
    let popup = centered_rect(area, width, height);
    frame.render_widget(Clear, popup);

    let (border_type, border_style) = theme.pane_border(true);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .padding(Padding::horizontal(1))
        .title(Line::from(Span::styled(
            " CONSOLIDATE DUPLICATES ",
            theme.status_warning,
        )));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let max_w = inner.width as usize;
    let mut lines: Vec<Line<'_>> = vec![
        Line::from(vec![
            Span::styled("Keep:    ", theme.ink_muted),
            Span::styled(
                truncate_middle_graphemes(
                    &sanitize_terminal_text(kept_filename),
                    max_w.saturating_sub(10),
                ),
                theme.status_synced,
            ),
        ]),
        Line::from(Span::styled(
            "Drop to .lomus/trash/ (Tombstone):",
            theme.ink_muted,
        )),
    ];

    for name in dropped_filenames.iter().take(4) {
        lines.push(Line::from(vec![
            Span::raw("  • "),
            Span::styled(
                truncate_middle_graphemes(&sanitize_terminal_text(name), max_w.saturating_sub(4)),
                theme.status_error,
            ),
        ]));
    }
    if dropped_filenames.len() > 4 {
        lines.push(Line::from(Span::styled(
            format!("  … and {} more", dropped_filenames.len() - 4),
            theme.ink_muted,
        )));
    }

    lines.push(Line::default());
    let pl_msg = if *merged_playlist_count > 0 {
        format!("+{merged_playlist_count} Playlist Membership(s) merged into kept Track")
    } else {
        "No additional Playlist Memberships to merge".to_string()
    };
    lines.push(Line::from(Span::styled(pl_msg, theme.ink_secondary)));

    let fill_msg = if backfill_fields.is_empty() {
        "Metadata fill: kept Track already has matching tags".to_string()
    } else {
        format!("Metadata fill: {}", backfill_fields.join(", "))
    };
    lines.push(Line::from(Span::styled(fill_msg, theme.ink_secondary)));

    let cancel_style = if !*confirm_focused {
        theme.focused_row
    } else {
        theme.ink_secondary
    };
    let confirm_style = if *confirm_focused {
        theme.focused_row
    } else {
        theme.status_warning
    };

    let [body_rect, footer_rect] = ratatui::layout::Layout::default()
        .direction(ratatui::layout::Direction::Vertical)
        .constraints([
            ratatui::layout::Constraint::Min(1),
            ratatui::layout::Constraint::Length(2.min(inner.height)),
        ])
        .areas(inner);
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), body_rect);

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
            Span::styled(" [ Consolidate ] ", confirm_style),
        ]),
        Line::from(Span::styled(
            crate::tui::text::truncate_end_graphemes(hint, max_w),
            theme.ink_muted,
        )),
    ];
    frame.render_widget(Paragraph::new(footer), footer_rect);
}
