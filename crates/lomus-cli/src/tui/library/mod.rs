pub mod render;

pub use render::render_library_view;

use super::app::TuiBackend;
use super::batch::{
    BatchActionRow, batch_action_rows, effective_batch_membership_state, effective_shared_tag_state,
};
use super::state::{
    BatchEditorState, BatchFieldEditState, BatchTagField, Breakpoint, InputMode, LibraryData,
    LibraryPane, ModalKind, Notice, PlaylistFilterItem, SharedTagState, TextInput,
    TextInputKeyOutcome, TrackRow, TriState,
};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use lomus_core::{BatchTrackUpdate, validate_track_tag_field};
use std::collections::HashSet;
use uuid::Uuid;

/// Side-effect requested by [`LibraryWorkflow`] for [`super::app::TuiApp`] to execute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryAction {
    None,
    ReloadLibrary,
    OpenHelp,
}

/// Owns View 1 (Library Browser) + Morphing Batch Editor state and key handling.
#[derive(Debug, Clone)]
pub struct LibraryWorkflow {
    pub focus: LibraryPane,
    pub playlist_cursor: usize,
    pub selected_playlist_id: Option<Uuid>,
    pub filter_input: TextInput,
    pub filtered_track_indices: Vec<usize>,
    pub track_cursor: usize,
    pub selected_track_ids: HashSet<Uuid>,
    pub inspector_playlist_cursor: usize,
    pub batch_editor: BatchEditorState,
    pub batch_panel_active: bool,
}

impl Default for LibraryWorkflow {
    fn default() -> Self {
        Self {
            focus: LibraryPane::Tracks,
            playlist_cursor: 0,
            selected_playlist_id: None,
            filter_input: TextInput::default(),
            filtered_track_indices: Vec::new(),
            track_cursor: 0,
            selected_track_ids: HashSet::new(),
            inspector_playlist_cursor: 0,
            batch_editor: BatchEditorState::default(),
            batch_panel_active: false,
        }
    }
}

pub(super) fn surface_operation_warnings(
    notice: &mut Option<Notice>,
    warnings: &[String],
    ok_msg: String,
) {
    if warnings.is_empty() {
        *notice = Some(Notice::info(ok_msg));
    } else {
        *notice = Some(Notice::warning(warnings.join(" · ")));
    }
}

impl LibraryWorkflow {
    pub fn is_batch_mode(&self) -> bool {
        self.batch_panel_active && !self.selected_track_ids.is_empty()
    }

