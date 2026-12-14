use super::batch::{BatchRenderCtx, render_batch_editor};
use super::help::centered_rect;
use super::state::{
    BatchEditorState, Breakpoint, InputMode, LibraryData, LibraryPane, ModalKind,
    PlaylistFilterItem, TrackRow, preview_playlist_sanitization,
};
use super::text::{display_width, truncate_end_graphemes, truncate_middle_graphemes};
use super::theme::{Theme, glyphs};
use lomus_core::MAX_PLAYLIST_NAME_BYTES;
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, Borders, Clear, List, ListItem, ListState, Padding, Paragraph, Wrap,
};
use std::collections::HashSet;
use uuid::Uuid;

/// View model inputs passed into the pure View 1 renderer.
pub struct LibraryRenderCtx<'a> {
    pub data: &'a LibraryData,
    pub breakpoint: Breakpoint,
    pub focus: LibraryPane,
    pub mode: &'a InputMode,
    pub playlist_cursor: usize,
    pub filtered_track_indices: &'a [usize],
    pub track_cursor: usize,
    pub filter_query: &'a str,
    pub selected_track_ids: &'a HashSet<Uuid>,
    pub inspector_playlist_cursor: usize,
    pub batch_editor: &'a BatchEditorState,
    pub batch_panel_active: bool,
    pub theme: Theme,
}

impl LibraryRenderCtx<'_> {
    pub fn is_batch_mode(&self) -> bool {
        self.batch_panel_active && !self.selected_track_ids.is_empty()
    }

    pub fn selected_tracks(&self) -> Vec<&TrackRow> {
        self.data
            .tracks
            .iter()
            .filter(|tr| self.selected_track_ids.contains(&tr.track.track_id))
            .collect()
    }
}

/// Renders View 1 (Library Browser) across `Wide`, `Medium`, and `Narrow` breakpoints.
pub fn render_library_view(frame: &mut Frame<'_>, area: Rect, ctx: &LibraryRenderCtx<'_>) {
    match ctx.breakpoint {
        Breakpoint::Wide => {
            let panes = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([
                    Constraint::Length(26),
                    Constraint::Min(44),
                    Constraint::Length(38),
                ])
                .split(area);
            render_playlists_pane(frame, panes[0], ctx);
            render_tracks_pane(frame, panes[1], ctx, false);
            render_right_morphing_pane(frame, panes[2], ctx);
        }
        Breakpoint::Medium => {
            let panes = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Length(24), Constraint::Min(40)])
                .split(area);
            render_playlists_pane(frame, panes[0], ctx);
            render_tracks_pane(frame, panes[1], ctx, false);
        }
        Breakpoint::Narrow => {
            let rows = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Length(1), Constraint::Min(3)])
                .split(area);
            render_narrow_breadcrumb(frame, rows[0], ctx);
            match ctx.focus {
                LibraryPane::Playlists => render_playlists_pane(frame, rows[1], ctx),
                LibraryPane::Tracks => render_tracks_pane(frame, rows[1], ctx, true),
                LibraryPane::Inspector => render_right_morphing_pane(frame, rows[1], ctx),
            }
        }
        Breakpoint::TooSmall => {}
    }

    match ctx.mode {
        InputMode::ModalOverlay(ModalKind::CreatePlaylist { input, error }) => {
            render_playlist_name_modal(
                frame,
                area,
                " New Playlist ",
                None,
                &input.value,
                error.as_deref(),
                ctx.theme,
            );
        }
        InputMode::ModalOverlay(ModalKind::RenamePlaylist {
            original_name,
            input,
            error,
            ..
        }) => {
            render_playlist_name_modal(
                frame,
                area,
                " Rename Playlist ",
                Some(original_name.as_str()),
                &input.value,
                error.as_deref(),
                ctx.theme,
            );
        }
        InputMode::ModalOverlay(ModalKind::ConfirmTombstonePlaylist {
            playlist_name,
            membership_count,
            orphan_count,
            confirm_focused,
            ..
        }) => {
            render_confirm_tombstone_playlist_modal(
                frame,
                area,
                playlist_name,
                *membership_count,
                *orphan_count,
                *confirm_focused,
                ctx.theme,
            );
        }
        InputMode::ModalOverlay(ModalKind::ConfirmBatchTombstone {
            track_ids,
            confirm_focused,
        }) => {
            render_confirm_batch_tombstone_modal(
                frame,
                area,
                track_ids.len(),
                *confirm_focused,
                ctx.theme,
            );
        }
        InputMode::ModalOverlay(ModalKind::NarrowPlaylistDrawer) => {
            render_narrow_playlist_drawer(frame, area, ctx);
        }
        InputMode::ModalOverlay(ModalKind::DetailDrawer) => {
            render_detail_drawer(frame, area, ctx);
        }
        _ => {}
    }
}

