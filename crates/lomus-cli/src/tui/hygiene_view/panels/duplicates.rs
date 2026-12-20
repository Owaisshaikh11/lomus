use super::render_pane_frame;
use crate::tui::hygiene_view::format::{
    duplicate_reason_label, format_audio_spec, format_tag_completeness,
};
use crate::tui::hygiene_view::{HygieneFocus, HygieneViewWorkflow};
use crate::tui::state::LibraryData;
use crate::tui::sync_view::format_bytes_short;
use crate::tui::text::{
    display_width, sanitize_terminal_text, truncate_end_graphemes, truncate_middle_graphemes,
};
use crate::tui::theme::{Theme, glyphs};
use lomus_core::DuplicateTrackSummary;
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Padding, Paragraph, Wrap};

pub(in crate::tui::hygiene_view) fn render_duplicates_queue(
    frame: &mut Frame<'_>,
    area: Rect,
    workflow: &HygieneViewWorkflow,
    data: &LibraryData,
    theme: Theme,
) {
    let focused = workflow.focus == HygieneFocus::Queue;
    let groups = &data.hygiene_summary.duplicate_groups;
    let inner = render_pane_frame(
        frame,
        area,
        format!(" DUPLICATES ({}) ", groups.len()),
        focused,
        theme,
    );
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    if groups.is_empty() {
        let lines = vec![
            Line::default(),
            Line::from(Span::styled(
                format!("{} No near-duplicates detected", glyphs::SYNCED),
                theme.status_synced,
            )),
            Line::from(Span::styled(
                "No matching (Title, Artist) ±3s or filename stems found.",
                theme.ink_muted,
            )),
        ];
        frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
        return;
    }

    let max_w = inner.width as usize;
    let vis_rows = inner.height as usize;
    let scroll = workflow
        .dup_group_cursor
        .saturating_sub(vis_rows.saturating_sub(1));

    let mut lines = Vec::with_capacity(vis_rows);
    for (idx, g) in groups.iter().enumerate().skip(scroll).take(vis_rows) {
        let selected = idx == workflow.dup_group_cursor;
        let marker = if selected { glyphs::FOCUS } else { " " };
        let lead = g
            .tracks
            .first()
            .map(|t| sanitize_terminal_text(&t.canonical_filename))
            .unwrap_or_else(|| "Duplicate cluster".to_string());
        let reason = g
            .match_reasons
            .first()
            .map(|r| duplicate_reason_label(*r))
            .unwrap_or("Near match");
        let meta = format!(" [{} Tracks · {reason}]", g.tracks.len());
        let min_lead = max_w.min(12);
        let meta_trunc = truncate_end_graphemes(&meta, max_w.saturating_sub(min_lead + 2));
        let lead_trunc =
            truncate_middle_graphemes(&lead, max_w.saturating_sub(display_width(&meta_trunc) + 2));

        if selected {
            let line = format!("{marker} {lead_trunc}{meta_trunc}");
            lines.push(Line::from(Span::styled(
                truncate_end_graphemes(&line, max_w),
                theme.focused_row,
            )));
        } else {
            lines.push(Line::from(vec![
                Span::raw(format!("{marker} ")),
                Span::styled(lead_trunc, theme.ink_primary),
                Span::styled(meta_trunc, theme.ink_muted),
            ]));
        }
    }
    frame.render_widget(Paragraph::new(lines), inner);
}

pub(in crate::tui::hygiene_view) fn render_duplicates_detail(
    frame: &mut Frame<'_>,
    area: Rect,
    workflow: &HygieneViewWorkflow,
    data: &LibraryData,
    theme: Theme,
) {
    let focused = workflow.focus == HygieneFocus::Detail;
    let inner = render_pane_frame(
        frame,
        area,
        " DUPLICATE COMPARISON ".to_string(),
        focused,
        theme,
    );
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let Some(group) = data
        .hygiene_summary
        .duplicate_groups
        .get(workflow.dup_group_cursor)
    else {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                format!("{} No near-duplicates detected", glyphs::SYNCED),
                theme.status_synced,
            ))),
            inner,
        );
        return;
    };

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2),
            Constraint::Min(5),
            Constraint::Length(2),
        ])
        .split(inner);

    let reasons: Vec<&str> = group
        .match_reasons
        .iter()
        .map(|r| duplicate_reason_label(*r))
        .collect();
    let header = Line::from(vec![
        Span::styled(
            format!("{} Tracks matched on ", group.tracks.len()),
            theme.ink_secondary,
        ),
        Span::styled(reasons.join(", "), theme.status_warning),
    ]);
    frame.render_widget(Paragraph::new(header), chunks[0]);

    let keep_idx = workflow
        .dup_keep_cursor
        .min(group.tracks.len().saturating_sub(1));
    if group.tracks.len() >= 2 && chunks[1].width >= 56 {
        render_duplicates_side_by_side(frame, chunks[1], &group.tracks, keep_idx, focused, theme);
    } else {
        render_duplicates_stacked(frame, chunks[1], &group.tracks, keep_idx, focused, theme);
    }

    let footer_line = if chunks[2].width < 74 {
        Line::from(vec![
            Span::styled("[J/K] Keep", theme.accent_soft),
            Span::raw("  "),
            Span::styled("[c] Consolidate", theme.status_warning),
            Span::raw("  "),
            Span::styled("[n] Not Dup", theme.ink_secondary),
        ])
    } else {
        Line::from(vec![
            Span::styled("[J/K] Choose Keep", theme.accent_soft),
            Span::raw("  "),
            Span::styled("[c] Consolidate & Keep Selected", theme.status_warning),
            Span::raw("  "),
            Span::styled("[n] Not a Duplicate", theme.ink_secondary),
        ])
    };
    let footer = vec![Line::default(), footer_line];
    frame.render_widget(
        Paragraph::new(footer).wrap(ratatui::widgets::Wrap { trim: false }),
        chunks[2],
    );
}

