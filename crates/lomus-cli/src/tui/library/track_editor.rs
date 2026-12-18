use super::render::{RenderEnv, format_bytes, format_duration_ms};
use super::{LibraryAction, LibraryCtx, LibraryWorkflow, surface_operation_warnings};
use crate::tui::state::{
    InputMode, LibraryData, ModalKind, Notice, PlaylistFilterItem, TextInput, TextInputKeyOutcome,
    TrackEditField, TrackFieldEditState, TrackRow, preview_canonical_filename_sanitization,
};
use crate::tui::text::{truncate_end_graphemes, truncate_middle_graphemes};
use crate::tui::theme::{Theme, glyphs};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
use lomus_core::{BatchTrackUpdate, MAX_CANONICAL_FILENAME_BYTES, validate_track_tag_field};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Padding, Paragraph, Wrap};
use uuid::Uuid;

/// Interactive row inside the single-Track grouped Inspector/Editor.
///
/// Custom `Playlist` rows always come first so row `0` stays the first Playlist checkbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackInspectorRow {
    Playlist(Uuid),
    CatalogField(TrackEditField),
    TagField(TrackEditField),
    ReplaceCoverArt,
    OpenInPlayer,
    ShowInFolder,
}

impl TrackInspectorRow {
    pub fn edit_field(self) -> Option<TrackEditField> {
        match self {
            Self::CatalogField(f) | Self::TagField(f) => Some(f),
            _ => None,
        }
    }
}

/// Ordered interactive rows for the single-Track Inspector/Editor.
pub fn track_inspector_rows(data: &LibraryData) -> Vec<TrackInspectorRow> {
    let mut rows = Vec::new();
    for item in &data.playlists {
        if let PlaylistFilterItem::Playlist { playlist, .. } = item {
            rows.push(TrackInspectorRow::Playlist(playlist.playlist_id));
        }
    }
    rows.push(TrackInspectorRow::CatalogField(TrackEditField::Rating));
    rows.push(TrackInspectorRow::CatalogField(TrackEditField::Notes));
    rows.push(TrackInspectorRow::TagField(TrackEditField::Title));
    rows.push(TrackInspectorRow::TagField(TrackEditField::Artist));
    rows.push(TrackInspectorRow::TagField(TrackEditField::Album));
    rows.push(TrackInspectorRow::TagField(TrackEditField::Genre));
    rows.push(TrackInspectorRow::TagField(TrackEditField::Year));
    rows.push(TrackInspectorRow::TagField(
        TrackEditField::CanonicalFilename,
    ));
    rows.push(TrackInspectorRow::ReplaceCoverArt);
    rows.push(TrackInspectorRow::OpenInPlayer);
    rows.push(TrackInspectorRow::ShowInFolder);
    rows
}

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

impl LibraryWorkflow {
    pub(super) fn activate_single_track_row(&mut self, ctx: &mut LibraryCtx<'_>) -> LibraryAction {
        let Some(track) = self.focused_track(ctx.data) else {
            return LibraryAction::None;
        };
        let track_id = track.track.track_id;
        let local_paths = track.local_paths.clone();
        let rows = track_inspector_rows(ctx.data);
        let Some(&row) = rows.get(self.inspector_playlist_cursor) else {
            return LibraryAction::None;
        };
        let from_drawer = matches!(*ctx.mode, InputMode::ModalOverlay(ModalKind::DetailDrawer));

        match row {
            TrackInspectorRow::Playlist(playlist_id) => {
                self.toggle_single_playlist_membership(ctx, track_id, playlist_id)
            }
            TrackInspectorRow::CatalogField(field) | TrackInspectorRow::TagField(field) => {
                self.open_track_field_edit(ctx.data, track_id, field, from_drawer, ctx.mode);
                LibraryAction::None
            }
            TrackInspectorRow::ReplaceCoverArt => LibraryAction::PickCoverArt { track_id },
            TrackInspectorRow::OpenInPlayer => {
                if local_paths.is_empty() {
                    *ctx.notice = Some(Notice::error("No local audio file found for this Track"));
                    LibraryAction::None
                } else {
                    LibraryAction::OpenInPlayer { local_paths }
                }
            }
            TrackInspectorRow::ShowInFolder => {
                if local_paths.is_empty() {
                    *ctx.notice = Some(Notice::error("No local audio file found for this Track"));
                    LibraryAction::None
                } else {
                    LibraryAction::ShowInFolder { local_paths }
                }
            }
        }
    }