fn render_narrow_breadcrumb(frame: &mut Frame<'_>, area: Rect, ctx: &LibraryRenderCtx<'_>) {
    let inspector_label = if ctx.is_batch_mode() {
        "Batch"
    } else {
        "Inspector"
    };
    let panes = [
        (LibraryPane::Playlists, "Playlists"),
        (LibraryPane::Tracks, "Tracks"),
        (LibraryPane::Inspector, inspector_label),
    ];
    let mut spans = vec![Span::raw(" ")];
    for (idx, (pane, label)) in panes.iter().enumerate() {
        if idx > 0 {
            spans.push(Span::styled(" › ", ctx.theme.ink_muted));
        }
        let style = if ctx.focus == *pane {
            ctx.theme.tab_active
        } else {
            ctx.theme.ink_muted
        };
        spans.push(Span::styled(format!(" {label} "), style));
    }
    spans.push(Span::styled("  (Tab)", ctx.theme.ink_muted));
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn render_playlists_pane(frame: &mut Frame<'_>, area: Rect, ctx: &LibraryRenderCtx<'_>) {
    let is_focused = ctx.focus == LibraryPane::Playlists && *ctx.mode == InputMode::Browse;
    let (border_type, border_style) = ctx.theme.pane_border(is_focused);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .title(Line::from(Span::styled(" PLAYLISTS ", ctx.theme.accent)));

    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height < 2 || inner.width < 8 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(1), Constraint::Length(1)])
        .split(inner);

    let name_budget = chunks[0].width.saturating_sub(9) as usize;
    let mut items = Vec::with_capacity(ctx.data.playlists.len());

    for (idx, item) in ctx.data.playlists.iter().enumerate() {
        let selected = idx == ctx.playlist_cursor;
        let line = match item {
            PlaylistFilterItem::AllTracks { track_count } => {
                let count = track_count.to_string();
                let label = truncate_end_graphemes("All Tracks", name_budget);
                let pad = name_budget.saturating_sub(display_width(&label));
                Line::from(vec![
                    Span::styled(format!("{} ", glyphs::ALL_TRACKS), ctx.theme.accent),
                    Span::styled(label, ctx.theme.ink_primary),
                    Span::raw(" ".repeat(pad + 1)),
                    Span::styled(format!("{count:>4}"), ctx.theme.ink_muted),
                ])
            }
            PlaylistFilterItem::Playlist {
                playlist,
                track_count,
            } => {
                let count = track_count.to_string();
                let label = truncate_end_graphemes(&playlist.name, name_budget);
                let pad = name_budget.saturating_sub(display_width(&label));
                Line::from(vec![
                    Span::raw("  "),
                    Span::styled(label, ctx.theme.ink_primary),
                    Span::raw(" ".repeat(pad + 1)),
                    Span::styled(format!("{count:>4}"), ctx.theme.ink_muted),
                ])
            }
        };

        let list_item = if selected && is_focused {
            ListItem::new(line).style(ctx.theme.focused_row)
        } else if selected {
            ListItem::new(line).style(ctx.theme.selected_row)
        } else {
            ListItem::new(line)
        };
        items.push(list_item);
    }

    let mut state = ListState::default();
    if !ctx.data.playlists.is_empty() {
        state.select(Some(ctx.playlist_cursor.min(ctx.data.playlists.len() - 1)));
    }
    let sym = if is_focused {
        format!("{} ", glyphs::FOCUS)
    } else {
        "  ".to_string()
    };
    let list = List::new(items).highlight_symbol(sym);
    frame.render_stateful_widget(list, chunks[0], &mut state);

    let hint = if ctx.playlist_cursor == 0 {
        " n New"
    } else {
        " n New · r Ren · d Del"
    };
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            truncate_end_graphemes(hint, chunks[1].width as usize),
            ctx.theme.ink_muted,
        ))),
        chunks[1],
    );
}