fn render_duplicates_side_by_side(
    frame: &mut Frame<'_>,
    area: Rect,
    tracks: &[DuplicateTrackSummary],
    keep_idx: usize,
    focused: bool,
    theme: Theme,
) {
    let other_idx = if keep_idx == 0 { 1 } else { 0 };
    let extra_drops = tracks.len().saturating_sub(2);
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(area);

    render_duplicate_card(
        frame,
        cols[0],
        &tracks[keep_idx],
        true,
        focused,
        None,
        theme,
    );
    let extra_note = (extra_drops > 0)
        .then(|| format!("+{extra_drops} more Track(s) also dropped on Consolidate"));
    render_duplicate_card(
        frame,
        cols[1],
        &tracks[other_idx],
        false,
        focused,
        extra_note.as_deref(),
        theme,
    );
}

fn render_duplicate_card(
    frame: &mut Frame<'_>,
    area: Rect,
    tr: &DuplicateTrackSummary,
    is_keep: bool,
    focused: bool,
    extra_note: Option<&str>,
    theme: Theme,
) {
    let title = if is_keep { " [KEEP] " } else { " [DROP] " };
    let border_style = if is_keep {
        if focused {
            theme.accent
        } else {
            theme.status_synced
        }
    } else {
        theme.ink_muted
    };
    let (border_type, quiet_border) = theme.pane_border(false);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(quiet_border)
        .padding(Padding::horizontal(1))
        .title(Line::from(Span::styled(
            title,
            border_style.add_modifier(Modifier::BOLD),
        )));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let max_w = inner.width as usize;
    let name = sanitize_terminal_text(&tr.canonical_filename);
    let pl_names: Vec<String> = tr
        .playlist_memberships
        .iter()
        .map(|p| sanitize_terminal_text(&p.playlist_name))
        .collect();
    let pl_text = if pl_names.is_empty() {
        "0 Playlists".to_string()
    } else {
        format!("{} Playlists: {}", tr.playlist_count, pl_names.join(", "))
    };
    let mut lines = vec![
        Line::from(Span::styled(
            truncate_middle_graphemes(&name, max_w),
            if is_keep {
                theme.ink_primary.add_modifier(Modifier::BOLD)
            } else {
                theme.ink_primary
            },
        )),
        Line::default(),
        Line::from(Span::styled(
            format!("Codec: {}", tr.codec.to_ascii_uppercase()),
            theme.ink_secondary,
        )),
        Line::from(Span::styled(
            truncate_end_graphemes(&format_audio_spec(tr), max_w),
            theme.ink_secondary,
        )),
        Line::from(Span::styled(
            format!(
                "{} · {}",
                format_bytes_short(tr.byte_size),
                format_tag_completeness(tr)
            ),
            theme.ink_secondary,
        )),
        Line::from(Span::styled(
            truncate_end_graphemes(&pl_text, max_w),
            theme.ink_muted,
        )),
    ];
    if let Some(note) = extra_note {
        lines.push(Line::default());
        lines.push(Line::from(Span::styled(
            truncate_end_graphemes(note, max_w),
            theme.status_warning,
        )));
    }
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn render_duplicates_stacked(
    frame: &mut Frame<'_>,
    area: Rect,
    tracks: &[DuplicateTrackSummary],
    keep_idx: usize,
    focused: bool,
    theme: Theme,
) {
    let max_w = area.width as usize;
    let mut lines: Vec<Line<'_>> = Vec::new();
    for (i, tr) in tracks.iter().enumerate() {
        let is_keep = i == keep_idx;
        let marker = if is_keep { glyphs::FOCUS } else { " " };
        let tag = if is_keep { "[KEEP]" } else { "[DROP]" };
        let name = sanitize_terminal_text(&tr.canonical_filename);
        let head = format!(
            "{marker} {tag} {}",
            truncate_middle_graphemes(&name, max_w.saturating_sub(10))
        );
        let head_style = if is_keep {
            if focused {
                theme.focused_row
            } else {
                theme.status_synced.add_modifier(Modifier::BOLD)
            }
        } else {
            theme.ink_primary
        };
        lines.push(Line::from(Span::styled(head, head_style)));

        let codec = tr.codec.to_ascii_uppercase();
        let spec = format_audio_spec(tr);
        let size = format_bytes_short(tr.byte_size);
        let tags = format_tag_completeness(tr);
        lines.push(Line::from(Span::styled(
            truncate_end_graphemes(&format!("    {codec} · {spec} · {size} · {tags}"), max_w),
            theme.ink_secondary,
        )));

        let pl_names: Vec<String> = tr
            .playlist_memberships
            .iter()
            .map(|p| sanitize_terminal_text(&p.playlist_name))
            .collect();
        let pl_text = if pl_names.is_empty() {
            "0 Playlists".to_string()
        } else {
            format!("{} Playlists: {}", tr.playlist_count, pl_names.join(", "))
        };
        lines.push(Line::from(Span::styled(
            truncate_end_graphemes(&format!("    {pl_text}"), max_w),
            theme.ink_muted,
        )));
        lines.push(Line::default());
    }
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), area);
}
