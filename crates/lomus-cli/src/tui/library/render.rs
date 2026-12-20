use super::LibraryWorkflow;
use super::batch::render_batch_editor;
use super::modals::{
    render_confirm_batch_tombstone_modal, render_confirm_tombstone_playlist_modal,
    render_detail_drawer, render_narrow_playlist_drawer, render_playlist_name_modal,
};
use super::track_editor::render_single_track_inspector;
use crate::tui::state::{
    Breakpoint, InputMode, LibraryData, LibraryPane, ModalKind, PlaylistFilterItem, TrackRow,
};
use crate::tui::text::{display_width, truncate_end_graphemes, truncate_middle_graphemes};
use crate::tui::theme::{Theme, glyphs};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Wrap};

pub(super) struct RenderEnv<'a> {
    pub(super) workflow: &'a LibraryWorkflow,
    pub(super) data: &'a LibraryData,
    pub(super) mode: &'a InputMode,
    pub(super) theme: Theme,
}

/// Renders View 1 (Library Browser) across `Wide`, `Medium`, and `Narrow` breakpoints.
pub fn render_library_view(
    frame: &mut Frame<'_>,
    area: Rect,
    workflow: &LibraryWorkflow,
    data: &LibraryData,
    breakpoint: Breakpoint,
    mode: &InputMode,
    theme: Theme,
) {
    let env = RenderEnv {
        workflow,
        data,
        mode,
        theme,
    };
    match breakpoint {
        Breakpoint::Wide => {
            let panes = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([
                    Constraint::Length(26),
                    Constraint::Min(44),
                    Constraint::Length(38),
                ])
                .split(area);
            let pl_focused = workflow.focus == LibraryPane::Playlists && *mode == InputMode::Browse;
            render_playlists_pane(frame, panes[0], &env, pl_focused);
            render_tracks_pane(frame, panes[1], &env, false);
            render_right_morphing_pane(frame, panes[2], &env);
        }
        Breakpoint::Medium => {
            let panes = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Length(24), Constraint::Min(40)])
                .split(area);
            let pl_focused = workflow.focus == LibraryPane::Playlists && *mode == InputMode::Browse;
            render_playlists_pane(frame, panes[0], &env, pl_focused);
            render_tracks_pane(frame, panes[1], &env, false);
        }
        Breakpoint::Narrow => {
            let rows = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Length(1), Constraint::Min(3)])
                .split(area);
            render_narrow_breadcrumb(frame, rows[0], &env);
            let pl_focused = workflow.focus == LibraryPane::Playlists && *mode == InputMode::Browse;
            match workflow.focus {
                LibraryPane::Playlists => render_playlists_pane(frame, rows[1], &env, pl_focused),
                LibraryPane::Tracks => render_tracks_pane(frame, rows[1], &env, true),
                LibraryPane::Inspector => render_right_morphing_pane(frame, rows[1], &env),
            }
        }
        Breakpoint::TooSmall => {}
    }

    match mode {
        InputMode::ModalOverlay(ModalKind::CreatePlaylist { input, error }) => {
            render_playlist_name_modal(
                frame,
                area,
                " New Playlist ",
                None,
                &input.value,
                error.as_deref(),
                theme,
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
                theme,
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
                theme,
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
                theme,
            );
        }
        InputMode::ModalOverlay(ModalKind::NarrowPlaylistDrawer) => {
            render_narrow_playlist_drawer(frame, area, &env);
        }
        InputMode::ModalOverlay(ModalKind::DetailDrawer) => {
            render_detail_drawer(frame, area, &env);
        }
        InputMode::EditTrackField(edit) if edit.from_drawer => {
            render_detail_drawer(frame, area, &env);
        }
        _ => {}
    }
}

fn render_narrow_breadcrumb(frame: &mut Frame<'_>, area: Rect, env: &RenderEnv<'_>) {
    let inspector_label = if env.workflow.is_batch_mode() {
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
            spans.push(Span::styled(" › ", env.theme.ink_muted));
        }
        let style = if env.workflow.focus == *pane {
            env.theme.tab_active
        } else {
            env.theme.ink_muted
        };
        spans.push(Span::styled(format!(" {label} "), style));
    }
    spans.push(Span::styled("  (Tab)", env.theme.ink_muted));
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

