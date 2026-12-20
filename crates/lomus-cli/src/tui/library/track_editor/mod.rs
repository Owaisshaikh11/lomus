mod render;

pub(super) use render::render_single_track_inspector;
pub use render::{format_cover_art_spec, format_rating_display};

use super::{LibraryAction, LibraryCtx, LibraryWorkflow, surface_operation_warnings};
use crate::tui::state::{
    Breakpoint, InputMode, LibraryData, ModalKind, Notice, PlaylistFilterItem, TextInput,
    TextInputKeyOutcome, TrackEditField, TrackFieldEditState,
};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
use lomus_core::{BatchTrackUpdate, validate_track_tag_field};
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

/// Returns `true` when `candidate` collides case-insensitively with another active Track filename.
pub(super) fn has_case_collision(data: &LibraryData, track_id: Uuid, candidate: &str) -> bool {
    let needle = candidate.to_lowercase();
    data.tracks.iter().any(|tr| {
        tr.track.track_id != track_id && tr.track.canonical_filename.to_lowercase() == needle
    })
}

fn handoff_action<F>(
    local_paths: Vec<String>,
    notice: &mut Option<Notice>,
    inspector_footer: &mut Option<Notice>,
    build: F,
) -> LibraryAction
where
    F: FnOnce(Vec<String>) -> LibraryAction,
{
    if local_paths.is_empty() {
        let msg = "No local audio file found for this Track";
        *notice = Some(Notice::error(msg));
        *inspector_footer = Some(Notice::error(msg));
        LibraryAction::None
    } else {
        *inspector_footer = None;
        build(local_paths)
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
            TrackInspectorRow::ReplaceCoverArt => {
                self.inspector_footer = None;
                LibraryAction::PickCoverArt { track_id }
            }
            TrackInspectorRow::OpenInPlayer => handoff_action(
                local_paths,
                ctx.notice,
                &mut self.inspector_footer,
                |paths| LibraryAction::OpenInPlayer { local_paths: paths },
            ),
            TrackInspectorRow::ShowInFolder => handoff_action(
                local_paths,
                ctx.notice,
                &mut self.inspector_footer,
                |paths| LibraryAction::ShowInFolder { local_paths: paths },
            ),
        }
    }

    pub(super) fn trigger_open_in_player(&mut self, ctx: &mut LibraryCtx<'_>) -> LibraryAction {
        let Some(track) = self.focused_track(ctx.data) else {
            *ctx.notice = Some(Notice::info("Select a Track first"));
            return LibraryAction::None;
        };
        let local_paths = track.local_paths.clone();
        handoff_action(
            local_paths,
            ctx.notice,
            &mut self.inspector_footer,
            |paths| LibraryAction::OpenInPlayer { local_paths: paths },
        )
    }

    pub(super) fn trigger_show_in_folder(&mut self, ctx: &mut LibraryCtx<'_>) -> LibraryAction {
        let Some(track) = self.focused_track(ctx.data) else {
            *ctx.notice = Some(Notice::info("Select a Track first"));
            return LibraryAction::None;
        };
        let local_paths = track.local_paths.clone();
        handoff_action(
            local_paths,
            ctx.notice,
            &mut self.inspector_footer,
            |paths| LibraryAction::ShowInFolder { local_paths: paths },
        )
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
                self.inspector_footer = if res.warnings.is_empty() {
                    None
                } else {
                    Some(Notice::warning(res.warnings.join(" · ")))
                };
                LibraryAction::ReloadLibrary
            }
            Err(err) => {
                let msg = err.to_string();
                *ctx.notice = Some(Notice::error(msg.clone()));
                self.inspector_footer = Some(Notice::error(msg));
                LibraryAction::None
            }
        }
    }

    /// Jumps from another view (e.g. View `3` Missing Tags) straight into View `1`'s grouped
    /// Track editor focused on `track_id`, optionally opening `field` for immediate editing.
    pub(crate) fn jump_to_track_editor(
        &mut self,
        data: &LibraryData,
        track_id: Uuid,
        field: Option<TrackEditField>,
        focus_cover_art: bool,
        breakpoint: Breakpoint,
        mode: &mut InputMode,
    ) -> bool {
        if !data.tracks.iter().any(|tr| tr.track.track_id == track_id) {
            return false;
        }
        // Reset active Playlist/filter/batch state so the target Track is guaranteed visible.
        self.selected_playlist_id = None;
        self.playlist_cursor = 0;
        self.filter_input.clear();
        self.batch_panel_active = false;
        self.selected_track_ids.clear();
        self.inspector_footer = None;
        self.recompute_filtered_tracks(data, Some(track_id));

        let rows = track_inspector_rows(data);
        let target_row = if let Some(edit_field) = field {
            rows.iter().position(|r| r.edit_field() == Some(edit_field))
        } else if focus_cover_art {
            rows.iter()
                .position(|r| matches!(r, TrackInspectorRow::ReplaceCoverArt))
        } else {
            None
        };
        if let Some(pos) = target_row {
            self.inspector_playlist_cursor = pos;
        } else {
            self.inspector_playlist_cursor = 0;
        }

        self.open_inspector_or_focus(breakpoint, mode);
        if let Some(edit_field) = field {
            let from_drawer = breakpoint == Breakpoint::Medium;
            self.open_track_field_edit(data, track_id, edit_field, from_drawer, mode);
        }
        true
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
                            "Renamed to '{}' (auto-renamed to avoid duplicate)",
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
                    self.inspector_footer = if res.warnings.is_empty() {
                        None
                    } else {
                        Some(Notice::warning(res.warnings.join(" · ")))
                    };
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
                self.inspector_footer = if warnings.is_empty() {
                    None
                } else {
                    Some(Notice::warning(warnings.join(" · ")))
                };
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
