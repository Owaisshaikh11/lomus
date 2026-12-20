use super::{TrackInspectorRow, has_case_collision, track_inspector_rows};
use crate::tui::library::render::{RenderEnv, format_bytes, format_duration_ms};
use crate::tui::state::{
    InputMode, LibraryData, Notice, NoticeSeverity, PlaylistFilterItem, TrackEditField,
    TrackFieldEditState, TrackRow, preview_canonical_filename_sanitization,
};
use crate::tui::text::{display_width, truncate_end_graphemes, truncate_middle_graphemes};
use crate::tui::theme::{Theme, glyphs};
use lomus_core::MAX_CANONICAL_FILENAME_BYTES;
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Padding, Paragraph, Wrap};

/// Formats a numeric 1–5 Rating as monochrome-safe stars plus numeric count (`★★★★☆ (4/5)`).
pub fn format_rating_display(raw: Option<&str>) -> String {
    match raw.and_then(|s| s.trim().parse::<u8>().ok()) {
        Some(n @ 1..=5) => {
            let filled = "★".repeat(n as usize);
            let empty = "☆".repeat(5 - n as usize);
            format!("{filled}{empty} ({n}/5)")
        }
        Some(other) => other.to_string(),
        None => "—".to_string(),
    }
}

/// Formats Cover Art strictly as `[WxH · MIME · bytes]` (or `[No Cover Art]`) with zero image protocols.
pub fn format_cover_art_spec(track: &TrackRow) -> String {
    match &track.cover_art {
        Some(art) => {
            let size = format_bytes(art.byte_size);
            match art.dimensions {
                Some((w, h)) => format!("[{w}x{h} · {} · {size}]", art.mime_type),
                None => format!("[{} · {size}]", art.mime_type),
            }
        }
        None => "[No Cover Art]".to_string(),
    }
}

