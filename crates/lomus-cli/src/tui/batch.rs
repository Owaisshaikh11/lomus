use super::state::{
    BatchEditorState, BatchTagField, InputMode, LibraryData, PlaylistFilterItem, SharedTagState,
    TrackRow, TriState,
};
use super::text::truncate_end_graphemes;
use super::theme::{Theme, glyphs};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, ListState, Padding, Paragraph};
use uuid::Uuid;

/// Interactive item index inside the Morphing Batch Editor list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchActionRow {
    Playlist(Uuid),
    TagField(BatchTagField),
    Apply,
    ClearSelection,
    Tombstone,
}

/// Computes the ordered interactive rows displayed in the Morphing Batch Editor.
pub fn batch_action_rows(data: &LibraryData) -> Vec<BatchActionRow> {
    let mut rows = Vec::new();
    for item in &data.playlists {
        if let PlaylistFilterItem::Playlist { playlist, .. } = item {
            rows.push(BatchActionRow::Playlist(playlist.playlist_id));
        }
    }
    for field in BatchTagField::ALL {
        rows.push(BatchActionRow::TagField(field));
    }
    rows.push(BatchActionRow::Apply);
    rows.push(BatchActionRow::ClearSelection);
    rows.push(BatchActionRow::Tombstone);
    rows
}

/// Computes tri-state Playlist membership across `selected_tracks`, applying staged overrides.
pub fn effective_batch_membership_state(
    selected_tracks: &[&TrackRow],
    playlist_id: Uuid,
    editor: &BatchEditorState,
) -> TriState {
    if let Some(&forced) = editor.membership_overrides.get(&playlist_id) {
        return if forced { TriState::On } else { TriState::Off };
    }
    base_batch_membership_state(selected_tracks, playlist_id)
}

pub fn base_batch_membership_state(selected_tracks: &[&TrackRow], playlist_id: Uuid) -> TriState {
    if selected_tracks.is_empty() {
        return TriState::Off;
    }
    let count = selected_tracks
        .iter()
        .filter(|tr| tr.playlist_ids.contains(&playlist_id))
        .count();
    if count == 0 {
        TriState::Off
    } else if count == selected_tracks.len() {
        TriState::On
    } else {
        TriState::Mixed
    }
}

/// Summarizes shared tag state across selected Tracks (`Uniform`, `Mixed`, or `Empty`).
pub fn effective_shared_tag_state(
    selected_tracks: &[&TrackRow],
    field: BatchTagField,
    editor: &BatchEditorState,
) -> SharedTagState {
    if let Some(staged) = editor.tag_overrides.get(&field) {
        return match staged {
            Some(val) if !val.is_empty() => SharedTagState::Uniform(val.clone()),
            _ => SharedTagState::Empty,
        };
    }
    let mut first: Option<Option<&str>> = None;
    for tr in selected_tracks {
        let val = tr.tag(field.key());
        match first {
            None => first = Some(val),
            Some(prev) if prev != val => return SharedTagState::Mixed,
            _ => {}
        }
    }
    match first.flatten() {
        Some(v) if !v.is_empty() => SharedTagState::Uniform(v.to_string()),
        _ => SharedTagState::Empty,
    }
}

/// Render context for [`render_batch_editor`].
pub struct BatchRenderCtx<'a> {
    pub data: &'a LibraryData,
    pub selected_tracks: &'a [&'a TrackRow],
    pub editor: &'a BatchEditorState,
    pub mode: &'a InputMode,
    pub is_focused: bool,
    pub theme: Theme,
}