fn render_tracks_pane(
    frame: &mut Frame<'_>,
    area: Rect,
    ctx: &LibraryRenderCtx<'_>,
    show_playlist_pill: bool,
) {
    let is_focused = ctx.focus == LibraryPane::Tracks
        && matches!(*ctx.mode, InputMode::Browse | InputMode::Filter);
    let (border_type, border_style) = ctx.theme.pane_border(is_focused);

    let active_playlist_label = match ctx.data.playlists.get(ctx.playlist_cursor) {
        Some(PlaylistFilterItem::AllTracks { track_count }) => {
            format!("◆ All Tracks ({track_count})")
        }
        Some(PlaylistFilterItem::Playlist {
            playlist,
            track_count,
        }) => format!(
            "{} ({track_count})",
            truncate_end_graphemes(&playlist.name, 22)
        ),
        None => "Tracks".to_string(),
    };

    let mut title_spans = vec![Span::styled(
        format!(" TRACKS — {active_playlist_label} "),
        ctx.theme.accent,
    )];
    if show_playlist_pill {
        title_spans.push(Span::styled("[p Playlists] ", ctx.theme.info));
    }

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .title(Line::from(title_spans));

    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 || inner.width < 12 {
        return;
    }

    let show_filter_bar = *ctx.mode == InputMode::Filter || !ctx.filter_query.is_empty();
    let show_batch_bar = !ctx.selected_track_ids.is_empty();

    let mut constraints = Vec::new();
    if show_filter_bar {
        constraints.push(Constraint::Length(1));
    }
    if show_batch_bar {
        constraints.push(Constraint::Length(1));
    }
    constraints.push(Constraint::Min(1));

    let slots = Layout::default()
        .direction(Direction::Vertical)
        .constraints(constraints)
        .split(inner);
    let mut slot_idx = 0usize;

    if show_filter_bar {
        render_filter_bar(frame, slots[slot_idx], ctx);
        slot_idx += 1;
    }
    if show_batch_bar {
        render_batch_summary_bar(frame, slots[slot_idx], ctx);
        slot_idx += 1;
    }

    let list_area = slots[slot_idx];
    if ctx.filtered_track_indices.is_empty() {
        render_empty_tracks_state(frame, list_area, ctx);
        return;
    }

    let show_artist = list_area.width >= 60;
    let show_playlists_badge = list_area.width >= 32;
    let badge_col = if !show_playlists_badge {
        0
    } else if list_area.width >= 66 {
        14
    } else if list_area.width >= 48 {
        10
    } else {
        5
    };
    let check_col = if ctx.selected_track_ids.is_empty() {
        0
    } else {
        4
    };
    let focus_col = 2usize;
    let dur_col = 6usize;
    let artist_col = if show_artist { 16 } else { 0 };
    let filename_budget = (list_area.width as usize)
        .saturating_sub(focus_col + check_col + dur_col + artist_col + badge_col + 2)
        .max(10);
    let in_all_tracks = matches!(
        ctx.data.playlists.get(ctx.playlist_cursor),
        Some(PlaylistFilterItem::AllTracks { .. })
    );

    let mut items = Vec::with_capacity(ctx.filtered_track_indices.len());
    for (vis_idx, &track_idx) in ctx.filtered_track_indices.iter().enumerate() {
        let tr = &ctx.data.tracks[track_idx];
        let focused = vis_idx == ctx.track_cursor;
        let checked = ctx.selected_track_ids.contains(&tr.track.track_id);

        let mut spans = Vec::new();
        if !ctx.selected_track_ids.is_empty() {
            spans.push(Span::styled(
                if checked {
                    format!("{} ", glyphs::CHECK_ON)
                } else {
                    format!("{} ", glyphs::CHECK_OFF)
                },
                if checked {
                    ctx.theme.accent_soft
                } else {
                    ctx.theme.ink_muted
                },
            ));
        }

        let name = truncate_middle_graphemes(&tr.track.canonical_filename, filename_budget);
        let name_pad = filename_budget.saturating_sub(display_width(&name));
        spans.push(Span::styled(name, ctx.theme.ink_primary));
        spans.push(Span::raw(" ".repeat(name_pad + 1)));

        if show_artist {
            let artist_raw = tr.tag("artist").unwrap_or("—");
            let artist = truncate_end_graphemes(artist_raw, artist_col.saturating_sub(1));
            let artist_pad = artist_col.saturating_sub(display_width(&artist));
            spans.push(Span::styled(artist, ctx.theme.ink_secondary));
            spans.push(Span::raw(" ".repeat(artist_pad)));
        }

        let dur = format_duration_ms(tr.track.duration_ms);
        spans.push(Span::styled(format!("{dur:>5}"), ctx.theme.ink_muted));

        if show_playlists_badge {
            let badge = format_membership_badge(tr, in_all_tracks, badge_col);
            let badge_pad = badge_col.saturating_sub(display_width(&badge));
            spans.push(Span::raw(" ".repeat(badge_pad)));
            spans.push(Span::styled(badge, ctx.theme.info));
        }

        let line = Line::from(spans);
        let item = if focused && is_focused {
            ListItem::new(line).style(ctx.theme.focused_row)
        } else if focused || checked {
            ListItem::new(line).style(ctx.theme.selected_row)
        } else {
            ListItem::new(line)
        };
        items.push(item);
    }

    let mut state = ListState::default();
    state.select(Some(
        ctx.track_cursor
            .min(ctx.filtered_track_indices.len().saturating_sub(1)),
    ));
    let sym = if is_focused {
        format!("{} ", glyphs::FOCUS)
    } else {
        "  ".to_string()
    };
    let list = List::new(items).highlight_symbol(sym);
    frame.render_stateful_widget(list, list_area, &mut state);
}