    pub(super) fn trigger_open_in_player(&self, ctx: &mut LibraryCtx<'_>) -> LibraryAction {
        let Some(track) = self.focused_track(ctx.data) else {
            *ctx.notice = Some(Notice::info("Select a Track first"));
            return LibraryAction::None;
        };
        if track.local_paths.is_empty() {
            *ctx.notice = Some(Notice::error("No local audio file found for this Track"));
            return LibraryAction::None;
        }
        LibraryAction::OpenInPlayer {
            local_paths: track.local_paths.clone(),
        }
    }

    pub(super) fn trigger_show_in_folder(&self, ctx: &mut LibraryCtx<'_>) -> LibraryAction {
        let Some(track) = self.focused_track(ctx.data) else {
            *ctx.notice = Some(Notice::info("Select a Track first"));
            return LibraryAction::None;
        };
        if track.local_paths.is_empty() {
            *ctx.notice = Some(Notice::error("No local audio file found for this Track"));
            return LibraryAction::None;
        }
        LibraryAction::ShowInFolder {
            local_paths: track.local_paths.clone(),
        }
    }

    fn toggle_single_playlist_membership(
        &mut self,
        ctx: &mut LibraryCtx<'_>,
        track_id: Uuid,
        playlist_id: Uuid,
    ) -> LibraryAction {
        let currently_member = self
            .focused_track(ctx.data)
            .is_some_and(|tr| tr.playlist_ids.contains(&playlist_id));

        let update = if currently_member {
            BatchTrackUpdate {
                remove_playlist_ids: &[playlist_id],
                ..BatchTrackUpdate::default()
            }
        } else {
            BatchTrackUpdate {
                add_playlist_ids: &[playlist_id],
                ..BatchTrackUpdate::default()
            }
        };

        match ctx
            .backend
            .open_session()
            .and_then(|session| session.batch_update_tracks(&[track_id], &update))
        {
            Ok(res) => {
                let ok_msg = if currently_member {
                    "Removed Playlist Membership".to_string()
                } else {
                    "Added Playlist Membership".to_string()
                };
                surface_operation_warnings(ctx.notice, &res.warnings, ok_msg);
                LibraryAction::ReloadLibrary
            }
            Err(err) => {
                *ctx.notice = Some(Notice::error(err.to_string()));
                LibraryAction::None
            }
        }
    }

    pub(crate) fn open_track_field_edit(
        &self,
        data: &LibraryData,
        track_id: Uuid,
        field: TrackEditField,
        from_drawer: bool,
        mode: &mut InputMode,
    ) {
        let initial = data
            .tracks
            .iter()
            .find(|tr| tr.track.track_id == track_id)
            .map(|tr| {
                if field.is_filename() {
                    tr.track.canonical_filename.clone()
                } else {
                    tr.tag(field.key()).unwrap_or("").to_string()
                }
            })
            .unwrap_or_default();

        *mode = InputMode::EditTrackField(TrackFieldEditState {
            track_id,
            field,
            input: TextInput::new(initial),
            error: None,
            from_drawer,
        });
    }