/// Renders the grouped single-Track Inspector/Editor with scrolling around the focused row.
pub(in crate::tui::library) fn render_single_track_inspector(
    frame: &mut Frame<'_>,
    area: Rect,
    env: &RenderEnv<'_>,
    track_opt: Option<&TrackRow>,
    is_focused: bool,
) {
    let (border_type, border_style) = env.theme.pane_border(is_focused);
    let title = if env.workflow.cover_art_busy {
        format!(" TRACK INSPECTOR · {} Updating art… ", glyphs::SYNCING)
    } else {
        " TRACK INSPECTOR ".to_string()
    };
    let title_style = if is_focused {
        env.theme.accent
    } else {
        env.theme.ink_secondary
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .padding(Padding::horizontal(1))
        .title(Line::from(Span::styled(title, title_style)));

    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height < 3 || inner.width < 12 {
        return;
    }

    let (body_area, footer_area) = match env.workflow.inspector_footer.as_ref() {
        Some(_) if inner.height >= 4 => {
            let chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Min(2), Constraint::Length(1)])
                .split(inner);
            (chunks[0], Some(chunks[1]))
        }
        _ => (inner, None),
    };

    if let (Some(f_area), Some(footer)) = (footer_area, env.workflow.inspector_footer.as_ref()) {
        render_inspector_footer(frame, f_area, footer, env.theme);
    }

    let Some(tr) = track_opt else {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "Select a Track to inspect memberships and metadata.",
                env.theme.ink_muted,
            )))
            .wrap(Wrap { trim: false }),
            body_area,
        );
        return;
    };

    let budget = body_area.width as usize;
    let active_edit = match env.mode {
        InputMode::EditTrackField(edit) if edit.track_id == tr.track.track_id => Some(edit),
        _ => None,
    };
    let rows = track_inspector_rows(env.data);
    let focused_cursor = env.workflow.inspector_playlist_cursor;
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut focus_range: (usize, usize) = (0, 0);
    let mut row_idx = 0usize;

    // Group 1: PLAYLIST MEMBERSHIPS
    lines.push(group_header(
        "PLAYLIST MEMBERSHIPS",
        if is_focused {
            "Enter/Space toggle"
        } else {
            "Tab to edit"
        },
        budget,
        env.theme,
    ));
    let mut saw_playlist = false;
    for row in &rows {
        if let TrackInspectorRow::Playlist(pid) = *row {
            saw_playlist = true;
            let name = env
                .data
                .playlists
                .iter()
                .find_map(|item| match item {
                    PlaylistFilterItem::Playlist { playlist, .. }
                        if playlist.playlist_id == pid =>
                    {
                        Some(playlist.name.as_str())
                    }
                    _ => None,
                })
                .unwrap_or("Playlist");
            let checked = tr.playlist_ids.contains(&pid);
            let focused_row = is_focused && focused_cursor == row_idx;
            let prefix = if focused_row {
                format!("{} ", glyphs::FOCUS)
            } else {
                "  ".to_string()
            };
            let box_str = if checked {
                glyphs::CHECK_ON
            } else {
                glyphs::CHECK_OFF
            };
            let row_line = Line::from(vec![
                Span::styled(prefix, env.theme.accent),
                Span::styled(
                    format!("{box_str} "),
                    if checked {
                        env.theme.accent_soft
                    } else {
                        env.theme.ink_muted
                    },
                ),
                Span::styled(
                    truncate_end_graphemes(name, budget.saturating_sub(7)),
                    env.theme.ink_primary,
                ),
            ]);
            if focused_row {
                focus_range = (lines.len(), lines.len());
            }
            lines.push(if focused_row {
                row_line.style(env.theme.focused_row)
            } else {
                row_line
            });
            row_idx += 1;
        }
    }
    if !saw_playlist {
        lines.push(Line::from(Span::styled(
            "  (No Playlists)",
            env.theme.ink_muted,
        )));
    }
    lines.push(Line::default());

    // Group 2: CATALOG FIELDS
    lines.push(group_header(
        "CATALOG FIELDS",
        "Catalog-only",
        budget,
        env.theme,
    ));
    for field in [TrackEditField::Rating, TrackEditField::Notes] {
        let focused_row = is_focused && focused_cursor == row_idx;
        let is_editing = active_edit.is_some_and(|e| e.field == field);
        let start = lines.len();
        let display_val = if field.is_rating() {
            format_rating_display(tr.tag("rating"))
        } else {
            truncate_end_graphemes(tr.tag("notes").unwrap_or("—"), budget.saturating_sub(13))
        };
        push_editable_field_lines(
            &mut lines,
            EditableFieldView {
                data: env.data,
                field,
                display_val: &display_val,
                focused_row,
                active_edit: if is_editing { active_edit } else { None },
                budget,
                theme: env.theme,
            },
        );
        if focused_row || is_editing {
            focus_range = (start, lines.len().saturating_sub(1));
        }
        row_idx += 1;
    }
    let date_added = tr.track.date_added.format("%Y-%m-%d").to_string();
    push_readonly_kv_line(&mut lines, "Added", &date_added, budget, env.theme);
    lines.push(Line::default());

    // Group 3: EMBEDDED TAGS
    lines.push(group_header(
        "EMBEDDED TAGS",
        "Audio file",
        budget,
        env.theme,
    ));
    for field in [
        TrackEditField::Title,
        TrackEditField::Artist,
        TrackEditField::Album,
        TrackEditField::Genre,
        TrackEditField::Year,
        TrackEditField::CanonicalFilename,
    ] {
        let focused_row = is_focused && focused_cursor == row_idx;
        let is_editing = active_edit.is_some_and(|e| e.field == field);
        let start = lines.len();
        let val_budget = budget.saturating_sub(13);
        let display_val = if field.is_filename() {
            truncate_middle_graphemes(&tr.track.canonical_filename, val_budget)
        } else {
            truncate_end_graphemes(tr.tag(field.key()).unwrap_or("—"), val_budget)
        };
        push_editable_field_lines(
            &mut lines,
            EditableFieldView {
                data: env.data,
                field,
                display_val: &display_val,
                focused_row,
                active_edit: if is_editing { active_edit } else { None },
                budget,
                theme: env.theme,
            },
        );
        if focused_row || is_editing {
            focus_range = (start, lines.len().saturating_sub(1));
        }
        row_idx += 1;
    }
    let sample_rate = tr
        .track
        .sample_rate_hz
        .map(|hz| format!("{hz} Hz"))
        .unwrap_or_else(|| "—".to_string());
    let audio_meta = format!(
        "{} · {} · {} · {}",
        tr.track.codec.to_uppercase(),
        sample_rate,
        format_duration_ms(tr.track.duration_ms),
        format_bytes(tr.track.byte_size)
    );
    push_readonly_kv_line(&mut lines, "Audio", &audio_meta, budget, env.theme);
    lines.push(Line::default());

    // Group 4: COVER ART & HANDOFFS
    lines.push(group_header(
        "COVER ART & HANDOFFS",
        "o player · f folder",
        budget,
        env.theme,
    ));
    let spec = format_cover_art_spec(tr);
    push_readonly_kv_line(&mut lines, "Cover", &spec, budget, env.theme);
    push_readonly_kv_line(
        &mut lines,
        "Files",
        &format!("{} local file(s)", tr.local_paths.len()),
        budget,
        env.theme,
    );

    for (label, row_pos) in [
        ("[Replace Cover Art]", row_idx),
        ("[Open in External Player]", row_idx + 1),
        ("[Show in Folder]", row_idx + 2),
    ] {
        let focused_row = is_focused && focused_cursor == row_pos;
        let prefix = if focused_row {
            format!("{} ", glyphs::FOCUS)
        } else {
            "  ".to_string()
        };
        let line = Line::from(vec![
            Span::styled(prefix, env.theme.accent),
            Span::styled(
                truncate_end_graphemes(label, budget.saturating_sub(3)),
                if focused_row {
                    env.theme.accent
                } else {
                    env.theme.accent_soft
                },
            ),
        ]);
        if focused_row {
            focus_range = (lines.len(), lines.len());
        }
        lines.push(if focused_row {
            line.style(env.theme.focused_row)
        } else {
            line
        });
    }

    let visible_h = body_area.height as usize;
    let mut scroll = 0usize;
    if is_focused && lines.len() > visible_h {
        let (focus_start, focus_end) = focus_range;
        if focus_end >= visible_h {
            scroll = focus_end + 1 - visible_h;
        }
        if focus_start < scroll {
            scroll = focus_start;
        }
        scroll = scroll.min(lines.len().saturating_sub(visible_h));
    }

    frame.render_widget(
        Paragraph::new(lines)
            .scroll((scroll as u16, 0))
            .wrap(Wrap { trim: false }),
        body_area,
    );
}