fn render_filter_bar(frame: &mut Frame<'_>, area: Rect, ctx: &LibraryRenderCtx<'_>) {
    let active_typing = *ctx.mode == InputMode::Filter;
    let cursor = if active_typing { "_" } else { "" };
    let hint = if active_typing {
        format!(
            " · {} match · Enter keep · Esc clear",
            ctx.filtered_track_indices.len()
        )
    } else {
        format!(
            " · {} match · / edit · Esc clear",
            ctx.filtered_track_indices.len()
        )
    };
    let query_budget = (area.width as usize).saturating_sub(12 + hint.len()).max(6);
    let q = truncate_end_graphemes(ctx.filter_query, query_budget);
    let line = Line::from(vec![
        Span::styled(" Filter: ", ctx.theme.info),
        Span::styled(format!("{q}{cursor}"), ctx.theme.ink_primary),
        Span::styled(hint, ctx.theme.ink_muted),
    ]);
    frame.render_widget(Paragraph::new(line), area);
}

fn render_batch_summary_bar(frame: &mut Frame<'_>, area: Rect, ctx: &LibraryRenderCtx<'_>) {
    let count = ctx.selected_track_ids.len();
    let msg = format!(" Batch: {count} selected · [b] Edit Batch · [c] Clear · [Space] Toggle");
    let line = Line::from(vec![Span::styled(
        truncate_end_graphemes(&msg, area.width as usize),
        ctx.theme.batch_badge,
    )]);
    frame.render_widget(Paragraph::new(line), area);
}