pub(super) fn render_playlists_pane(
    frame: &mut Frame<'_>,
    area: Rect,
    env: &RenderEnv<'_>,
    is_focused: bool,
) {
    let (border_type, border_style) = env.theme.pane_border(is_focused);

    let title_style = if is_focused {
        env.theme.accent
    } else {
        env.theme.ink_secondary
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .title(Line::from(Span::styled(" PLAYLISTS ", title_style)));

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
    let mut items = Vec::with_capacity(env.data.playlists.len());

    for (idx, item) in env.data.playlists.iter().enumerate() {
        let selected = idx == env.workflow.playlist_cursor;
        let line = match item {
            PlaylistFilterItem::AllTracks { track_count } => {
                let count = track_count.to_string();
                let label = truncate_end_graphemes("All Tracks", name_budget);
                let pad = name_budget.saturating_sub(display_width(&label));
                Line::from(vec![
                    Span::styled(format!("{} ", glyphs::ALL_TRACKS), env.theme.accent),
                    Span::styled(label, env.theme.ink_primary),
                    Span::raw(" ".repeat(pad + 1)),
                    Span::styled(format!("{count:>4}"), env.theme.ink_muted),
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
                    Span::styled(label, env.theme.ink_primary),
                    Span::raw(" ".repeat(pad + 1)),
                    Span::styled(format!("{count:>4}"), env.theme.ink_muted),
                ])
            }
        };

        let list_item = if selected && is_focused {
            ListItem::new(line).style(env.theme.focused_row)
        } else if selected {
            ListItem::new(line).style(env.theme.selected_row)
        } else {
            ListItem::new(line)
        };
        items.push(list_item);
    }

    let mut state = ListState::default();
    if !env.data.playlists.is_empty() {
        state.select(Some(
            env.workflow
                .playlist_cursor
                .min(env.data.playlists.len() - 1),
        ));
    }
    let sym = if is_focused {
        format!("{} ", glyphs::FOCUS)
    } else {
        "  ".to_string()
    };
    let list = List::new(items).highlight_symbol(sym);
    frame.render_stateful_widget(list, chunks[0], &mut state);

    let hint = if env.workflow.playlist_cursor == 0 {
        " n New"
    } else {
        " n New · r Ren · d Del"
    };
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            truncate_end_graphemes(hint, chunks[1].width as usize),
            env.theme.ink_muted,
        ))),
        chunks[1],
    );
}

