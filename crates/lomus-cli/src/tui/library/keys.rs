use super::batch::{
    BatchActionRow, batch_action_rows, effective_batch_membership_state, effective_shared_tag_state,
};
use super::{LibraryAction, LibraryCtx, LibraryWorkflow, surface_operation_warnings};
use crate::tui::state::{
    BatchFieldEditState, BatchTagField, Breakpoint, InputMode, LibraryData, LibraryPane, ModalKind,
    Notice, PlaylistFilterItem, SharedTagState, TextInput, TextInputKeyOutcome, TriState,
};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use lomus_core::{BatchTrackUpdate, validate_track_tag_field};
use uuid::Uuid;

impl LibraryWorkflow {
    pub(crate) fn handle_browse_key(
        &mut self,
        key: KeyEvent,
        breakpoint: Breakpoint,
        mut ctx: LibraryCtx<'_>,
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
                self.move_cursor(ctx.data, 1);
                return LibraryAction::None;
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.move_cursor(ctx.data, -1);
                return LibraryAction::None;
            }
            KeyCode::Char('d') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.move_cursor(ctx.data, 8);
                return LibraryAction::None;
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.move_cursor(ctx.data, -8);
                return LibraryAction::None;
            }
            KeyCode::PageDown => {
                self.move_cursor(ctx.data, 10);
                return LibraryAction::None;
            }
            KeyCode::PageUp => {
                self.move_cursor(ctx.data, -10);
                return LibraryAction::None;
            }
            KeyCode::Home | KeyCode::Char('g') => {
                self.jump_cursor(ctx.data, true);
                return LibraryAction::None;
            }
            KeyCode::End | KeyCode::Char('G') => {
                self.jump_cursor(ctx.data, false);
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
                *ctx.mode = InputMode::Filter;
            }
            KeyCode::Esc if !self.filter_input.value.is_empty() => {
                self.filter_input.clear();
                self.recompute_filtered_tracks(ctx.data, None);
            }
            KeyCode::Char('p') => {
                if breakpoint == Breakpoint::Narrow {
                    *ctx.mode = InputMode::ModalOverlay(ModalKind::NarrowPlaylistDrawer);
                } else {
                    self.focus = LibraryPane::Playlists;
                }
            }
            KeyCode::Char('n') => Self::open_create_playlist_modal(ctx.mode),
            KeyCode::Char('r') => self.open_rename_playlist_modal(&mut ctx),
            KeyCode::Char('d') => {
                if self.focus == LibraryPane::Inspector && self.batch_panel_active {
                    self.open_confirm_batch_tombstone_modal(ctx.data, ctx.mode);
                } else if self.focus == LibraryPane::Playlists {
                    self.open_confirm_tombstone_playlist_modal(&mut ctx);
                } else if !self.selected_track_ids.is_empty() && self.batch_panel_active {
                    self.open_confirm_batch_tombstone_modal(ctx.data, ctx.mode);
                } else if self.selected_playlist_id.is_some() {
                    self.open_confirm_tombstone_playlist_modal(&mut ctx);
                }
            }
            KeyCode::Delete => {
                if !self.selected_track_ids.is_empty() {
                    self.open_confirm_batch_tombstone_modal(ctx.data, ctx.mode);
                }
            }
            KeyCode::Char(' ') => return self.handle_space_in_browse(&mut ctx),
            KeyCode::Char('b') => self.open_batch_editor(ctx.data, breakpoint, ctx.mode),
            KeyCode::Char('c') => {
                if !self.selected_track_ids.is_empty() {
                    self.selected_track_ids.clear();
                    self.batch_panel_active = false;
                    self.batch_editor.reset();
                    if self.focus == LibraryPane::Inspector && breakpoint == Breakpoint::Medium {
                        self.focus = LibraryPane::Tracks;
                    }
                    *ctx.notice = Some(Notice::info("Selection cleared"));
                }
            }
            KeyCode::Char('a') => {
                if self.is_batch_mode() {
                    return self.apply_pending_batch_changes(&mut ctx);
                }
            }
            KeyCode::Char('i') | KeyCode::Char('e') => {
                self.open_inspector_or_focus(breakpoint, ctx.mode);
            }
            KeyCode::Enter => return self.handle_enter_in_browse(breakpoint, &mut ctx),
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
            KeyCode::Esc => Self::return_after_field_edit(mode, edit.from_drawer),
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

    pub(crate) fn handle_modal_key(
        &mut self,
        key: KeyEvent,
        modal: ModalKind,
        mut ctx: LibraryCtx<'_>,
    ) -> LibraryAction {
        let is_repeat = key.kind == KeyEventKind::Repeat;
        match modal {
            ModalKind::CreatePlaylist {
                mut input,
                mut error,
            } => match key.code {
                KeyCode::Esc if !is_repeat => *ctx.mode = InputMode::Browse,
                KeyCode::Enter if !is_repeat => {
                    if !ctx.data.initialized {
                        error = Some(
                            "Device not initialized — run lomus init or lomus pair".to_string(),
                        );
                        *ctx.mode =
                            InputMode::ModalOverlay(ModalKind::CreatePlaylist { input, error });
                        return LibraryAction::None;
                    }
                    match ctx
                        .backend
                        .open_session()
                        .and_then(|session| session.create_playlist(&input.value))
                    {
                        Ok(created) => {
                            self.selected_playlist_id = Some(created.playlist_id);
                            *ctx.mode = InputMode::Browse;
                            *ctx.notice =
                                Some(Notice::info(format!("Created Playlist '{}'", created.name)));
                            return LibraryAction::ReloadLibrary;
                        }
                        Err(err) => {
                            error = Some(err.to_string());
                            *ctx.mode =
                                InputMode::ModalOverlay(ModalKind::CreatePlaylist { input, error });
                        }
                    }
                }
                _ => {
                    let next_err = match input.handle_key(key) {
                        TextInputKeyOutcome::Edited => None,
                        TextInputKeyOutcome::MovedCursor | TextInputKeyOutcome::Ignored => error,
                    };
                    *ctx.mode = InputMode::ModalOverlay(ModalKind::CreatePlaylist {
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
                KeyCode::Esc if !is_repeat => *ctx.mode = InputMode::Browse,
                KeyCode::Enter if !is_repeat => {
                    if !ctx.data.initialized {
                        error = Some(
                            "Device not initialized — run lomus init or lomus pair".to_string(),
                        );
                        *ctx.mode = InputMode::ModalOverlay(ModalKind::RenamePlaylist {
                            playlist_id,
                            original_name,
                            input,
                            error,
                        });
                        return LibraryAction::None;
                    }
                    match ctx
                        .backend
                        .open_session()
                        .and_then(|session| session.rename_playlist(playlist_id, &input.value))
                    {
                        Ok(res) => {
                            *ctx.mode = InputMode::Browse;
                            surface_operation_warnings(
                                ctx.notice,
                                &res.warnings,
                                format!("Renamed Playlist -> '{}'", res.playlist.name),
                            );
                            return LibraryAction::ReloadLibrary;
                        }
                        Err(err) => {
                            error = Some(err.to_string());
                            *ctx.mode = InputMode::ModalOverlay(ModalKind::RenamePlaylist {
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
                    *ctx.mode = InputMode::ModalOverlay(ModalKind::RenamePlaylist {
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
                KeyCode::Esc if !is_repeat => *ctx.mode = InputMode::Browse,
                KeyCode::Tab
                | KeyCode::Left
                | KeyCode::Right
                | KeyCode::Char('h')
                | KeyCode::Char('l') => {
                    *ctx.mode = InputMode::ModalOverlay(ModalKind::ConfirmTombstonePlaylist {
                        playlist_id,
                        playlist_name,
                        membership_count,
                        orphan_count,
                        confirm_focused: !confirm_focused,
                    });
                }
                KeyCode::Enter if !is_repeat => {
                    if !confirm_focused {
                        *ctx.mode = InputMode::Browse;
                        return LibraryAction::None;
                    }
                    match ctx
                        .backend
                        .open_session()
                        .and_then(|session| session.tombstone_playlist(playlist_id))
                    {
                        Ok(warnings) => {
                            self.selected_playlist_id = None;
                            self.playlist_cursor = 0;
                            *ctx.mode = InputMode::Browse;
                            surface_operation_warnings(
                                ctx.notice,
                                &warnings,
                                format!("Moved Playlist '{playlist_name}' to Trash"),
                            );
                            return LibraryAction::ReloadLibrary;
                        }
                        Err(err) => {
                            *ctx.mode = InputMode::Browse;
                            *ctx.notice = Some(Notice::error(err.to_string()));
                        }
                    }
                }
                _ => {}
            },
            ModalKind::ConfirmBatchTombstone {
                track_ids,
                confirm_focused,
            } => match key.code {
                KeyCode::Esc if !is_repeat => *ctx.mode = InputMode::Browse,
                KeyCode::Tab
                | KeyCode::Left
                | KeyCode::Right
                | KeyCode::Char('h')
                | KeyCode::Char('l') => {
                    *ctx.mode = InputMode::ModalOverlay(ModalKind::ConfirmBatchTombstone {
                        track_ids,
                        confirm_focused: !confirm_focused,
                    });
                }
                KeyCode::Enter if !is_repeat => {
                    if !confirm_focused {
                        *ctx.mode = InputMode::Browse;
                        return LibraryAction::None;
                    }
                    match ctx.backend.open_session().and_then(|session| {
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
                            *ctx.mode = InputMode::Browse;
                            surface_operation_warnings(
                                ctx.notice,
                                &res.warnings,
                                format!("Moved {} Track(s) to .lomus/trash/", res.tracks_updated),
                            );
                            return LibraryAction::ReloadLibrary;
                        }
                        Err(err) => {
                            *ctx.mode = InputMode::Browse;
                            *ctx.notice = Some(Notice::error(err.to_string()));
                        }
                    }
                }
                _ => {}
            },
            ModalKind::NarrowPlaylistDrawer => match key.code {
                KeyCode::Esc | KeyCode::Char('p') if !is_repeat => *ctx.mode = InputMode::Browse,
                KeyCode::Char('j') | KeyCode::Down => self.move_playlist_cursor(ctx.data, 1),
                KeyCode::Char('k') | KeyCode::Up => self.move_playlist_cursor(ctx.data, -1),
                KeyCode::Enter if !is_repeat => *ctx.mode = InputMode::Browse,
                KeyCode::Char('n') if !is_repeat => Self::open_create_playlist_modal(ctx.mode),
                KeyCode::Char('r') if !is_repeat => self.open_rename_playlist_modal(&mut ctx),
                KeyCode::Char('d') if !is_repeat => {
                    self.open_confirm_tombstone_playlist_modal(&mut ctx);
                }
                _ => {}
            },
            ModalKind::DetailDrawer => match key.code {
                KeyCode::Esc | KeyCode::Char('i') | KeyCode::Char('e') if !is_repeat => {
                    *ctx.mode = InputMode::Browse;
                }
                KeyCode::Char('?') if !is_repeat => return LibraryAction::OpenHelp,
                KeyCode::Char('j') | KeyCode::Down => self.move_inspector_cursor(ctx.data, 1),
                KeyCode::Char('k') | KeyCode::Up => self.move_inspector_cursor(ctx.data, -1),
                KeyCode::Char(' ') | KeyCode::Enter if !is_repeat => {
                    return self.activate_inspector_row(&mut ctx);
                }
                KeyCode::Char('a') if !is_repeat => {
                    if self.is_batch_mode() {
                        return self.apply_pending_batch_changes(&mut ctx);
                    }
                }
                KeyCode::Char('d') | KeyCode::Delete if !is_repeat => {
                    if self.is_batch_mode() {
                        self.open_confirm_batch_tombstone_modal(ctx.data, ctx.mode);
                    }
                }
                KeyCode::Char('c') if !is_repeat => {
                    self.selected_track_ids.clear();
                    self.batch_panel_active = false;
                    self.batch_editor.reset();
                    *ctx.mode = InputMode::Browse;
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

    fn open_rename_playlist_modal(&self, ctx: &mut LibraryCtx<'_>) {
        let Some(PlaylistFilterItem::Playlist { playlist, .. }) =
            ctx.data.playlists.get(self.playlist_cursor)
        else {
            *ctx.notice = Some(Notice::info("All Tracks cannot be renamed"));
            return;
        };
        *ctx.mode = InputMode::ModalOverlay(ModalKind::RenamePlaylist {
            playlist_id: playlist.playlist_id,
            original_name: playlist.name.clone(),
            input: TextInput::new(playlist.name.clone()),
            error: None,
        });
    }

    fn open_confirm_tombstone_playlist_modal(&self, ctx: &mut LibraryCtx<'_>) {
        let Some(PlaylistFilterItem::Playlist {
            playlist,
            track_count,
        }) = ctx.data.playlists.get(self.playlist_cursor)
        else {
            *ctx.notice = Some(Notice::info("All Tracks cannot be moved to Trash"));
            return;
        };
        let pid = playlist.playlist_id;
        let orphan_count = ctx
            .data
            .tracks
            .iter()
            .filter(|tr| tr.playlist_ids.contains(&pid) && tr.playlist_ids.len() == 1)
            .count();
        *ctx.mode = InputMode::ModalOverlay(ModalKind::ConfirmTombstonePlaylist {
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

    fn handle_space_in_browse(&mut self, ctx: &mut LibraryCtx<'_>) -> LibraryAction {
        if self.focus == LibraryPane::Inspector {
            return self.activate_inspector_row(ctx);
        }
        let Some(track_id) = self.focused_track(ctx.data).map(|tr| tr.track.track_id) else {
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
        breakpoint: Breakpoint,
        ctx: &mut LibraryCtx<'_>,
    ) -> LibraryAction {
        match self.focus {
            LibraryPane::Playlists => {
                self.focus = LibraryPane::Tracks;
                LibraryAction::None
            }
            LibraryPane::Tracks => {
                self.open_inspector_or_focus(breakpoint, ctx.mode);
                LibraryAction::None
            }
            LibraryPane::Inspector => self.activate_inspector_row(ctx),
        }
    }

    fn activate_inspector_row(&mut self, ctx: &mut LibraryCtx<'_>) -> LibraryAction {
        if self.is_batch_mode() {
            return self.activate_batch_row(ctx);
        }
        let Some(track_id) = self.focused_track(ctx.data).map(|tr| tr.track.track_id) else {
            return LibraryAction::None;
        };
        let playlists: Vec<Uuid> = ctx
            .data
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

    fn activate_batch_row(&mut self, ctx: &mut LibraryCtx<'_>) -> LibraryAction {
        let rows = batch_action_rows(ctx.data);
        let Some(&row) = rows.get(self.batch_editor.cursor) else {
            return LibraryAction::None;
        };
        let from_drawer = matches!(*ctx.mode, InputMode::ModalOverlay(ModalKind::DetailDrawer));

        match row {
            BatchActionRow::Playlist(pid) => {
                let selected = self.selected_tracks(ctx.data);
                let current = effective_batch_membership_state(&selected, pid, &self.batch_editor);
                let next_on = current.next_toggle() == TriState::On;
                self.batch_editor.membership_overrides.insert(pid, next_on);
                LibraryAction::None
            }
            BatchActionRow::TagField(field) => {
                self.open_batch_field_edit(ctx.data, field, from_drawer, ctx.mode);
                LibraryAction::None
            }
            BatchActionRow::Apply => self.apply_pending_batch_changes(ctx),
            BatchActionRow::ClearSelection => {
                self.selected_track_ids.clear();
                self.batch_panel_active = false;
                self.batch_editor.reset();
                *ctx.mode = InputMode::Browse;
                LibraryAction::None
            }
            BatchActionRow::Tombstone => {
                self.open_confirm_batch_tombstone_modal(ctx.data, ctx.mode);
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

    fn apply_pending_batch_changes(&mut self, ctx: &mut LibraryCtx<'_>) -> LibraryAction {
        if !ctx.data.initialized {
            *ctx.notice = Some(Notice::error(
                "Device not initialized — run lomus init or lomus pair",
            ));
            return LibraryAction::None;
        }
        let track_ids: Vec<Uuid> = ctx
            .data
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

        match ctx
            .backend
            .open_session()
            .and_then(|session| session.batch_update_tracks(&track_ids, &update))
        {
            Ok(res) => {
                self.batch_editor.reset();
                if matches!(*ctx.mode, InputMode::ModalOverlay(ModalKind::DetailDrawer)) {
                    *ctx.mode = InputMode::Browse;
                }
                surface_operation_warnings(
                    ctx.notice,
                    &res.warnings,
                    format!("Applied batch edits to {} Track(s)", res.tracks_updated),
                );
                LibraryAction::ReloadLibrary
            }
            Err(err) => {
                *ctx.notice = Some(Notice::error(err.to_string()));
                LibraryAction::None
            }
        }
    }
}