fn render_empty_tracks_state(frame: &mut Frame<'_>, area: Rect, ctx: &LibraryRenderCtx<'_>) {
    let lines = if !ctx.data.initialized {
        vec![
            Line::default(),
            Line::from(Span::styled(
                "  Device is not initialized yet.",
                ctx.theme.status_warning,
            )),
            Line::from(Span::styled(
                "  Run `lomus init` or `lomus pair` from your shell to link a Library Root.",
                ctx.theme.ink_secondary,
            )),
        ]
    } else if !ctx.filter_query.is_empty() {
        vec![
            Line::default(),
            Line::from(Span::styled(
                format!(
                    "  No Tracks match \"{}\".",
                    truncate_end_graphemes(
                        ctx.filter_query,
                        area.width.saturating_sub(24) as usize
                    )
                ),
                ctx.theme.ink_secondary,
            )),
            Line::from(Span::styled(
                "  Press Esc to clear the filter.",
                ctx.theme.ink_muted,
            )),
        ]
    } else {
        vec![
            Line::default(),
            Line::from(Span::styled(
                "  No Tracks indexed in this Playlist.",
                ctx.theme.ink_secondary,
            )),
            Line::from(Span::styled(
                "  Add FLAC files under Playlist folders and press s to sync or n to create a Playlist.",
                ctx.theme.ink_muted,
            )),
        ]
    };
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), area);
}

fn render_right_morphing_pane(frame: &mut Frame<'_>, area: Rect, ctx: &LibraryRenderCtx<'_>) {
    let is_focused = ctx.focus == LibraryPane::Inspector
        && matches!(*ctx.mode, InputMode::Browse | InputMode::EditField(_));
    render_right_pane_content(frame, area, ctx, is_focused);
}

fn render_right_pane_content(
    frame: &mut Frame<'_>,
    area: Rect,
    ctx: &LibraryRenderCtx<'_>,
    is_focused: bool,
) {
    if ctx.is_batch_mode() {
        let selected = ctx.selected_tracks();
        render_batch_editor(
            frame,
            area,
            &BatchRenderCtx {
                data: ctx.data,
                selected_tracks: &selected,
                editor: ctx.batch_editor,
                mode: ctx.mode,
                is_focused,
                theme: ctx.theme,
            },
        );
        return;
    }

    let focused_track = ctx
        .filtered_track_indices
        .get(ctx.track_cursor)
        .and_then(|&idx| ctx.data.tracks.get(idx));

    render_single_track_inspector(frame, area, ctx, focused_track, is_focused);
}