fn render_tracks_pane(
    frame: &mut Frame<'_>,
    area: Rect,
    env: &RenderEnv<'_>,
    show_playlist_pill: bool,
) {
    let is_focused = env.workflow.focus == LibraryPane::Tracks
        && matches!(*env.mode, InputMode::Browse | InputMode::Filter);
    let (border_type, border_style) = env.theme.pane_border(is_focused);

    let title_name_budget = area
        .width
        .saturating_sub(if show_playlist_pill { 34 } else { 20 })
        .max(6) as usize;
    let active_playlist_label = match env.data.playlists.get(env.workflow.playlist_cursor) {
        Some(PlaylistFilterItem::AllTracks { track_count }) => {
            format!("◆ All Tracks ({track_count})")
        }
        Some(PlaylistFilterItem::Playlist {
            playlist,
            track_count,
        }) => format!(
            "{} ({track_count})",
            truncate_end_graphemes(&playlist.name, title_name_budget)
        ),
        None => "Tracks".to_string(),
    };

    let title_style = if is_focused {
        env.theme.accent
    } else {
        env.theme.ink_secondary
    };
    let mut title_spans = vec![Span::styled(
        format!(" TRACKS — {active_playlist_label} "),
        title_style,
    )];
    if show_playlist_pill {
        title_spans.push(Span::styled("[p Playlists] ", env.theme.info));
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

    let show_filter_bar =
        *env.mode == InputMode::Filter || !env.workflow.filter_input.value.is_empty();
    let show_batch_bar = !env.workflow.selected_track_ids.is_empty();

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
        render_filter_bar(frame, slots[slot_idx], env);
        slot_idx += 1;
    }
    if show_batch_bar {
        render_batch_summary_bar(frame, slots[slot_idx], env);
        slot_idx += 1;
    }

    let list_area = slots[slot_idx];
    if env.workflow.filtered_track_indices.is_empty() {
        render_empty_tracks_state(frame, list_area, env);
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
    let check_col = if env.workflow.selected_track_ids.is_empty() {
        0
    } else {
        4
    };
    let focus_col = 2usize;
    let dur_col = 6usize;
    let artist_col = if show_artist { 16 } else { 0 };
    let filename_budget = (list_area.width as usize)
        .saturating_sub(focus_col + check_col + dur_col + artist_col + badge_col + 2)
        .max(1);
    let in_all_tracks = matches!(
        env.data.playlists.get(env.workflow.playlist_cursor),
        Some(PlaylistFilterItem::AllTracks { .. })
    );

    let mut items = Vec::with_capacity(env.workflow.filtered_track_indices.len());
    for (vis_idx, &track_idx) in env.workflow.filtered_track_indices.iter().enumerate() {
        let tr = &env.data.tracks[track_idx];
        let focused = vis_idx == env.workflow.track_cursor;
        let checked = env.workflow.selected_track_ids.contains(&tr.track.track_id);

        let mut spans = Vec::new();
        if !env.workflow.selected_track_ids.is_empty() {
            spans.push(Span::styled(
                if checked {
                    format!("{} ", glyphs::CHECK_ON)
                } else {
                    format!("{} ", glyphs::CHECK_OFF)
                },
                if checked {
                    env.theme.accent_soft
                } else {
                    env.theme.ink_muted
                },
            ));
        }

        let name = truncate_middle_graphemes(&tr.track.canonical_filename, filename_budget);
        let name_pad = filename_budget.saturating_sub(display_width(&name));
        spans.push(Span::styled(name, env.theme.ink_primary));
        spans.push(Span::raw(" ".repeat(name_pad + 1)));

        if show_artist {
            let artist_raw = tr.tag("artist").unwrap_or("—");
            let artist = truncate_end_graphemes(artist_raw, artist_col.saturating_sub(1));
            let artist_pad = artist_col.saturating_sub(display_width(&artist));
            spans.push(Span::styled(artist, env.theme.ink_secondary));
            spans.push(Span::raw(" ".repeat(artist_pad)));
        }

        let dur = format_duration_ms(tr.track.duration_ms);
        spans.push(Span::styled(format!("{dur:>5}"), env.theme.ink_muted));

        if show_playlists_badge {
            let badge = format_membership_badge(tr, in_all_tracks, badge_col);
            let badge_pad = badge_col.saturating_sub(display_width(&badge));
            spans.push(Span::raw(" ".repeat(badge_pad)));
            spans.push(Span::styled(badge, env.theme.info));
        }

        let line = Line::from(spans);
        let item = if focused && is_focused {
            ListItem::new(line).style(env.theme.focused_row)
        } else if focused || checked {
            ListItem::new(line).style(env.theme.selected_row)
        } else {
            ListItem::new(line)
        };
        items.push(item);
    }

    let mut state = ListState::default();
    state.select(Some(
        env.workflow
            .track_cursor
            .min(env.workflow.filtered_track_indices.len().saturating_sub(1)),
    ));
    let sym = if is_focused {
        format!("{} ", glyphs::FOCUS)
    } else {
        "  ".to_string()
    };
    let list = List::new(items).highlight_symbol(sym);
    frame.render_stateful_widget(list, list_area, &mut state);
}

fn render_filter_bar(frame: &mut Frame<'_>, area: Rect, env: &RenderEnv<'_>) {
    let active_typing = *env.mode == InputMode::Filter;
    let cursor = if active_typing { "▏" } else { "" };
    let count = env.workflow.filtered_track_indices.len();
    let full_hint = if active_typing {
        format!(" · {count} match · Enter keep · Esc clear")
    } else {
        format!(" · {count} match · / edit · Esc clear")
    };
    let short_hint = format!(" · {count} match");
    let avail = area.width as usize;
    let hint = if avail >= display_width(" Filter: ") + display_width(&full_hint) + 8 {
        full_hint
    } else {
        truncate_end_graphemes(&short_hint, avail.saturating_sub(14))
    };
    let query_budget = avail
        .saturating_sub(display_width(" Filter: ") + display_width(&hint) + 1)
        .max(4);
    let q = truncate_end_graphemes(&env.workflow.filter_input.value, query_budget);
    let line = Line::from(vec![
        Span::styled(" Filter: ", env.theme.info),
        Span::styled(format!("{q}{cursor}"), env.theme.ink_primary),
        Span::styled(hint, env.theme.ink_muted),
    ]);
    frame.render_widget(Paragraph::new(line), area);
}

fn render_batch_summary_bar(frame: &mut Frame<'_>, area: Rect, env: &RenderEnv<'_>) {
    let count = env.workflow.selected_track_ids.len();
    let msg = format!(" Batch: {count} selected · [b] Edit Batch · [c] Clear · [Space] Toggle");
    let line = Line::from(vec![Span::styled(
        truncate_end_graphemes(&msg, area.width as usize),
        env.theme.batch_badge,
    )]);
    frame.render_widget(Paragraph::new(line), area);
}

fn render_empty_tracks_state(frame: &mut Frame<'_>, area: Rect, env: &RenderEnv<'_>) {
    let lines = if !env.data.initialized {
        vec![
            Line::default(),
            Line::from(Span::styled(
                "  Device is not initialized yet.",
                env.theme.status_warning,
            )),
            Line::from(Span::styled(
                "  Run `lomus init` or `lomus pair` from your shell to link a Library Root.",
                env.theme.ink_secondary,
            )),
        ]
    } else if !env.workflow.filter_input.value.is_empty() {
        vec![
            Line::default(),
            Line::from(Span::styled(
                format!(
                    "  No Tracks match \"{}\".",
                    truncate_end_graphemes(
                        &env.workflow.filter_input.value,
                        area.width.saturating_sub(24) as usize
                    )
                ),
                env.theme.ink_secondary,
            )),
            Line::from(Span::styled(
                "  Press Esc to clear the filter.",
                env.theme.ink_muted,
            )),
        ]
    } else {
        vec![
            Line::default(),
            Line::from(Span::styled(
                "  No Tracks indexed in this Playlist.",
                env.theme.ink_secondary,
            )),
            Line::from(Span::styled(
                "  Add FLAC files under Playlist folders and press s to sync or n to create a Playlist.",
                env.theme.ink_muted,
            )),
        ]
    };
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), area);
}