    pub(crate) fn handle_track_edit_field_key(
        &mut self,
        key: KeyEvent,
        mut edit: TrackFieldEditState,
        mut ctx: LibraryCtx<'_>,
    ) -> LibraryAction {
        let is_repeat = key.kind == KeyEventKind::Repeat;
        match key.code {
            KeyCode::Esc if !is_repeat => {
                Self::return_after_track_edit(ctx.mode, edit.from_drawer);
                return LibraryAction::None;
            }
            KeyCode::Enter if !is_repeat => {
                let from_drawer = edit.from_drawer;
                match self.commit_track_field_edit(edit, &mut ctx) {
                    Ok(action) => {
                        Self::return_after_track_edit(ctx.mode, from_drawer);
                        return action;
                    }
                    Err(failed) => {
                        *ctx.mode = InputMode::EditTrackField(failed);
                        return LibraryAction::None;
                    }
                }
            }
            KeyCode::Tab | KeyCode::BackTab if !is_repeat => {
                let forward = key.code == KeyCode::Tab;
                let from_drawer = edit.from_drawer;
                let track_id = edit.track_id;
                let current_field = edit.field;
                match self.commit_track_field_edit(edit, &mut ctx) {
                    Ok(action) => {
                        let fields = TrackEditField::ALL;
                        let pos = fields.iter().position(|&f| f == current_field).unwrap_or(0);
                        let next_pos = if forward {
                            (pos + 1) % fields.len()
                        } else {
                            (pos + fields.len() - 1) % fields.len()
                        };
                        let next_field = fields[next_pos];
                        if let Some(row_pos) = track_inspector_rows(ctx.data)
                            .iter()
                            .position(|r| r.edit_field() == Some(next_field))
                        {
                            self.inspector_playlist_cursor = row_pos;
                        }
                        self.open_track_field_edit(
                            ctx.data,
                            track_id,
                            next_field,
                            from_drawer,
                            ctx.mode,
                        );
                        return action;
                    }
                    Err(failed) => {
                        *ctx.mode = InputMode::EditTrackField(failed);
                        return LibraryAction::None;
                    }
                }
            }
            _ => {}
        }

        if edit.field.is_rating() {
            handle_rating_edit_key(&mut edit, key);
            *ctx.mode = InputMode::EditTrackField(edit);
            return LibraryAction::None;
        }

        match edit.input.handle_key(key) {
            TextInputKeyOutcome::Edited => {
                edit.error = None;
                *ctx.mode = InputMode::EditTrackField(edit);
            }
            TextInputKeyOutcome::MovedCursor | TextInputKeyOutcome::Ignored => {
                *ctx.mode = InputMode::EditTrackField(edit);
            }
        }
        LibraryAction::None
    }

    fn commit_track_field_edit(
        &mut self,
        mut edit: TrackFieldEditState,
        ctx: &mut LibraryCtx<'_>,
    ) -> Result<LibraryAction, TrackFieldEditState> {
        let trimmed = edit.input.value.trim();

        if edit.field.is_filename() {
            if trimmed.is_empty() {
                edit.error = Some("Canonical Filename cannot be empty".to_string());
                return Err(edit);
            }
            match ctx.backend.open_session().and_then(|session| {
                session.update_canonical_filename_detailed(edit.track_id, trimmed)
            }) {
                Ok(res) => {
                    let msg = if res.disambiguated {
                        format!(
                            "Renamed to '{}' (collision disambiguated)",
                            res.canonical_filename
                        )
                    } else if res.sanitized {
                        format!(
                            "Renamed to '{}' (cross-OS sanitized)",
                            res.canonical_filename
                        )
                    } else {
                        format!("Renamed to '{}'", res.canonical_filename)
                    };
                    surface_operation_warnings(ctx.notice, &res.warnings, msg);
                    return Ok(LibraryAction::ReloadLibrary);
                }
                Err(err) => {
                    edit.error = Some(err.to_string());
                    return Err(edit);
                }
            }
        }

        let candidate = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        };
        if let Err(err) = validate_track_tag_field(edit.field.key(), candidate) {
            edit.error = Some(err);
            return Err(edit);
        }