fn render_single_track_inspector(
    frame: &mut Frame<'_>,
    area: Rect,
    ctx: &LibraryRenderCtx<'_>,
    track_opt: Option<&TrackRow>,
    is_focused: bool,
) {
    let (border_type, border_style) = ctx.theme.pane_border(is_focused);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .padding(Padding::horizontal(1))
        .title(Line::from(Span::styled(
            " TRACK INSPECTOR ",
            ctx.theme.accent,
        )));

    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height < 3 || inner.width < 12 {
        return;
    }

    let Some(tr) = track_opt else {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "Select a Track to inspect memberships and metadata.",
                ctx.theme.ink_muted,
            )))
            .wrap(Wrap { trim: false }),
            inner,
        );
        return;
    };

    let budget = inner.width as usize;
    let mut lines: Vec<Line<'static>> = Vec::new();

    // Group 1: PLAYLIST MEMBERSHIPS
    lines.push(Line::from(vec![
        Span::styled("PLAYLIST MEMBERSHIPS ", ctx.theme.accent_soft),
        Span::styled(
            if is_focused {
                "(Enter/Space toggle)"
            } else {
                "(Tab to toggle)"
            },
            ctx.theme.ink_muted,
        ),
    ]));
    let mut custom_idx = 0usize;
    for item in &ctx.data.playlists {
        if let PlaylistFilterItem::Playlist { playlist, .. } = item {
            let checked = tr.playlist_ids.contains(&playlist.playlist_id);
            let focused_row = is_focused && ctx.inspector_playlist_cursor == custom_idx;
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
            let name = truncate_end_graphemes(&playlist.name, budget.saturating_sub(7));
            let row_line = Line::from(vec![
                Span::styled(prefix, ctx.theme.accent),
                Span::styled(
                    format!("{box_str} "),
                    if checked {
                        ctx.theme.accent_soft
                    } else {
                        ctx.theme.ink_muted
                    },
                ),
                Span::styled(name, ctx.theme.ink_primary),
            ]);
            lines.push(if focused_row {
                row_line.style(ctx.theme.focused_row)
            } else {
                row_line
            });
            custom_idx += 1;
        }
    }
    if custom_idx == 0 {
        lines.push(Line::from(Span::styled(
            "  (No Playlists)",
            ctx.theme.ink_muted,
        )));
    }
    lines.push(Line::default());

    // Group 2: CATALOG FIELDS
    lines.push(Line::from(Span::styled(
        "CATALOG FIELDS",
        ctx.theme.accent_soft,
    )));
    push_kv_line(
        &mut lines,
        "File",
        &truncate_middle_graphemes(&tr.track.canonical_filename, budget.saturating_sub(11)),
        ctx.theme,
    );
    push_kv_line(
        &mut lines,
        "Rating",
        tr.tag("rating").unwrap_or("—"),
        ctx.theme,
    );
    push_kv_line(
        &mut lines,
        "Notes",
        &truncate_end_graphemes(tr.tag("notes").unwrap_or("—"), budget.saturating_sub(11)),
        ctx.theme,
    );
    lines.push(Line::default());

    // Group 3: EMBEDDED TAGS
    lines.push(Line::from(Span::styled(
        "EMBEDDED TAGS",
        ctx.theme.accent_soft,
    )));
    for (label, key) in [
        ("Title", "title"),
        ("Artist", "artist"),
        ("Album", "album"),
        ("Genre", "genre"),
        ("Year", "year"),
        ("Track #", "track_number"),
    ] {
        push_kv_line(
            &mut lines,
            label,
            &truncate_end_graphemes(tr.tag(key).unwrap_or("—"), budget.saturating_sub(11)),
            ctx.theme,
        );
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
    push_kv_line(
        &mut lines,
        "Audio",
        &truncate_end_graphemes(&audio_meta, budget.saturating_sub(11)),
        ctx.theme,
    );
    lines.push(Line::default());

    // Group 4: COVER ART & HANDOFFS
    lines.push(Line::from(Span::styled(
        "COVER ART & HANDOFFS",
        ctx.theme.accent_soft,
    )));
    let art_label = match tr.cover_art_hash.as_deref() {
        Some(h) if h.len() >= 8 => format!("Cached ({})", &h[..8]),
        Some(h) => format!("Cached ({h})"),
        None => "None".to_string(),
    };
    push_kv_line(&mut lines, "Cover", &art_label, ctx.theme);
    push_kv_line(
        &mut lines,
        "Files",
        &format!("{} local file(s)", tr.local_paths.len()),
        ctx.theme,
    );
    lines.push(Line::from(Span::styled(
        truncate_end_graphemes("Inline tag edit & player handoff arrive in #40.", budget),
        ctx.theme.ink_muted,
    )));

    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn push_kv_line(lines: &mut Vec<Line<'static>>, key: &str, value: &str, theme: Theme) {
    lines.push(Line::from(vec![
        Span::styled(format!("  {key:<8} "), theme.ink_secondary),
        Span::styled(value.to_string(), theme.ink_primary),
    ]));
}

fn render_playlist_name_modal(
    frame: &mut Frame<'_>,
    area: Rect,
    title: &str,
    original_name: Option<&str>,
    raw_value: &str,
    error: Option<&str>,
    theme: Theme,
) {
    let popup = centered_rect(area, area.width.saturating_sub(6).clamp(36, 64), 11);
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
        Span::styled(format!("[{shown_input}_]"), theme.info),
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
    let popup = centered_rect(area, spec.width, spec.height);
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

    let mut lines = spec.body;
    lines.push(Line::default());
    lines.push(Line::from(vec![
        Span::raw("  "),
        Span::styled(" [ Cancel ] ", cancel_style),
        Span::raw("   "),
        Span::styled(" [ Move to Trash ] ", confirm_style),
    ]));
    lines.push(Line::from(Span::styled(
        "Tab/Left/Right choose · Enter confirm · Esc cancel",
        spec.theme.ink_muted,
    )));

    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn render_confirm_tombstone_playlist_modal(
    frame: &mut Frame<'_>,
    area: Rect,
    playlist_name: &str,
    membership_count: usize,
    orphan_count: usize,
    confirm_focused: bool,
    theme: Theme,
) {
    let popup_w = area.width.saturating_sub(6).clamp(36, 64);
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

fn render_confirm_batch_tombstone_modal(
    frame: &mut Frame<'_>,
    area: Rect,
    track_count: usize,
    confirm_focused: bool,
    theme: Theme,
) {
    let popup_w = area.width.saturating_sub(6).clamp(34, 58);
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

fn render_narrow_playlist_drawer(frame: &mut Frame<'_>, area: Rect, ctx: &LibraryRenderCtx<'_>) {
    let popup = centered_rect(
        area,
        area.width.saturating_sub(4).clamp(32, 56),
        area.height.saturating_sub(4).clamp(8, 18),
    );
    frame.render_widget(Clear, popup);
    let mut overlay_ctx = LibraryRenderCtx {
        focus: LibraryPane::Playlists,
        mode: &InputMode::Browse,
        ..*ctx
    };
    // Highlight Playlists pane inside modal drawer using Browse rendering logic.
    overlay_ctx.focus = LibraryPane::Playlists;
    render_playlists_pane(frame, popup, &overlay_ctx);
}

fn render_detail_drawer(frame: &mut Frame<'_>, area: Rect, ctx: &LibraryRenderCtx<'_>) {
    let popup = centered_rect(
        area,
        area.width.saturating_sub(4).clamp(36, 68),
        area.height.saturating_sub(3).clamp(10, 24),
    );
    frame.render_widget(Clear, popup);

    let drawer_ctx = LibraryRenderCtx {
        focus: LibraryPane::Inspector,
        ..*ctx
    };
    render_right_pane_content(frame, popup, &drawer_ctx, true);
}

fn format_membership_badge(tr: &TrackRow, in_all_tracks: bool, badge_budget: usize) -> String {
    let count = tr.playlist_names.len();
    if count == 0 {
        return String::new();
    }
    if !in_all_tracks && count == 1 {
        return String::new();
    }
    if in_all_tracks && badge_budget >= 9 {
        let first = &tr.playlist_names[0];
        if count == 1 {
            let label = truncate_end_graphemes(first, badge_budget.saturating_sub(3));
            return format!(" [{label}]");
        }
        let suffix = format!(",+{}", count - 1);
        let name_cap = badge_budget.saturating_sub(3 + suffix.len());
        if name_cap >= 3 {
            let label = truncate_end_graphemes(first, name_cap);
            return format!(" [{label}{suffix}]");
        }
    }
    if in_all_tracks {
        format!(" [{count}]")
    } else {
        format!(" [+{}]", count - 1)
    }
}

fn format_duration_ms(ms: Option<i64>) -> String {
    let Some(ms) = ms else {
        return "—".to_string();
    };
    let total_secs = (ms.max(0)) / 1000;
    let mins = total_secs / 60;
    let secs = total_secs % 60;
    format!("{mins}:{secs:02}")
}

fn format_bytes(bytes: i64) -> String {
    let b = bytes.max(0) as f64;
    if b >= 1_048_576.0 {
        format!("{:.1} MB", b / 1_048_576.0)
    } else if b >= 1024.0 {
        format!("{:.0} KB", b / 1024.0)
    } else {
        format!("{bytes} B")
    }
}
