use super::{
    HygieneFocus, HygieneViewWorkflow, conflict_kind_badge, conflict_subject,
    duplicate_reason_label, format_audio_spec, format_conflict_value, format_tag_completeness,
    missing_field_label, ordered_missing_tag_tracks,
};
use crate::tui::state::{HygieneTab, LibraryData};
use crate::tui::sync_view::{format_bytes_short, format_relative_age};
use crate::tui::text::{
    display_width, sanitize_terminal_text, truncate_end_graphemes, truncate_middle_graphemes,
};
use crate::tui::theme::{Theme, glyphs};
use chrono::{DateTime, Utc};
use lomus_core::{ConflictKind, MissingTagField, SyncConflict};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Padding, Paragraph, Wrap};

pub(super) fn render_conflicts_queue(
    frame: &mut Frame<'_>,
    area: Rect,
    workflow: &HygieneViewWorkflow,
    data: &LibraryData,
    now: DateTime<Utc>,
    theme: Theme,
) {
    let focused = workflow.focus == HygieneFocus::Queue;
    let conflicts = &data.hygiene_summary.unresolved_conflicts;
    let (border_type, border_style) = theme.pane_border(focused);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .padding(Padding::horizontal(1))
        .title(Line::from(Span::styled(
            format!(" CONFLICTS ({}) ", conflicts.len()),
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
        let subject_budget = max_w.saturating_sub(display_width(&meta) + 2);
        let subject_trunc = truncate_middle_graphemes(&subject, subject_budget);

        if selected {
            let line = format!("{marker} {subject_trunc}{meta}");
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
            lines.push(Line::from(vec![
                Span::raw(format!("{marker} ")),
                Span::styled(subject_trunc, theme.ink_primary),
                Span::raw(" "),
                Span::styled(badge, badge_style),
                Span::styled(
                    format!(" · {} · {age}", sanitize_terminal_text(&c.field_name)),
                    theme.ink_muted,
                ),
            ]));
        }
    }
    frame.render_widget(Paragraph::new(lines), inner);
}

pub(super) fn render_conflicts_detail(
    frame: &mut Frame<'_>,
    area: Rect,
    workflow: &HygieneViewWorkflow,
    data: &LibraryData,
    now: DateTime<Utc>,
    theme: Theme,
) {
    let focused = workflow.focus == HygieneFocus::Detail;
    let (border_type, border_style) = theme.pane_border(focused);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .padding(Padding::horizontal(1))
        .title(Line::from(Span::styled(
            " CONFLICT DIFF ",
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
            format!(
                "Field: {} · Kind: {} · Seen {}",
                sanitize_terminal_text(&conflict.field_name),
                conflict.conflict_kind.as_str(),
                format_relative_age(conflict.created_at, now),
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
            Span::raw("   "),
            Span::styled("(Resurrection cannot revert — use Trash)", theme.ink_muted),
        ])
    } else {
        Line::from(vec![
            Span::styled("[a] Accept Winner", theme.status_synced),
            Span::raw("   "),
            Span::styled("[r] Revert to Overwritten Value", theme.status_warning),
        ])
    };
    let footer = vec![Line::default(), action_line];
    frame.render_widget(Paragraph::new(footer), chunks[2]);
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
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(ratatui::widgets::BorderType::Rounded)
        .border_style(theme.pane_border(false).1)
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
    let dev_short = dev_id
        .map(|d| {
            let s = d.to_string();
            format!("device {}", &s[..8])
        })
        .unwrap_or_else(|| "unknown device".to_string());
    let edited = edited_at
        .map(|ts| format_relative_age(ts, now))
        .unwrap_or_else(|| "—".to_string());
    let lines = vec![
        Line::from(Span::styled(val, theme.ink_primary)),
        Line::default(),
        Line::from(Span::styled(
            format!("Origin: {dev_short}"),
            theme.ink_muted,
        )),
        Line::from(Span::styled(format!("Edited: {edited}"), theme.ink_muted)),
    ];
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

pub(super) fn render_duplicates_queue(
    frame: &mut Frame<'_>,
    area: Rect,
    workflow: &HygieneViewWorkflow,
    data: &LibraryData,
    theme: Theme,
) {
    let focused = workflow.focus == HygieneFocus::Queue;
    let groups = &data.hygiene_summary.duplicate_groups;
    let (border_type, border_style) = theme.pane_border(focused);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .padding(Padding::horizontal(1))
        .title(Line::from(Span::styled(
            format!(" DUPLICATES ({}) ", groups.len()),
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
        let meta = format!(" [{} files · {reason}]", g.tracks.len());
        let lead_trunc =
            truncate_middle_graphemes(&lead, max_w.saturating_sub(display_width(&meta) + 2));

        if selected {
            let line = format!("{marker} {lead_trunc}{meta}");
            lines.push(Line::from(Span::styled(
                truncate_end_graphemes(&line, max_w),
                theme.focused_row,
            )));
        } else {
            lines.push(Line::from(vec![
                Span::raw(format!("{marker} ")),
                Span::styled(lead_trunc, theme.ink_primary),
                Span::styled(meta, theme.ink_muted),
            ]));
        }
    }
    frame.render_widget(Paragraph::new(lines), inner);
}

pub(super) fn render_duplicates_detail(
    frame: &mut Frame<'_>,
    area: Rect,
    workflow: &HygieneViewWorkflow,
    data: &LibraryData,
    theme: Theme,
) {
    let focused = workflow.focus == HygieneFocus::Detail;
    let (border_type, border_style) = theme.pane_border(focused);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .padding(Padding::horizontal(1))
        .title(Line::from(Span::styled(
            " DUPLICATE COMPARISON ",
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
            Constraint::Min(4),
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

    let max_w = chunks[1].width as usize;
    let mut lines: Vec<Line<'_>> = Vec::new();
    for (i, tr) in group.tracks.iter().enumerate() {
        let is_keep = i == workflow.dup_keep_cursor;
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
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), chunks[1]);

    let footer = vec![
        Line::default(),
        Line::from(vec![
            Span::styled("[J/K] Choose Keep", theme.accent_soft),
            Span::raw("  "),
            Span::styled("[c] Consolidate & Keep Selected", theme.status_warning),
            Span::raw("  "),
            Span::styled("[n] Not a Duplicate", theme.ink_secondary),
        ]),
    ];
    frame.render_widget(Paragraph::new(footer), chunks[2]);
}

pub(super) fn render_missing_tags_queue(
    frame: &mut Frame<'_>,
    area: Rect,
    workflow: &HygieneViewWorkflow,
    data: &LibraryData,
    theme: Theme,
) {
    let focused = workflow.focus == HygieneFocus::Queue;
    let audit = &data.hygiene_summary.missing_tags;
    let total = audit.missing_core_tags.len() + audit.incomplete_metadata.len();
    let (border_type, border_style) = theme.pane_border(focused);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .padding(Padding::horizontal(1))
        .title(Line::from(Span::styled(
            format!(" MISSING TAGS ({total}) "),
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

    if total == 0 {
        let lines = vec![
            Line::default(),
            Line::from(Span::styled(
                format!(
                    "{} All Tracks have core and extended metadata",
                    glyphs::SYNCED
                ),
                theme.status_synced,
            )),
            Line::from(Span::styled(
                "Title, Artist, Album, Genre, Year, and Cover Art are populated.",
                theme.ink_muted,
            )),
        ];
        frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
        return;
    }

    let max_w = inner.width as usize;
    let mut rows: Vec<Line<'_>> = Vec::new();
    let mut cursor_line_idx = 0usize;

    if !audit.missing_core_tags.is_empty() {
        rows.push(Line::from(Span::styled(
            format!(
                "{} MISSING CORE TAGS ({})",
                glyphs::WARN,
                audit.missing_core_tags.len()
            ),
            theme.status_error.add_modifier(Modifier::BOLD),
        )));
        for (i, tr) in audit.missing_core_tags.iter().enumerate() {
            let selected = i == workflow.missing_cursor;
            if selected {
                cursor_line_idx = rows.len();
            }
            rows.push(render_missing_row(
                tr.canonical_filename.as_str(),
                &tr.missing_core_fields,
                selected,
                max_w,
                theme,
            ));
        }
    }

    if !audit.incomplete_metadata.is_empty() {
        if !rows.is_empty() {
            rows.push(Line::default());
        }
        rows.push(Line::from(Span::styled(
            format!(
                "{} INCOMPLETE METADATA ({})",
                glyphs::LOCAL_ONLY,
                audit.incomplete_metadata.len()
            ),
            theme.status_warning.add_modifier(Modifier::BOLD),
        )));
        for (offset, tr) in audit.incomplete_metadata.iter().enumerate() {
            let global_idx = audit.missing_core_tags.len() + offset;
            let selected = global_idx == workflow.missing_cursor;
            if selected {
                cursor_line_idx = rows.len();
            }
            rows.push(render_missing_row(
                tr.canonical_filename.as_str(),
                &tr.missing_metadata_fields,
                selected,
                max_w,
                theme,
            ));
        }
    }

    let vis_rows = inner.height as usize;
    let scroll = cursor_line_idx.saturating_sub(vis_rows.saturating_sub(1));
    let visible: Vec<Line<'_>> = rows.into_iter().skip(scroll).take(vis_rows).collect();
    frame.render_widget(Paragraph::new(visible), inner);
}

fn render_missing_row(
    filename: &str,
    fields: &[MissingTagField],
    selected: bool,
    max_w: usize,
    theme: Theme,
) -> Line<'static> {
    let marker = if selected { glyphs::FOCUS } else { " " };
    let missing_list: Vec<&str> = fields.iter().map(|f| missing_field_label(*f)).collect();
    let suffix = format!(" [{}]", missing_list.join(", "));
    let name = sanitize_terminal_text(filename);
    let name_trunc =
        truncate_middle_graphemes(&name, max_w.saturating_sub(display_width(&suffix) + 2));

    if selected {
        let line = format!("{marker} {name_trunc}{suffix}");
        Line::from(Span::styled(
            truncate_end_graphemes(&line, max_w),
            theme.focused_row,
        ))
    } else {
        Line::from(vec![
            Span::raw(format!("{marker} ")),
            Span::styled(name_trunc, theme.ink_primary),
            Span::styled(suffix, theme.ink_muted),
        ])
    }
}

pub(super) fn render_missing_tags_detail(
    frame: &mut Frame<'_>,
    area: Rect,
    workflow: &HygieneViewWorkflow,
    data: &LibraryData,
    theme: Theme,
) {
    let focused = workflow.focus == HygieneFocus::Detail;
    let (border_type, border_style) = theme.pane_border(focused);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .padding(Padding::horizontal(1))
        .title(Line::from(Span::styled(
            " TAG AUDIT DETAIL ",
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

    let ordered = ordered_missing_tag_tracks(data);
    let Some(item) = ordered.get(workflow.missing_cursor) else {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                format!(
                    "{} All Tracks have core and extended metadata",
                    glyphs::SYNCED
                ),
                theme.status_synced,
            ))),
            inner,
        );
        return;
    };

    let max_w = inner.width as usize;
    let mut lines = vec![
        Line::from(Span::styled(
            truncate_middle_graphemes(&sanitize_terminal_text(&item.canonical_filename), max_w),
            theme.ink_primary.add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(
            format!("Codec: {}", item.codec.to_ascii_uppercase()),
            theme.ink_muted,
        )),
        Line::default(),
    ];

    let fields = [
        ("Title", item.title.as_deref(), true),
        ("Artist", item.artist.as_deref(), true),
        ("Album", item.album.as_deref(), false),
        ("Genre", item.genre.as_deref(), false),
        ("Year", item.year.as_deref(), false),
        ("Cover Art", item.cover_art_hash.as_deref(), false),
    ];

    for (label, value, is_core) in fields {
        let present = value.is_some_and(|v| !v.trim().is_empty());
        let (glyph, style, text) = if present {
            let shown = if label == "Cover Art" {
                "embedded".to_string()
            } else {
                sanitize_terminal_text(value.unwrap_or(""))
            };
            (glyphs::SYNCED, theme.status_synced, shown)
        } else if is_core {
            (
                glyphs::WARN,
                theme.status_error,
                "missing (core)".to_string(),
            )
        } else {
            (
                glyphs::LOCAL_ONLY,
                theme.status_warning,
                "missing".to_string(),
            )
        };
        lines.push(Line::from(vec![
            Span::styled(format!("{glyph} {label:<10}"), style),
            Span::styled(
                truncate_end_graphemes(&text, max_w.saturating_sub(14)),
                if present { theme.ink_primary } else { style },
            ),
        ]));
    }

    lines.push(Line::default());
    let pl_names: Vec<String> = item
        .playlist_memberships
        .iter()
        .map(|p| sanitize_terminal_text(&p.playlist_name))
        .collect();
    let pl_line = if pl_names.is_empty() {
        "Playlists: (none)".to_string()
    } else {
        format!("Playlists: {}", pl_names.join(", "))
    };
    lines.push(Line::from(Span::styled(
        truncate_end_graphemes(&pl_line, max_w),
        theme.ink_muted,
    )));
    lines.push(Line::default());
    lines.push(Line::from(Span::styled(
        "[Enter] Open in View 1 Track editor (first missing field)",
        theme.accent_soft,
    )));
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

pub(super) fn tab_count(tab: HygieneTab, data: &LibraryData) -> usize {
    let h = &data.hygiene_summary;
    match tab {
        HygieneTab::Conflicts => h.unresolved_conflicts.len(),
        HygieneTab::Duplicates => h.duplicate_groups.len(),
        HygieneTab::MissingTags => {
            h.missing_tags.missing_core_tags.len() + h.missing_tags.incomplete_metadata.len()
        }
        HygieneTab::Trash => h.trash_entries.len(),
    }
}