    pub fn selected_tracks<'a>(&self, data: &'a LibraryData) -> Vec<&'a TrackRow> {
        data.tracks
            .iter()
            .filter(|tr| self.selected_track_ids.contains(&tr.track.track_id))
            .collect()
    }

    pub fn focused_track<'a>(&self, data: &'a LibraryData) -> Option<&'a TrackRow> {
        self.filtered_track_indices
            .get(self.track_cursor)
            .and_then(|&idx| data.tracks.get(idx))
    }

    pub fn handle_resize(&mut self, breakpoint: Breakpoint) {
        if breakpoint == Breakpoint::Medium && self.focus == LibraryPane::Inspector {
            self.focus = LibraryPane::Tracks;
        }
    }

    pub fn apply_library_data(&mut self, data: &LibraryData, prev_track_id: Option<Uuid>) {
        let prev_playlist_id = self.selected_playlist_id;

        if let Some(pid) = prev_playlist_id {
            if let Some(idx) = data.playlists.iter().position(|item| {
                matches!(item, PlaylistFilterItem::Playlist { playlist, .. } if playlist.playlist_id == pid)
            }) {
                self.playlist_cursor = idx;
                self.selected_playlist_id = Some(pid);
            } else {
                self.playlist_cursor = 0;
                self.selected_playlist_id = None;
            }
        } else {
            self.playlist_cursor = 0;
        }

        let valid_tracks: HashSet<Uuid> = data.tracks.iter().map(|t| t.track.track_id).collect();
        self.selected_track_ids
            .retain(|id| valid_tracks.contains(id));
        if self.selected_track_ids.is_empty() {
            self.batch_panel_active = false;
            self.batch_editor.reset();
        } else if self.selected_track_ids.len() >= 2 {
            self.batch_panel_active = true;
        }

        let custom_pl_count = self.custom_playlist_count(data);
        if custom_pl_count == 0 {
            self.inspector_playlist_cursor = 0;
        } else {
            self.inspector_playlist_cursor =
                self.inspector_playlist_cursor.min(custom_pl_count - 1);
        }

        self.recompute_filtered_tracks(data, prev_track_id);
    }

    pub fn recompute_filtered_tracks(
        &mut self,
        data: &LibraryData,
        preserve_track_id: Option<Uuid>,
    ) {
        let query = self.filter_input.value.trim().to_lowercase();
        let pid_filter = self.selected_playlist_id;

        self.filtered_track_indices = data
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, tr)| {
                if let Some(pid) = pid_filter
                    && !tr.playlist_ids.contains(&pid)
                {
                    return false;
                }
                if query.is_empty() {
                    return true;
                }
                tr.track.canonical_filename.to_lowercase().contains(&query)
                    || tr
                        .tag("title")
                        .is_some_and(|v| v.to_lowercase().contains(&query))
                    || tr
                        .tag("artist")
                        .is_some_and(|v| v.to_lowercase().contains(&query))
                    || tr
                        .tag("album")
                        .is_some_and(|v| v.to_lowercase().contains(&query))
                    || tr
                        .playlist_names
                        .iter()
                        .any(|n| n.to_lowercase().contains(&query))
            })
            .map(|(i, _)| i)
            .collect();

        if self.filtered_track_indices.is_empty() {
            self.track_cursor = 0;
            return;
        }

        if let Some(tid) = preserve_track_id
            && let Some(pos) = self
                .filtered_track_indices
                .iter()
                .position(|&idx| data.tracks[idx].track.track_id == tid)
        {
            self.track_cursor = pos;
            return;
        }

        self.track_cursor = self
            .track_cursor
            .min(self.filtered_track_indices.len().saturating_sub(1));
    }

    pub fn handle_browse_key(
        &mut self,
        key: KeyEvent,
        data: &LibraryData,
        breakpoint: Breakpoint,
        mode: &mut InputMode,
        backend: &TuiBackend,
        notice: &mut Option<Notice>,
    ) -> LibraryAction {
        let is_repeat = key.kind == KeyEventKind::Repeat;

        // Library Browse navigation (repeats allowed for smooth scrolling)
        match key.code {
            KeyCode::Tab => {
                self.cycle_focus(breakpoint, true);
                return LibraryAction::None;
            }
            KeyCode::BackTab => {
                self.cycle_focus(breakpoint, false);
                return LibraryAction::None;
            }
            KeyCode::Char('h') | KeyCode::Left => {
                self.cycle_focus(breakpoint, false);
                return LibraryAction::None;
            }
            KeyCode::Char('l') | KeyCode::Right => {
                self.cycle_focus(breakpoint, true);
                return LibraryAction::None;
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.move_cursor(data, 1);
                return LibraryAction::None;
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.move_cursor(data, -1);
                return LibraryAction::None;
            }
            KeyCode::Char('d') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.move_cursor(data, 8);
                return LibraryAction::None;
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.move_cursor(data, -8);
                return LibraryAction::None;
            }
            KeyCode::PageDown => {
                self.move_cursor(data, 10);
                return LibraryAction::None;
            }
            KeyCode::PageUp => {
                self.move_cursor(data, -10);
                return LibraryAction::None;
            }
            KeyCode::Home | KeyCode::Char('g') => {
                self.jump_cursor(data, true);
                return LibraryAction::None;
            }
            KeyCode::End | KeyCode::Char('G') => {
                self.jump_cursor(data, false);
                return LibraryAction::None;
            }
            _ => {}
        }

        if is_repeat {
            return LibraryAction::None;
        }

        // Discrete Library Browse actions (KeyEventKind::Press only)
        match key.code {
            KeyCode::Char('/') => {
                self.focus = LibraryPane::Tracks;
                *mode = InputMode::Filter;
            }
            KeyCode::Esc if !self.filter_input.value.is_empty() => {
                self.filter_input.clear();
                self.recompute_filtered_tracks(data, None);
            }
            KeyCode::Char('p') => {
                if breakpoint == Breakpoint::Narrow {
                    *mode = InputMode::ModalOverlay(ModalKind::NarrowPlaylistDrawer);
                } else {
                    self.focus = LibraryPane::Playlists;
                }
            }
            KeyCode::Char('n') => Self::open_create_playlist_modal(mode),
            KeyCode::Char('r') => self.open_rename_playlist_modal(data, mode, notice),
            KeyCode::Char('d') => {
                if self.focus == LibraryPane::Inspector && self.batch_panel_active {
                    self.open_confirm_batch_tombstone_modal(data, mode);
                } else if self.focus == LibraryPane::Playlists {
                    self.open_confirm_tombstone_playlist_modal(data, mode, notice);
                } else if !self.selected_track_ids.is_empty() && self.batch_panel_active {
                    self.open_confirm_batch_tombstone_modal(data, mode);
                } else if self.selected_playlist_id.is_some() {
                    self.open_confirm_tombstone_playlist_modal(data, mode, notice);
                }
            }
            KeyCode::Delete => {
                if !self.selected_track_ids.is_empty() {
                    self.open_confirm_batch_tombstone_modal(data, mode);
                }
            }
            KeyCode::Char(' ') => {
                return self.handle_space_in_browse(data, mode, backend, notice);
            }
            KeyCode::Char('b') => self.open_batch_editor(data, breakpoint, mode),
            KeyCode::Char('c') => {
                if !self.selected_track_ids.is_empty() {
                    self.selected_track_ids.clear();
                    self.batch_panel_active = false;
                    self.batch_editor.reset();
                    if self.focus == LibraryPane::Inspector && breakpoint == Breakpoint::Medium {
                        self.focus = LibraryPane::Tracks;
                    }
                    *notice = Some(Notice::info("Selection cleared"));
                }
            }
            KeyCode::Char('a') => {
                if self.is_batch_mode() {
                    return self.apply_pending_batch_changes(data, mode, backend, notice);
                }
            }
            KeyCode::Char('i') | KeyCode::Char('e') => {
                self.open_inspector_or_focus(breakpoint, mode);
            }
            KeyCode::Enter => {
                return self.handle_enter_in_browse(data, breakpoint, mode, backend, notice);
            }
            _ => {}
        }
        LibraryAction::None
    }

    pub fn handle_filter_key(&mut self, key: KeyEvent, data: &LibraryData, mode: &mut InputMode) {
        match key.code {
            KeyCode::Esc => {
                self.filter_input.clear();
                self.recompute_filtered_tracks(data, None);
                *mode = InputMode::Browse;
            }
            KeyCode::Enter => {
                *mode = InputMode::Browse;
            }
            _ => {
                if self.filter_input.handle_key(key) == TextInputKeyOutcome::Edited {
                    self.recompute_filtered_tracks(data, None);
                }
            }
        }
    }

    pub fn handle_edit_field_key(
        &mut self,
        key: KeyEvent,
        mut edit: BatchFieldEditState,
        data: &LibraryData,
        mode: &mut InputMode,
    ) {
        match key.code {
            KeyCode::Esc => {
                Self::return_after_field_edit(mode, edit.from_drawer);
            }
            KeyCode::Enter => {
                let from_drawer = edit.from_drawer;
                match self.commit_batch_field_edit(edit) {
                    Ok(()) => Self::return_after_field_edit(mode, from_drawer),
                    Err(failed) => *mode = InputMode::EditField(failed),
                }
            }
            KeyCode::Tab | KeyCode::BackTab => {
                let forward = key.code == KeyCode::Tab;
                let from_drawer = edit.from_drawer;
                let current_field = edit.field;
                match self.commit_batch_field_edit(edit) {
                    Ok(()) => {
                        let fields = BatchTagField::ALL;
                        let pos = fields.iter().position(|&f| f == current_field).unwrap_or(0);
                        let next_pos = if forward {
                            (pos + 1) % fields.len()
                        } else {
                            (pos + fields.len() - 1) % fields.len()
                        };
                        let next_field = fields[next_pos];
                        if let Some(row_pos) = batch_action_rows(data)
                            .iter()
                            .position(|r| *r == BatchActionRow::TagField(next_field))
                        {
                            self.batch_editor.cursor = row_pos;
                        }
                        self.open_batch_field_edit(data, next_field, from_drawer, mode);
                    }
                    Err(failed) => *mode = InputMode::EditField(failed),
                }
            }
            _ => match edit.input.handle_key(key) {
                TextInputKeyOutcome::Edited => {
                    edit.error = None;
                    *mode = InputMode::EditField(edit);
                }
                TextInputKeyOutcome::MovedCursor | TextInputKeyOutcome::Ignored => {
                    *mode = InputMode::EditField(edit);
                }
            },
        }
    }

    pub fn handle_modal_key(
        &mut self,
        key: KeyEvent,
        modal: ModalKind,
        data: &LibraryData,
        mode: &mut InputMode,
        backend: &TuiBackend,
        notice: &mut Option<Notice>,
    ) -> LibraryAction {
        let is_repeat = key.kind == KeyEventKind::Repeat;
        match modal {
            ModalKind::CreatePlaylist {
                mut input,
                mut error,
            } => match key.code {
                KeyCode::Esc if !is_repeat => *mode = InputMode::Browse,
                KeyCode::Enter if !is_repeat => {
                    if !data.initialized {
                        error = Some(
                            "Device not initialized — run lomus init or lomus pair".to_string(),
                        );
                        *mode = InputMode::ModalOverlay(ModalKind::CreatePlaylist { input, error });
                        return LibraryAction::None;
                    }
                    match backend
                        .open_session()
                        .and_then(|session| session.create_playlist(&input.value))
                    {
                        Ok(created) => {
                            self.selected_playlist_id = Some(created.playlist_id);
                            *mode = InputMode::Browse;
                            *notice =
                                Some(Notice::info(format!("Created Playlist '{}'", created.name)));
                            return LibraryAction::ReloadLibrary;
                        }
                        Err(err) => {
                            error = Some(err.to_string());
                            *mode =
                                InputMode::ModalOverlay(ModalKind::CreatePlaylist { input, error });
                        }
                    }
                }
                _ => {
                    let next_err = match input.handle_key(key) {
                        TextInputKeyOutcome::Edited => None,
                        TextInputKeyOutcome::MovedCursor | TextInputKeyOutcome::Ignored => error,
                    };
                    *mode = InputMode::ModalOverlay(ModalKind::CreatePlaylist {
                        input,
                        error: next_err,
                    });
                }
            },
            ModalKind::RenamePlaylist {
                playlist_id,
                original_name,
                mut input,
                mut error,
            } => match key.code {
                KeyCode::Esc if !is_repeat => *mode = InputMode::Browse,
                KeyCode::Enter if !is_repeat => {
                    if !data.initialized {
                        error = Some(
                            "Device not initialized — run lomus init or lomus pair".to_string(),
                        );
                        *mode = InputMode::ModalOverlay(ModalKind::RenamePlaylist {
                            playlist_id,
                            original_name,
                            input,
                            error,
                        });
                        return LibraryAction::None;
                    }
                    match backend
                        .open_session()
                        .and_then(|session| session.rename_playlist(playlist_id, &input.value))
                    {
                        Ok(res) => {
                            *mode = InputMode::Browse;
                            surface_operation_warnings(
                                notice,
                                &res.warnings,
                                format!("Renamed Playlist -> '{}'", res.playlist.name),
                            );
                            return LibraryAction::ReloadLibrary;
                        }
                        Err(err) => {
                            error = Some(err.to_string());
                            *mode = InputMode::ModalOverlay(ModalKind::RenamePlaylist {
                                playlist_id,
                                original_name,
                                input,
                                error,
                            });
                        }
                    }
                }
                _ => {
                    let next_err = match input.handle_key(key) {
                        TextInputKeyOutcome::Edited => None,
                        TextInputKeyOutcome::MovedCursor | TextInputKeyOutcome::Ignored => error,
                    };
                    *mode = InputMode::ModalOverlay(ModalKind::RenamePlaylist {
                        playlist_id,
                        original_name,
                        input,
                        error: next_err,
                    });
                }
            },
            ModalKind::ConfirmTombstonePlaylist {
                playlist_id,
                playlist_name,
                membership_count,
                orphan_count,
                confirm_focused,
            } => match key.code {
                KeyCode::Esc if !is_repeat => *mode = InputMode::Browse,
                KeyCode::Tab
                | KeyCode::Left
                | KeyCode::Right
                | KeyCode::Char('h')
                | KeyCode::Char('l') => {
                    *mode = InputMode::ModalOverlay(ModalKind::ConfirmTombstonePlaylist {
                        playlist_id,
                        playlist_name,
                        membership_count,
                        orphan_count,
                        confirm_focused: !confirm_focused,
                    });
                }
                KeyCode::Enter if !is_repeat => {
                    if !confirm_focused {
                        *mode = InputMode::Browse;
                        return LibraryAction::None;
                    }
                    match backend
                        .open_session()
                        .and_then(|session| session.tombstone_playlist(playlist_id))
                    {
                        Ok(warnings) => {
                            self.selected_playlist_id = None;
                            self.playlist_cursor = 0;
                            *mode = InputMode::Browse;
                            surface_operation_warnings(
                                notice,
                                &warnings,
                                format!("Moved Playlist '{playlist_name}' to Trash"),
                            );
                            return LibraryAction::ReloadLibrary;
                        }
                        Err(err) => {
                            *mode = InputMode::Browse;
                            *notice = Some(Notice::error(err.to_string()));
                        }
                    }
                }
                _ => {}
            },
            ModalKind::ConfirmBatchTombstone {
                track_ids,
                confirm_focused,
            } => match key.code {
                KeyCode::Esc if !is_repeat => *mode = InputMode::Browse,
                KeyCode::Tab
                | KeyCode::Left
                | KeyCode::Right
                | KeyCode::Char('h')
                | KeyCode::Char('l') => {
                    *mode = InputMode::ModalOverlay(ModalKind::ConfirmBatchTombstone {
                        track_ids,
                        confirm_focused: !confirm_focused,
                    });
                }
                KeyCode::Enter if !is_repeat => {
                    if !confirm_focused {
                        *mode = InputMode::Browse;
                        return LibraryAction::None;
                    }
                    match backend.open_session().and_then(|session| {
                        session.batch_update_tracks(
                            &track_ids,
                            &BatchTrackUpdate {
                                tombstone: true,
                                ..BatchTrackUpdate::default()
                            },
                        )
                    }) {
                        Ok(res) => {
                            self.selected_track_ids.clear();
                            self.batch_panel_active = false;
                            self.batch_editor.reset();
                            *mode = InputMode::Browse;
                            surface_operation_warnings(
                                notice,
                                &res.warnings,
                                format!("Moved {} Track(s) to .lomus/trash/", res.tracks_updated),
                            );
                            return LibraryAction::ReloadLibrary;
                        }
                        Err(err) => {
                            *mode = InputMode::Browse;
                            *notice = Some(Notice::error(err.to_string()));
                        }
                    }
                }
                _ => {}
            },
            ModalKind::NarrowPlaylistDrawer => match key.code {
                KeyCode::Esc | KeyCode::Char('p') if !is_repeat => *mode = InputMode::Browse,
                KeyCode::Char('j') | KeyCode::Down => self.move_playlist_cursor(data, 1),
                KeyCode::Char('k') | KeyCode::Up => self.move_playlist_cursor(data, -1),
                KeyCode::Enter if !is_repeat => *mode = InputMode::Browse,
                KeyCode::Char('n') if !is_repeat => Self::open_create_playlist_modal(mode),
                KeyCode::Char('r') if !is_repeat => {
                    self.open_rename_playlist_modal(data, mode, notice);
                }
                KeyCode::Char('d') if !is_repeat => {
                    self.open_confirm_tombstone_playlist_modal(data, mode, notice);
                }
                _ => {}
            },
            ModalKind::DetailDrawer => match key.code {
                KeyCode::Esc | KeyCode::Char('i') | KeyCode::Char('e') if !is_repeat => {
                    *mode = InputMode::Browse;
                }
                KeyCode::Char('?') if !is_repeat => return LibraryAction::OpenHelp,
                KeyCode::Char('j') | KeyCode::Down => self.move_inspector_cursor(data, 1),
                KeyCode::Char('k') | KeyCode::Up => self.move_inspector_cursor(data, -1),
                KeyCode::Char(' ') | KeyCode::Enter if !is_repeat => {
                    return self.activate_inspector_row(data, mode, backend, notice);
                }
                KeyCode::Char('a') if !is_repeat => {
                    if self.is_batch_mode() {
                        return self.apply_pending_batch_changes(data, mode, backend, notice);
                    }
                }
                KeyCode::Char('d') | KeyCode::Delete if !is_repeat => {
                    if self.is_batch_mode() {
                        self.open_confirm_batch_tombstone_modal(data, mode);
                    }
                }
                KeyCode::Char('c') if !is_repeat => {
                    self.selected_track_ids.clear();
                    self.batch_panel_active = false;
                    self.batch_editor.reset();
                    *mode = InputMode::Browse;
                }
                _ => {}
            },
            ModalKind::Help { .. }
            | ModalKind::ConfirmSeedReconcile { .. }
            | ModalKind::ConfirmCancelSync { .. } => {}
        }
        LibraryAction::None
    }

    fn commit_batch_field_edit(
        &mut self,
        mut edit: BatchFieldEditState,
    ) -> Result<(), BatchFieldEditState> {
        let trimmed = edit.input.value.trim();
        let candidate = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        };
        if let Err(err) = validate_track_tag_field(edit.field.key(), candidate) {
            edit.error = Some(err);
            return Err(edit);
        }
        self.batch_editor
            .tag_overrides
            .insert(edit.field, candidate.map(str::to_string));
        Ok(())
    }

    fn return_after_field_edit(mode: &mut InputMode, from_drawer: bool) {
        *mode = if from_drawer {
            InputMode::ModalOverlay(ModalKind::DetailDrawer)
        } else {
            InputMode::Browse
        };
    }

    fn open_create_playlist_modal(mode: &mut InputMode) {
        *mode = InputMode::ModalOverlay(ModalKind::CreatePlaylist {
            input: TextInput::default(),
            error: None,
        });
    }

    fn open_rename_playlist_modal(
        &self,
        data: &LibraryData,
        mode: &mut InputMode,
        notice: &mut Option<Notice>,
    ) {
        let Some(PlaylistFilterItem::Playlist { playlist, .. }) =
            data.playlists.get(self.playlist_cursor)
        else {
            *notice = Some(Notice::info("All Tracks cannot be renamed"));
            return;
        };
        *mode = InputMode::ModalOverlay(ModalKind::RenamePlaylist {
            playlist_id: playlist.playlist_id,
            original_name: playlist.name.clone(),
            input: TextInput::new(playlist.name.clone()),
            error: None,
        });
    }

    fn open_confirm_tombstone_playlist_modal(
        &self,
        data: &LibraryData,
        mode: &mut InputMode,
        notice: &mut Option<Notice>,
    ) {
        let Some(PlaylistFilterItem::Playlist {
            playlist,
            track_count,
        }) = data.playlists.get(self.playlist_cursor)
        else {
            *notice = Some(Notice::info("All Tracks cannot be moved to Trash"));
            return;
        };
        let pid = playlist.playlist_id;
        let orphan_count = data
            .tracks
            .iter()
            .filter(|tr| tr.playlist_ids.contains(&pid) && tr.playlist_ids.len() == 1)
            .count();
        *mode = InputMode::ModalOverlay(ModalKind::ConfirmTombstonePlaylist {
            playlist_id: pid,
            playlist_name: playlist.name.clone(),
            membership_count: *track_count,
            orphan_count,
            confirm_focused: false, // Safety-critical default: Cancel focused
        });
    }

    fn open_confirm_batch_tombstone_modal(&self, data: &LibraryData, mode: &mut InputMode) {
        let mut ids: Vec<Uuid> = data
            .tracks
            .iter()
            .filter(|tr| self.selected_track_ids.contains(&tr.track.track_id))
            .map(|tr| tr.track.track_id)
            .collect();
        if ids.is_empty() {
            return;
        }
        ids.sort();
        *mode = InputMode::ModalOverlay(ModalKind::ConfirmBatchTombstone {
            track_ids: ids,
            confirm_focused: false, // Safety-critical default: Cancel focused
        });
    }

    fn open_inspector_or_focus(&mut self, breakpoint: Breakpoint, mode: &mut InputMode) {
        if breakpoint == Breakpoint::Medium {
            *mode = InputMode::ModalOverlay(ModalKind::DetailDrawer);
        } else {
            self.focus = LibraryPane::Inspector;
        }
    }

    fn open_batch_editor(
        &mut self,
        data: &LibraryData,
        breakpoint: Breakpoint,
        mode: &mut InputMode,
    ) {
        if self.selected_track_ids.is_empty() {
            if let Some(tr) = self.focused_track(data) {
                let id = tr.track.track_id;
                self.selected_track_ids.insert(id);
            } else {
                return;
            }
        }
        self.batch_panel_active = true;
        if breakpoint == Breakpoint::Medium {
            *mode = InputMode::ModalOverlay(ModalKind::DetailDrawer);
        } else {
            self.focus = LibraryPane::Inspector;
        }
    }

    fn cycle_focus(&mut self, breakpoint: Breakpoint, forward: bool) {
        let order: &[LibraryPane] = match breakpoint {
            Breakpoint::Wide | Breakpoint::Narrow => &[
                LibraryPane::Playlists,
                LibraryPane::Tracks,
                LibraryPane::Inspector,
            ],
            Breakpoint::Medium => &[LibraryPane::Playlists, LibraryPane::Tracks],
            Breakpoint::TooSmall => &[LibraryPane::Tracks],
        };
        let pos = order.iter().position(|&p| p == self.focus).unwrap_or(0);
        let next = if forward {
            (pos + 1) % order.len()
        } else {
            (pos + order.len() - 1) % order.len()
        };
        self.focus = order[next];
    }

    fn move_cursor(&mut self, data: &LibraryData, delta: isize) {
        match self.focus {
            LibraryPane::Playlists => self.move_playlist_cursor(data, delta),
            LibraryPane::Tracks => self.move_track_cursor(delta),
            LibraryPane::Inspector => self.move_inspector_cursor(data, delta),
        }
    }

    fn jump_cursor(&mut self, data: &LibraryData, top: bool) {
        match self.focus {
            LibraryPane::Playlists => {
                if !data.playlists.is_empty() {
                    let target = if top { 0 } else { data.playlists.len() - 1 };
                    self.set_playlist_cursor(data, target);
                }
            }
            LibraryPane::Tracks => {
                if !self.filtered_track_indices.is_empty() {
                    self.track_cursor = if top {
                        0
                    } else {
                        self.filtered_track_indices.len() - 1
                    };
                }
            }
            LibraryPane::Inspector => {
                let len = self.inspector_row_count(data);
                if len > 0 {
                    let target = if top { 0 } else { len - 1 };
                    self.set_inspector_cursor(target);
                }
            }
        }
    }

    fn move_playlist_cursor(&mut self, data: &LibraryData, delta: isize) {
        let len = data.playlists.len();
        if len == 0 {
            return;
        }
        let next = (self.playlist_cursor as isize + delta).clamp(0, len as isize - 1) as usize;
        self.set_playlist_cursor(data, next);
    }

    fn set_playlist_cursor(&mut self, data: &LibraryData, idx: usize) {
        self.playlist_cursor = idx;
        self.selected_playlist_id = match data.playlists.get(idx) {
            Some(PlaylistFilterItem::Playlist { playlist, .. }) => Some(playlist.playlist_id),
            _ => None,
        };
        self.track_cursor = 0;
        self.recompute_filtered_tracks(data, None);
    }

    fn move_track_cursor(&mut self, delta: isize) {
        let len = self.filtered_track_indices.len();
        if len == 0 {
            return;
        }
        self.track_cursor =
            (self.track_cursor as isize + delta).clamp(0, len as isize - 1) as usize;
    }

    fn move_inspector_cursor(&mut self, data: &LibraryData, delta: isize) {
        let len = self.inspector_row_count(data);
        if len == 0 {
            return;
        }
        let current = self.inspector_cursor();
        let next = (current as isize + delta).clamp(0, len as isize - 1) as usize;
        self.set_inspector_cursor(next);
    }

    fn inspector_row_count(&self, data: &LibraryData) -> usize {
        if self.is_batch_mode() {
            batch_action_rows(data).len()
        } else {
            self.custom_playlist_count(data)
        }
    }

    fn inspector_cursor(&self) -> usize {
        if self.is_batch_mode() {
            self.batch_editor.cursor
        } else {
            self.inspector_playlist_cursor
        }
    }

    fn set_inspector_cursor(&mut self, idx: usize) {
        if self.is_batch_mode() {
            self.batch_editor.cursor = idx;
        } else {
            self.inspector_playlist_cursor = idx;
        }
    }

    fn custom_playlist_count(&self, data: &LibraryData) -> usize {
        data.playlists
            .iter()
            .filter(|p| matches!(p, PlaylistFilterItem::Playlist { .. }))
            .count()
    }

    fn handle_space_in_browse(
        &mut self,
        data: &LibraryData,
        mode: &mut InputMode,
        backend: &TuiBackend,
        notice: &mut Option<Notice>,
    ) -> LibraryAction {
        if self.focus == LibraryPane::Inspector {
            return self.activate_inspector_row(data, mode, backend, notice);
        }
        let Some(track_id) = self.focused_track(data).map(|tr| tr.track.track_id) else {
            return LibraryAction::None;
        };
        if !self.selected_track_ids.remove(&track_id) {
            self.selected_track_ids.insert(track_id);
        }
        if self.selected_track_ids.is_empty() {
            self.batch_panel_active = false;
            self.batch_editor.reset();
        } else if self.selected_track_ids.len() >= 2 {
            self.batch_panel_active = true;
        }
        LibraryAction::None
    }

    fn handle_enter_in_browse(
        &mut self,
        data: &LibraryData,
        breakpoint: Breakpoint,
        mode: &mut InputMode,
        backend: &TuiBackend,
        notice: &mut Option<Notice>,
    ) -> LibraryAction {
        match self.focus {
            LibraryPane::Playlists => {
                self.focus = LibraryPane::Tracks;
                LibraryAction::None
            }
            LibraryPane::Tracks => {
                self.open_inspector_or_focus(breakpoint, mode);
                LibraryAction::None
            }
            LibraryPane::Inspector => self.activate_inspector_row(data, mode, backend, notice),
        }
    }

    fn activate_inspector_row(
        &mut self,
        data: &LibraryData,
        mode: &mut InputMode,
        backend: &TuiBackend,
        notice: &mut Option<Notice>,
    ) -> LibraryAction {
        if self.is_batch_mode() {
            return self.activate_batch_row(data, mode, backend, notice);
        }
        let Some(track_id) = self.focused_track(data).map(|tr| tr.track.track_id) else {
            return LibraryAction::None;
        };
        let playlists: Vec<Uuid> = data
            .playlists
            .iter()
            .filter_map(|p| match p {
                PlaylistFilterItem::Playlist { playlist, .. } => Some(playlist.playlist_id),
                _ => None,
            })
            .collect();
        let Some(&playlist_id) = playlists.get(self.inspector_playlist_cursor) else {
            return LibraryAction::None;
        };
        let currently_member = self
            .focused_track(data)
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

        match backend
            .open_session()
            .and_then(|session| session.batch_update_tracks(&[track_id], &update))
        {
            Ok(res) => {
                let ok_msg = if currently_member {
                    "Removed Playlist Membership".to_string()
                } else {
                    "Added Playlist Membership".to_string()
                };
                surface_operation_warnings(notice, &res.warnings, ok_msg);
                LibraryAction::ReloadLibrary
            }
            Err(err) => {
                *notice = Some(Notice::error(err.to_string()));
                LibraryAction::None
            }
        }
    }

    fn activate_batch_row(
        &mut self,
        data: &LibraryData,
        mode: &mut InputMode,
        backend: &TuiBackend,
        notice: &mut Option<Notice>,
    ) -> LibraryAction {
        let rows = batch_action_rows(data);
        let Some(&row) = rows.get(self.batch_editor.cursor) else {
            return LibraryAction::None;
        };
        let from_drawer = matches!(mode, InputMode::ModalOverlay(ModalKind::DetailDrawer));

        match row {
            BatchActionRow::Playlist(pid) => {
                let selected = self.selected_tracks(data);
                let current = effective_batch_membership_state(&selected, pid, &self.batch_editor);
                let next_on = current.next_toggle() == TriState::On;
                self.batch_editor.membership_overrides.insert(pid, next_on);
                LibraryAction::None
            }
            BatchActionRow::TagField(field) => {
                self.open_batch_field_edit(data, field, from_drawer, mode);
                LibraryAction::None
            }
            BatchActionRow::Apply => self.apply_pending_batch_changes(data, mode, backend, notice),
            BatchActionRow::ClearSelection => {
                self.selected_track_ids.clear();
                self.batch_panel_active = false;
                self.batch_editor.reset();
                *mode = InputMode::Browse;
                LibraryAction::None
            }
            BatchActionRow::Tombstone => {
                self.open_confirm_batch_tombstone_modal(data, mode);
                LibraryAction::None
            }
        }
    }

    fn open_batch_field_edit(
        &self,
        data: &LibraryData,
        field: BatchTagField,
        from_drawer: bool,
        mode: &mut InputMode,
    ) {
        let selected = self.selected_tracks(data);
        let initial = match effective_shared_tag_state(&selected, field, &self.batch_editor) {
            SharedTagState::Uniform(v) => v,
            SharedTagState::Empty | SharedTagState::Mixed => String::new(),
        };
        *mode = InputMode::EditField(BatchFieldEditState {
            field,
            input: TextInput::new(initial),
            error: None,
            from_drawer,
        });
    }

    fn apply_pending_batch_changes(
        &mut self,
        data: &LibraryData,
        mode: &mut InputMode,
        backend: &TuiBackend,
        notice: &mut Option<Notice>,
    ) -> LibraryAction {
        if !data.initialized {
            *notice = Some(Notice::error(
                "Device not initialized — run lomus init or lomus pair",
            ));
            return LibraryAction::None;
        }
        let track_ids: Vec<Uuid> = data
            .tracks
            .iter()
            .filter(|tr| self.selected_track_ids.contains(&tr.track.track_id))
            .map(|tr| tr.track.track_id)
            .collect();
        if track_ids.is_empty() {
            return LibraryAction::None;
        }

        let mut add_ids = Vec::new();
        let mut remove_ids = Vec::new();
        for (&pid, &want) in &self.batch_editor.membership_overrides {
            if want {
                add_ids.push(pid);
            } else {
                remove_ids.push(pid);
            }
        }

        let tag_pairs: Vec<(&'static str, Option<&str>)> = BatchTagField::ALL
            .iter()
            .filter_map(|field| {
                self.batch_editor
                    .tag_overrides
                    .get(field)
                    .map(|val| (field.key(), val.as_deref()))
            })
            .collect();

        let update = BatchTrackUpdate {
            add_playlist_ids: &add_ids,
            remove_playlist_ids: &remove_ids,
            tag_updates: &tag_pairs,
            tombstone: false,
        };

        match backend
            .open_session()
            .and_then(|session| session.batch_update_tracks(&track_ids, &update))
        {
            Ok(res) => {
                self.batch_editor.reset();
                if matches!(mode, InputMode::ModalOverlay(ModalKind::DetailDrawer)) {
                    *mode = InputMode::Browse;
                }
                surface_operation_warnings(
                    notice,
                    &res.warnings,
                    format!("Applied batch edits to {} Track(s)", res.tracks_updated),
                );
                LibraryAction::ReloadLibrary
            }
            Err(err) => {
                *notice = Some(Notice::error(err.to_string()));
                LibraryAction::None
            }
        }
    }
}