fn render_inspector_footer(frame: &mut Frame<'_>, area: Rect, notice: &Notice, theme: Theme) {
    let (glyph, style) = match notice.severity {
        NoticeSeverity::Error => (glyphs::ERR, theme.status_error),
        NoticeSeverity::Warning => (glyphs::WARN, theme.status_warning),
        NoticeSeverity::Info => (glyphs::SYNCED, theme.info),
    };
    let text = truncate_end_graphemes(&notice.text, area.width.saturating_sub(2) as usize);
    let line = Line::from(vec![
        Span::styled(format!("{glyph} "), style),
        Span::styled(text, style),
    ]);
    frame.render_widget(Paragraph::new(line), area);
}

fn group_header(title: &str, hint: &str, budget: usize, theme: Theme) -> Line<'static> {
    let base = format!("── {title} ");
    let base_width = display_width(&base);
    let hint_text = format!(" ({hint})");
    let hint_width = display_width(&hint_text);
    if budget > base_width + hint_width + 2 {
        let rule_len = budget - base_width - hint_width;
        Line::from(vec![
            Span::styled(base, theme.accent_soft),
            Span::styled("─".repeat(rule_len), theme.ink_muted),
            Span::styled(hint_text, theme.ink_muted),
        ])
    } else {
        Line::from(Span::styled(
            truncate_end_graphemes(&format!("── {title}"), budget),
            theme.accent_soft,
        ))
    }
}

