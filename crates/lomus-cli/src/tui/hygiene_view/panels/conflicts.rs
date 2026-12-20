use super::render_pane_frame;
use crate::tui::hygiene_view::format::{
    conflict_kind_badge, conflict_subject, format_conflict_value, format_origin_device,
};
use crate::tui::hygiene_view::{HygieneFocus, HygieneViewWorkflow};
use crate::tui::state::LibraryData;
use crate::tui::sync_view::format_relative_age;
use crate::tui::text::{
    display_width, sanitize_terminal_text, truncate_end_graphemes, truncate_middle_graphemes,
};
use crate::tui::theme::{Theme, glyphs};
use chrono::{DateTime, Utc};
use lomus_core::{ConflictKind, SyncConflict};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Padding, Paragraph, Wrap};

pub(in crate::tui::hygiene_view) fn render_conflicts_queue(
    frame: &mut Frame<'_>,
    area: Rect,
    workflow: &HygieneViewWorkflow,
    data: &LibraryData,
    now: DateTime<Utc>,
    theme: Theme,
) {
    let focused = workflow.focus == HygieneFocus::Queue;
    let conflicts = &data.hygiene_summary.unresolved_conflicts;
    let inner = render_pane_frame(
        frame,
        area,
        format!(" CONFLICTS ({}) ", conflicts.len()),
        focused,
        theme,
    );
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    if conflicts.is_empty() {
        let lines = vec![
            Line::default(),
            Line::from(Span::styled(
                format!("{} No unresolved Sync Conflicts", glyphs::SYNCED),
                theme.status_synced,
            )),
            Line::from(Span::styled(
                "Catalog edits across Devices are clean.",
                theme.ink_muted,
            )),
        ];
        frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
        return;
    }

    let max_w = inner.width as usize;
    let vis_rows = inner.height as usize;
    let scroll = workflow
        .conflict_cursor
        .saturating_sub(vis_rows.saturating_sub(1));

    let mut lines = Vec::with_capacity(vis_rows);
    for (idx, c) in conflicts.iter().enumerate().skip(scroll).take(vis_rows) {
        let selected = idx == workflow.conflict_cursor;
        let marker = if selected { glyphs::FOCUS } else { " " };
        let badge = conflict_kind_badge(c.conflict_kind);
        let age = format_relative_age(c.created_at, now);
        let subject = sanitize_terminal_text(&conflict_subject(c, data));
        let meta = format!(
            " {badge} · {} · {age}",
            sanitize_terminal_text(&c.field_name)
        );
        let min_subject = max_w.min(12);
        let meta_budget = max_w.saturating_sub(min_subject + 2);
        let meta_trunc = truncate_end_graphemes(&meta, meta_budget);
        let subject_budget = max_w.saturating_sub(display_width(&meta_trunc) + 2);
        let subject_trunc = truncate_middle_graphemes(&subject, subject_budget);

        if selected {
            let line = format!("{marker} {subject_trunc}{meta_trunc}");
            lines.push(Line::from(Span::styled(
                truncate_end_graphemes(&line, max_w),
                theme.focused_row,
            )));
        } else {
            let badge_style = match c.conflict_kind {
                ConflictKind::InitialDivergence => theme.status_warning,
                ConflictKind::LwwCollision => theme.accent_soft,
                ConflictKind::Resurrection => theme.status_error,
            };
            let used = 2 + display_width(&subject_trunc);
            let tail_budget = max_w.saturating_sub(used + 1);
            let badge_shown = truncate_end_graphemes(badge, tail_budget);
            let field_budget = tail_budget.saturating_sub(display_width(&badge_shown));
            let field_age = truncate_end_graphemes(
                &format!(" · {} · {age}", sanitize_terminal_text(&c.field_name)),
                field_budget,
            );
            lines.push(Line::from(vec![
                Span::raw(format!("{marker} ")),
                Span::styled(subject_trunc, theme.ink_primary),
                Span::raw(" "),
                Span::styled(badge_shown, badge_style),
                Span::styled(field_age, theme.ink_muted),
            ]));
        }
    }
    frame.render_widget(Paragraph::new(lines), inner);
}