/// Renders the Morphing Batch Editor panel inside either the 3rd pane (`Wide`) or drawer (`Medium`/`Narrow`).
pub fn render_batch_editor(frame: &mut Frame<'_>, area: Rect, ctx: &BatchRenderCtx<'_>) {
    let BatchRenderCtx {
        data,
        selected_tracks,
        editor,
        mode,
        is_focused,
        theme,
    } = ctx;
    let is_focused = *is_focused;
    let theme = *theme;
    let (border_type, border_style) = theme.pane_border(is_focused);
    let title = Line::from(vec![
        Span::styled(
            format!(" BATCH EDITOR ({} Tracks) ", selected_tracks.len()),
            theme.batch_badge,
        ),
        if editor.has_pending_changes() {
            Span::styled("· Unsaved ", theme.status_warning)
        } else {
            Span::styled("", theme.ink_muted)
        },
    ]);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .padding(Padding::horizontal(1))
        .title(title);

    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height < 4 || inner.width < 12 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(1), Constraint::Length(2)])
        .split(inner);

    let action_rows = batch_action_rows(data);
    let label_budget = chunks[0].width.saturating_sub(8) as usize;
    let mut list_items = Vec::with_capacity(action_rows.len());

    let playlist_lookup: std::collections::HashMap<Uuid, &str> = data
        .playlists
        .iter()
        .filter_map(|item| match item {
            PlaylistFilterItem::Playlist { playlist, .. } => {
                Some((playlist.playlist_id, playlist.name.as_str()))
            }
            PlaylistFilterItem::AllTracks { .. } => None,
        })
        .collect();

    for (idx, action) in action_rows.iter().enumerate() {
        let focused_here = is_focused && editor.cursor == idx;
        let line = match action {
            BatchActionRow::Playlist(pid) => {
                let state = effective_batch_membership_state(selected_tracks, *pid, editor);
                let marker = match state {
                    TriState::On => glyphs::CHECK_ON,
                    TriState::Mixed => glyphs::CHECK_MIXED,
                    TriState::Off => glyphs::CHECK_OFF,
                };
                let marker_style = if editor.membership_overrides.contains_key(pid) {
                    theme.status_warning
                } else if state == TriState::On {
                    theme.accent_soft
                } else {
                    theme.ink_secondary
                };
                let name = playlist_lookup.get(pid).copied().unwrap_or("");
                let clean = truncate_end_graphemes(name, label_budget.saturating_sub(6));
                Line::from(vec![
                    Span::styled(format!("{marker} "), marker_style),
                    Span::styled(format!("Playlist: {clean}"), theme.ink_primary),
                ])
            }
            BatchActionRow::TagField(field) => {
                if let InputMode::EditField(edit) = *mode
                    && edit.field == *field
                {
                    let display_val =
                        truncate_end_graphemes(&edit.input.value, label_budget.saturating_sub(14));
                    Line::from(vec![
                        Span::styled(format!("{:<7} ", field.label()), theme.accent_soft),
                        Span::styled(format!("[{display_val}_]"), theme.info),
                    ])
                } else {
                    let shared = effective_shared_tag_state(selected_tracks, *field, editor);
                    let staged = editor.tag_overrides.contains_key(field);
                    let (val_text, val_style) = match shared {
                        SharedTagState::Uniform(v) => (
                            truncate_end_graphemes(&v, label_budget.saturating_sub(9)),
                            if staged {
                                theme.status_warning
                            } else {
                                theme.ink_primary
                            },
                        ),
                        SharedTagState::Mixed => ("<mixed>".to_string(), theme.ink_muted),
                        SharedTagState::Empty => ("<empty>".to_string(), theme.ink_muted),
                    };
                    Line::from(vec![
                        Span::styled(format!("{:<7} ", field.label()), theme.ink_secondary),
                        Span::styled(val_text, val_style),
                    ])
                }
            }
            BatchActionRow::Apply => Line::from(vec![Span::styled(
                if editor.has_pending_changes() {
                    "[ Apply Batch Changes ]"
                } else {
                    "[ Apply Batch Changes (no edits) ]"
                },
                if editor.has_pending_changes() {
                    theme.accent_soft
                } else {
                    theme.ink_muted
                },
            )]),
            BatchActionRow::ClearSelection => Line::from(vec![Span::styled(
                "[ Clear Multi-Select ]",
                theme.ink_secondary,
            )]),
            BatchActionRow::Tombstone => Line::from(vec![Span::styled(
                "[ Move Selected to Trash ]",
                theme.status_error,
            )]),
        };

        let item = if focused_here {
            ListItem::new(line).style(theme.focused_row)
        } else {
            ListItem::new(line)
        };
        list_items.push(item);
    }

    let mut list_state = ListState::default();
    list_state.select(Some(editor.cursor.min(action_rows.len().saturating_sub(1))));
    let sym = if is_focused {
        format!("{} ", glyphs::FOCUS)
    } else {
        "  ".to_string()
    };
    let list = List::new(list_items).highlight_symbol(sym);
    frame.render_stateful_widget(list, chunks[0], &mut list_state);

    let footer_hint = if let InputMode::EditField(edit) = *mode {
        if let Some(ref err) = edit.error {
            Line::from(Span::styled(
                truncate_end_graphemes(err, chunks[1].width as usize),
                theme.status_error,
            ))
        } else {
            Line::from(Span::styled(
                "Type value · Empty clears tag · Enter stage · Esc cancel",
                theme.ink_muted,
            ))
        }
    } else {
        Line::from(Span::styled(
            "Space/Enter toggle or edit · a Apply · d Trash · c Clear",
            theme.ink_muted,
        ))
    };
    frame.render_widget(Paragraph::new(footer_hint), chunks[1]);
}
