use super::render_pane_frame;
use crate::tui::hygiene_view::format::{missing_field_label, ordered_missing_tag_tracks};
use crate::tui::hygiene_view::{HygieneFocus, HygieneViewWorkflow};
use crate::tui::state::LibraryData;
use crate::tui::text::{
    display_width, sanitize_terminal_text, truncate_end_graphemes, truncate_middle_graphemes,
};
use crate::tui::theme::{Theme, glyphs};
use lomus_core::MissingTagField;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};

pub(in crate::tui::hygiene_view) fn render_missing_tags_queue(
    frame: &mut Frame<'_>,
    area: Rect,
    workflow: &HygieneViewWorkflow,
    data: &LibraryData,
    theme: Theme,
) {
    let focused = workflow.focus == HygieneFocus::Queue;
    let audit = &data.hygiene_summary.missing_tags;
    let total = audit.missing_core_tags.len() + audit.incomplete_metadata.len();
    let inner = render_pane_frame(
        frame,
        area,
        format!(" MISSING TAGS ({total}) "),
        focused,
        theme,
    );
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
            truncate_end_graphemes(
                &format!(
                    "{} MISSING CORE TAGS ({})",
                    glyphs::WARN,
                    audit.missing_core_tags.len()
                ),
                max_w,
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
            truncate_end_graphemes(
                &format!(
                    "{} INCOMPLETE METADATA ({})",
                    glyphs::LOCAL_ONLY,
                    audit.incomplete_metadata.len()
                ),
                max_w,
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
    let min_name = max_w.min(12);
    let suffix_trunc = truncate_end_graphemes(&suffix, max_w.saturating_sub(min_name + 2));
    let name = sanitize_terminal_text(filename);
    let name_trunc = truncate_middle_graphemes(
        &name,
        max_w.saturating_sub(display_width(&suffix_trunc) + 2),
    );

    if selected {
        let line = format!("{marker} {name_trunc}{suffix_trunc}");
        Line::from(Span::styled(
            truncate_end_graphemes(&line, max_w),
            theme.focused_row,
        ))
    } else {
        Line::from(vec![
            Span::raw(format!("{marker} ")),
            Span::styled(name_trunc, theme.ink_primary),
            Span::styled(suffix_trunc, theme.ink_muted),
        ])
    }
}

pub(in crate::tui::hygiene_view) fn render_missing_tags_detail(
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
        " TAG AUDIT DETAIL ".to_string(),
        focused,
        theme,
    );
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
        (MissingTagField::Title, item.title.as_deref(), true),
        (MissingTagField::Artist, item.artist.as_deref(), true),
        (MissingTagField::Album, item.album.as_deref(), false),
        (MissingTagField::Genre, item.genre.as_deref(), false),
        (MissingTagField::Year, item.year.as_deref(), false),
        (
            MissingTagField::CoverArt,
            item.cover_art_hash.as_deref(),
            false,
        ),
    ];

    for (field, value, is_core) in fields {
        let label = missing_field_label(field);
        let present = value.is_some_and(|v| !v.trim().is_empty());
        let (glyph, style, text) = if present {
            let shown = if field == MissingTagField::CoverArt {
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
        "[Enter] Open in Library Track editor (first missing field)",
        theme.accent_soft,
    )));
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}