pub(in crate::tui::hygiene_view) fn render_conflicts_detail(
    frame: &mut Frame<'_>,
    area: Rect,
    workflow: &HygieneViewWorkflow,
    data: &LibraryData,
    now: DateTime<Utc>,
    theme: Theme,
) {
    let focused = workflow.focus == HygieneFocus::Detail;
    let inner = render_pane_frame(frame, area, " CONFLICT DIFF ".to_string(), focused, theme);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let Some(conflict) = data
        .hygiene_summary
        .unresolved_conflicts
        .get(workflow.conflict_cursor)
    else {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                format!("{} No unresolved Sync Conflicts", glyphs::SYNCED),
                theme.status_synced,
            ))),
            inner,
        );
        return;
    };

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(4),
            Constraint::Length(2),
        ])
        .split(inner);

    let subject = sanitize_terminal_text(&conflict_subject(conflict, data));
    let badge = conflict_kind_badge(conflict.conflict_kind);
    let header_lines = vec![
        Line::from(vec![
            Span::styled(badge, theme.status_warning),
            Span::raw(" "),
            Span::styled(
                truncate_middle_graphemes(&subject, inner.width.saturating_sub(12) as usize),
                theme.ink_primary.add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(Span::styled(
            truncate_end_graphemes(
                &format!(
                    "Field: {} · Kind: {} · Seen {}",
                    sanitize_terminal_text(&conflict.field_name),
                    conflict.conflict_kind.as_str(),
                    format_relative_age(conflict.created_at, now),
                ),
                inner.width as usize,
            ),
            theme.ink_muted,
        )),
    ];
    frame.render_widget(Paragraph::new(header_lines), chunks[0]);

    let cols = if chunks[1].width >= 52 {
        Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
            .split(chunks[1])
    } else {
        Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
            .split(chunks[1])
    };

    render_conflict_side(
        frame,
        cols[0],
        &ConflictSideCtx {
            title: " Winning Value (Catalog) ",
            conflict,
            is_winner: true,
            data,
            now,
            theme,
        },
    );
    render_conflict_side(
        frame,
        cols[1],
        &ConflictSideCtx {
            title: " Overwritten Value ",
            conflict,
            is_winner: false,
            data,
            now,
            theme,
        },
    );

    let action_line = if conflict.conflict_kind == ConflictKind::Resurrection {
        Line::from(vec![
            Span::styled("[a] Accept Winner", theme.accent_soft),
            Span::raw("  "),
            Span::styled("(cannot revert — use Trash)", theme.ink_muted),
        ])
    } else if chunks[2].width < 52 {
        Line::from(vec![
            Span::styled("[a] Accept", theme.status_synced),
            Span::raw("  "),
            Span::styled("[r] Revert", theme.status_warning),
        ])
    } else {
        Line::from(vec![
            Span::styled("[a] Accept Winner", theme.status_synced),
            Span::raw("   "),
            Span::styled("[r] Revert to Overwritten Value", theme.status_warning),
        ])
    };
    let footer = vec![Line::default(), action_line];
    frame.render_widget(
        Paragraph::new(footer).wrap(ratatui::widgets::Wrap { trim: false }),
        chunks[2],
    );
}

struct ConflictSideCtx<'a> {
    title: &'a str,
    conflict: &'a SyncConflict,
    is_winner: bool,
    data: &'a LibraryData,
    now: DateTime<Utc>,
    theme: Theme,
}

fn render_conflict_side(frame: &mut Frame<'_>, area: Rect, ctx: &ConflictSideCtx<'_>) {
    let ConflictSideCtx {
        title,
        conflict,
        is_winner,
        data,
        now,
        theme,
    } = *ctx;
    let accent = if is_winner {
        theme.status_synced
    } else {
        theme.status_warning
    };
    let (border_type, quiet_border) = theme.pane_border(false);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(quiet_border)
        .padding(Padding::horizontal(1))
        .title(Line::from(Span::styled(title, accent)));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let (raw_val, edited_at, dev_id) = if is_winner {
        (
            conflict.winning_value.as_deref(),
            conflict.winning_edited_at,
            conflict.winning_device_id,
        )
    } else {
        (
            conflict.losing_value.as_deref(),
            conflict.losing_edited_at,
            conflict.losing_device_id,
        )
    };
    let val = sanitize_terminal_text(&format_conflict_value(&conflict.field_name, raw_val, data));
    let origin = format_origin_device(dev_id, data.device_id);
    let edited = edited_at
        .map(|ts| format_relative_age(ts, now))
        .unwrap_or_else(|| "—".to_string());
    let lines = vec![
        Line::from(Span::styled(val, theme.ink_primary)),
        Line::default(),
        Line::from(Span::styled(format!("Origin: {origin}"), theme.ink_muted)),
        Line::from(Span::styled(format!("Edited: {edited}"), theme.ink_muted)),
    ];
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}