        match ctx.backend.open_session().and_then(|session| {
            session.update_track_tags(edit.track_id, &[(edit.field.key(), candidate)], None)
        }) {
            Ok(warnings) => {
                let ok_msg = if candidate.is_some() {
                    format!("Updated {}", edit.field.label())
                } else {
                    format!("Cleared {}", edit.field.label())
                };
                surface_operation_warnings(ctx.notice, &warnings, ok_msg);
                Ok(LibraryAction::ReloadLibrary)
            }
            Err(err) => {
                edit.error = Some(err.to_string());
                Err(edit)
            }
        }
    }

    fn return_after_track_edit(mode: &mut InputMode, from_drawer: bool) {
        *mode = if from_drawer {
            InputMode::ModalOverlay(ModalKind::DetailDrawer)
        } else {
            InputMode::Browse
        };
    }
}

fn handle_rating_edit_key(edit: &mut TrackFieldEditState, key: KeyEvent) {
    let current = edit.input.value.trim().parse::<u8>().unwrap_or(0).min(5);
    match key.code {
        KeyCode::Char('0') | KeyCode::Backspace | KeyCode::Delete => {
            edit.input = TextInput::new("");
            edit.error = None;
        }
        KeyCode::Char(d @ '1'..='5') => {
            edit.input = TextInput::new(d.to_string());
            edit.error = None;
        }
        KeyCode::Right | KeyCode::Char('+') => {
            let next = (current + 1).min(5);
            edit.input = TextInput::new(next.to_string());
            edit.error = None;
        }
        KeyCode::Left | KeyCode::Char('-') => {
            let next = current.saturating_sub(1);
            edit.input = if next == 0 {
                TextInput::new("")
            } else {
                TextInput::new(next.to_string())
            };
            edit.error = None;
        }
        KeyCode::Char(_) => {
            edit.error = Some("Rating accepts 1–5, ←/→, or 0 to clear".to_string());
        }
        _ => {}
    }
}

/// Renders the grouped single-Track Inspector/Editor with scrolling around the focused row.
pub(super) fn render_single_track_inspector(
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
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .padding(Padding::horizontal(1))
        .title(Line::from(Span::styled(title, env.theme.accent)));

    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height < 3 || inner.width < 12 {
        return;
    }

    let Some(tr) = track_opt else {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "Select a Track to inspect memberships and metadata.",
                env.theme.ink_muted,
            )))
            .wrap(Wrap { trim: false }),
            inner,
        );
        return;
    };

    let budget = inner.width as usize;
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
            field,
            &display_val,
            focused_row,
            if is_editing { active_edit } else { None },
            budget,
            env.theme,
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
            field,
            &display_val,
            focused_row,
            if is_editing { active_edit } else { None },
            budget,
            env.theme,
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

    let visible_h = inner.height as usize;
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
        inner,
    );
}

fn group_header(title: &str, hint: &str, budget: usize, theme: Theme) -> Line<'static> {
    let base = format!("── {title} ");
    let base_len = base.chars().count();
    let hint_text = format!(" ({hint})");
    if budget > base_len + hint_text.chars().count() + 2 {
        let rule_len = budget - base_len - hint_text.chars().count();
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

fn push_editable_field_lines(
    lines: &mut Vec<Line<'static>>,
    field: TrackEditField,
    display_val: &str,
    focused_row: bool,
    active_edit: Option<&TrackFieldEditState>,
    budget: usize,
    theme: Theme,
) {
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
                        truncate_end_graphemes(&format!("  → {clean}"), budget),
                        theme.status_warning,
                    )));
                    lines.push(Line::from(Span::styled(
                        truncate_end_graphemes(
                            &format!("  {bytes}/{MAX_CANONICAL_FILENAME_BYTES}B · sanitized"),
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
                        if bytes > 160 {
                            theme.status_warning
                        } else {
                            theme.ink_muted
                        },
                    )));
                }
            }
        }

        if let Some(err) = &edit.error {
            lines.push(Line::from(Span::styled(
                truncate_end_graphemes(&format!("  {} {err}", glyphs::WARN), budget),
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