fn render_right_morphing_pane(frame: &mut Frame<'_>, area: Rect, env: &RenderEnv<'_>) {
    let is_focused = env.workflow.focus == LibraryPane::Inspector
        && matches!(
            *env.mode,
            InputMode::Browse | InputMode::EditField(_) | InputMode::EditTrackField(_)
        );
    render_right_pane_content(frame, area, env, is_focused);
}

pub(super) fn render_right_pane_content(
    frame: &mut Frame<'_>,
    area: Rect,
    env: &RenderEnv<'_>,
    is_focused: bool,
) {
    if env.workflow.is_batch_mode() {
        render_batch_editor(
            frame,
            area,
            env.workflow,
            env.data,
            env.mode,
            is_focused,
            env.theme,
        );
        return;
    }

    let focused_track = env.workflow.focused_track(env.data);
    render_single_track_inspector(frame, area, env, focused_track, is_focused);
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

pub(super) fn format_duration_ms(ms: Option<i64>) -> String {
    let Some(ms) = ms else {
        return "—".to_string();
    };
    let total_secs = (ms.max(0)) / 1000;
    let mins = total_secs / 60;
    let secs = total_secs % 60;
    format!("{mins}:{secs:02}")
}

pub(super) fn format_bytes(bytes: i64) -> String {
    let b = bytes.max(0) as f64;
    if b >= 1_048_576.0 {
        format!("{:.1} MB", b / 1_048_576.0)
    } else if b >= 1024.0 {
        format!("{:.0} KB", b / 1024.0)
    } else {
        format!("{bytes} B")
    }
}