fn push_readonly_kv_line(
    lines: &mut Vec<Line<'static>>,
    key: &str,
    value: &str,
    budget: usize,
    theme: Theme,
) {
    lines.push(Line::from(vec![
        Span::styled(format!("  {key:<8} "), theme.ink_secondary),
        Span::styled(
            truncate_end_graphemes(value, budget.saturating_sub(11)),
            theme.ink_muted,
        ),
    ]));
}

struct EditableFieldView<'a> {
    data: &'a LibraryData,
    field: TrackEditField,
    display_val: &'a str,
    focused_row: bool,
    active_edit: Option<&'a TrackFieldEditState>,
    budget: usize,
    theme: Theme,
}

fn push_editable_field_lines(lines: &mut Vec<Line<'static>>, view: EditableFieldView<'_>) {
    let EditableFieldView {
        data,
        field,
        display_val,
        focused_row,
        active_edit,
        budget,
        theme,
    } = view;
    let prefix = if focused_row || active_edit.is_some() {
        format!("{} ", glyphs::FOCUS)
    } else {
        "  ".to_string()
    };

    if let Some(edit) = active_edit {
        let edit_value = if field.is_rating() {
            let v = edit.input.value.trim();
            if v.is_empty() {
                "Clear (0) · 1–5 · ←/→".to_string()
            } else {
                format!("{} · ←/→ · 0 clear", format_rating_display(Some(v)))
            }
        } else {
            format!("{}▏", edit.input.value)
        };
        lines.push(
            Line::from(vec![
                Span::styled(prefix, theme.accent),
                Span::styled(format!("{:<8} ", field.label()), theme.accent_soft),
                Span::styled(
                    truncate_end_graphemes(&edit_value, budget.saturating_sub(12)),
                    theme.ink_primary,
                ),
            ])
            .style(theme.focused_row),
        );

        if field.is_filename() {
            let (clean, bytes, changed) =
                preview_canonical_filename_sanitization(&edit.input.value);
            if !clean.is_empty() {
                if changed {
                    lines.push(Line::from(Span::styled(
                        truncate_end_graphemes(&format!("  {} → {clean}", glyphs::WARN), budget),
                        theme.status_warning,
                    )));
                    lines.push(Line::from(Span::styled(
                        truncate_end_graphemes(
                            &format!(
                                "  {} {bytes}/{MAX_CANONICAL_FILENAME_BYTES}B · sanitized",
                                glyphs::WARN
                            ),
                            budget,
                        ),
                        theme.status_warning,
                    )));
                } else if bytes > 160 {
                    lines.push(Line::from(Span::styled(
                        truncate_end_graphemes(
                            &format!(
                                "  {} {bytes}/{MAX_CANONICAL_FILENAME_BYTES}B UTF-8 NFC",
                                glyphs::WARN
                            ),
                            budget,
                        ),
                        theme.status_warning,
                    )));
                } else {
                    lines.push(Line::from(Span::styled(
                        truncate_end_graphemes(
                            &format!("  {bytes}/{MAX_CANONICAL_FILENAME_BYTES}B UTF-8 NFC"),
                            budget,
                        ),
                        theme.ink_muted,
                    )));
                }

                if has_case_collision(data, edit.track_id, &clean) {
                    lines.push(Line::from(Span::styled(
                        truncate_end_graphemes(
                            &format!("  {} case collision · will disambiguate", glyphs::WARN),
                            budget,
                        ),
                        theme.status_warning,
                    )));
                }
            }
        }

        if let Some(err) = &edit.error {
            lines.push(Line::from(Span::styled(
                truncate_end_graphemes(&format!("  {} {err}", glyphs::ERR), budget),
                theme.status_error,
            )));
        }
        return;
    }

    let line = Line::from(vec![
        Span::styled(prefix, theme.accent),
        Span::styled(format!("{:<8} ", field.label()), theme.ink_secondary),
        Span::styled(display_val.to_string(), theme.ink_primary),
    ]);
    lines.push(if focused_row {
        line.style(theme.focused_row)
    } else {
        line
    });
}
