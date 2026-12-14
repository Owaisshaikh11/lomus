use super::batch::{
    BatchActionRow, batch_action_rows, effective_batch_membership_state, effective_shared_tag_state,
};
use super::library::LibraryRenderCtx;
use super::shell::{ShellRenderState, render_app_frame};
use super::state::{
    ActiveView, BatchEditorState, BatchFieldEditState, BatchTagField, Breakpoint, InputMode,
    LibraryData, LibraryPane, ModalKind, PlaylistFilterItem, SharedTagState, TextInput, TrackRow,
};
use super::theme::Theme;
use crossterm::event::{Event, EventStream, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use futures::StreamExt;
use lomus_core::{
    BatchTrackUpdate, CatalogRemote, CoreError, CredentialStore, DeviceDiscovery, FsOps,
    LocalStore, RealFsOps, SessionAdapters, SyncMode, SyncSession, validate_track_tag_field,
};
use ratatui::Frame;
use std::collections::HashSet;
use std::sync::Arc;
use tokio::sync::mpsc;
use uuid::Uuid;

/// Backend service adapters powering both live `lomus` runs and deterministic `TestBackend` harnesses.
#[derive(Clone)]
pub struct TuiBackend {
    pub store: LocalStore,
    pub credentials: Arc<dyn CredentialStore>,
    pub fs_ops: Arc<dyn FsOps>,
    pub remote_override: Option<Arc<dyn CatalogRemote>>,
    pub discovery_override: Option<Arc<dyn DeviceDiscovery>>,
}

impl TuiBackend {
    pub fn from_store(store: LocalStore, credentials: Arc<dyn CredentialStore>) -> Self {
        Self {
            store,
            credentials,
            fs_ops: Arc::new(RealFsOps),
            remote_override: None,
            discovery_override: None,
        }
    }

    /// Loads active outbox-overlaid catalog snapshot and device summary from SQLite.
    pub fn load_library_data(&self) -> Result<LibraryData, CoreError> {
        let device_id = self.store.get_device_id()?;
        let server_url = self.store.get_server_url()?;
        let library_root = self.store.get_library_root()?;
        let initialized = device_id.is_some() && library_root.is_some();
        let sync_mode = self.store.get_sync_mode().unwrap_or(SyncMode::LocalOnly);
        let last_pulled_seq = self.store.get_last_pulled_seq()?;
        let pending_outbox_count = self.store.pending_outbox()?.len();
        let pending_fs_ops_count = self.store.list_pending_fs_ops()?.len();
        let local_trash_count = self.store.list_local_trash()?.len();
        let hygiene_summary = self.store.query_hygiene_summary().unwrap_or_default();
        let snapshot = self.store.effective_library_snapshot()?;
        let local_files = self.store.list_local_files()?;

        Ok(LibraryData::from_parts(super::state::LibraryDataParts {
            initialized,
            device_id,
            server_url,
            library_root,
            sync_mode,
            last_pulled_seq,
            pending_outbox_count,
            pending_fs_ops_count,
            local_trash_count,
            hygiene_summary,
            snapshot,
            local_files: &local_files,
        }))
    }

    fn open_session(&self) -> Result<SyncSession, CoreError> {
        let adapters = SessionAdapters {
            remote: self.remote_override.clone(),
            fs_ops: self.fs_ops.clone(),
            discovery: self
                .discovery_override
                .clone()
                .unwrap_or_else(|| SessionAdapters::default().discovery),
            ..SessionAdapters::default()
        };
        SyncSession::open_with(self.store.clone(), self.credentials.clone(), adapters)
    }

    pub async fn run_sync(&self) -> Result<String, CoreError> {
        let session = self.open_session()?;
        let summary = session.sync().await?;
        let blobs =
            summary.staged_blobs + summary.downloaded_tracks + summary.downloaded_cover_arts;
        Ok(format!(
            "Synced: pushed {}, pulled {}, transferred {} blob(s)",
            summary.pushed_mutations, summary.pulled_deltas, blobs
        ))
    }
}

/// Asynchronous response emitted by background tasks toward [`TuiApp`].
#[derive(Debug)]
pub enum AppMessage {
    SnapshotLoaded {
        request_id: u64,
        result: Result<LibraryData, String>,
    },
    SyncFinished {
        request_id: u64,
        result: Result<String, String>,
        refreshed: Result<LibraryData, String>,
    },
}

/// Side-effect commands dispatched asynchronously by the pure TEA update step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppEffect {
    ReloadSnapshot { request_id: u64 },
    RunSync { request_id: u64 },
}

/// Pure Elm-Architecture model for the Desktop TUI.
pub struct TuiApp {
    pub backend: TuiBackend,
    pub theme: Theme,
    pub active_view: ActiveView,
    pub breakpoint: Breakpoint,
    pub focus: LibraryPane,
    pub mode: InputMode,
    pub data: LibraryData,
    pub playlist_cursor: usize,
    pub selected_playlist_id: Option<Uuid>,
    pub filter_input: TextInput,
    pub filtered_track_indices: Vec<usize>,
    pub track_cursor: usize,
    pub selected_track_ids: HashSet<Uuid>,
    pub inspector_playlist_cursor: usize,
    pub batch_editor: BatchEditorState,
    pub batch_panel_active: bool,
    pub latest_snapshot_req_id: u64,
    pub next_request_id: u64,
    pub sync_in_flight_req_id: Option<u64>,
    pub notice: Option<(String, bool)>,
    pub should_quit: bool,
    saved_mode_before_help: Option<Box<InputMode>>,
    saved_focus_before_help: Option<LibraryPane>,
}

impl TuiApp {
    /// Initializes `TuiApp` synchronously loading the initial `LibrarySnapshot`.
    pub fn new(
        backend: TuiBackend,
        theme: Theme,
        width: u16,
        height: u16,
    ) -> Result<Self, CoreError> {
        let data = backend.load_library_data()?;
        let mut app = Self {
            backend,
            theme,
            active_view: ActiveView::Library,
            breakpoint: Breakpoint::from_size(width, height),
            focus: LibraryPane::Tracks,
            mode: InputMode::Browse,
            data,
            playlist_cursor: 0,
            selected_playlist_id: None,
            filter_input: TextInput::default(),
            filtered_track_indices: Vec::new(),
            track_cursor: 0,
            selected_track_ids: HashSet::new(),
            inspector_playlist_cursor: 0,
            batch_editor: BatchEditorState::default(),
            batch_panel_active: false,
            latest_snapshot_req_id: 0,
            next_request_id: 1,
            sync_in_flight_req_id: None,
            notice: None,
            should_quit: false,
            saved_mode_before_help: None,
            saved_focus_before_help: None,
        };
        app.recompute_filtered_tracks(None);
        Ok(app)
    }

    /// Updates layout breakpoint on terminal resize without discarding state.
    pub fn handle_resize(&mut self, width: u16, height: u16) {
        self.breakpoint = Breakpoint::from_size(width, height);
        if self.breakpoint == Breakpoint::Narrow && self.focus == LibraryPane::Playlists {
            self.focus = LibraryPane::Tracks;
        }
        if self.breakpoint != Breakpoint::Wide && self.focus == LibraryPane::Inspector {
            self.focus = LibraryPane::Tracks;
        }
    }

    /// Renders a single complete frame onto any `ratatui` backend (`CrosstermBackend` or `TestBackend`).
    pub fn render(&self, frame: &mut Frame<'_>) {
        let area = frame.area();
        let bp = Breakpoint::from_size(area.width, area.height);
        let notice = self
            .notice
            .as_ref()
            .map(|(msg, is_err)| (msg.as_str(), *is_err));
        let shell_state = ShellRenderState {
            active_view: self.active_view,
            library: LibraryRenderCtx {
                data: &self.data,
                breakpoint: bp,
                focus: self.focus,
                mode: &self.mode,
                playlist_cursor: self.playlist_cursor,
                filtered_track_indices: &self.filtered_track_indices,
                track_cursor: self.track_cursor,
                filter_query: &self.filter_input.value,
                selected_track_ids: &self.selected_track_ids,
                inspector_playlist_cursor: self.inspector_playlist_cursor,
                batch_editor: &self.batch_editor,
                batch_panel_active: self.batch_panel_active,
                theme: self.theme,
            },
            sync_in_flight: self.sync_in_flight_req_id.is_some(),
            notice,
        };
        render_app_frame(frame, &shell_state);
    }

    /// Applies an asynchronous [`AppMessage`], discarding stale `request_id` responses.
    pub fn apply_message(&mut self, msg: AppMessage) {
        match msg {
            AppMessage::SnapshotLoaded { request_id, result } => {
                if request_id < self.latest_snapshot_req_id {
                    return;
                }
                self.latest_snapshot_req_id = request_id;
                match result {
                    Ok(new_data) => self.apply_library_data(new_data),
                    Err(err) => self.notice = Some((err, true)),
                }
            }
            AppMessage::SyncFinished {
                request_id,
                result,
                refreshed,
            } => {
                if self.sync_in_flight_req_id != Some(request_id) {
                    return;
                }
                self.sync_in_flight_req_id = None;
                match refreshed {
                    Ok(new_data) => self.apply_library_data(new_data),
                    Err(err) => {
                        self.notice = Some((err, true));
                        return;
                    }
                }
                match result {
                    Ok(summary) => self.notice = Some((summary, false)),
                    Err(err) => self.notice = Some((format!("Sync error: {err}"), true)),
                }
            }
        }
    }

    /// Reloads snapshot data synchronously (used immediately after local disk mutations).
    pub fn reload_now(&mut self) {
        let req = self.alloc_request_id();
        self.latest_snapshot_req_id = req;
        match self.backend.load_library_data() {
            Ok(data) => self.apply_library_data(data),
            Err(err) => self.notice = Some((err.to_string(), true)),
        }
    }

    fn alloc_request_id(&mut self) -> u64 {
        let id = self.next_request_id;
        self.next_request_id += 1;
        id
    }

    pub fn apply_library_data(&mut self, new_data: LibraryData) {
        let prev_playlist_id = self.selected_playlist_id;
        let prev_track_id = self.focused_track().map(|tr| tr.track.track_id);

        self.data = new_data;

        if let Some(pid) = prev_playlist_id {
            if let Some(idx) = self.data.playlists.iter().position(|item| {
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

        let valid_tracks: HashSet<Uuid> =
            self.data.tracks.iter().map(|t| t.track.track_id).collect();
        self.selected_track_ids
            .retain(|id| valid_tracks.contains(id));
        if self.selected_track_ids.is_empty() {
            self.batch_panel_active = false;
            self.batch_editor.reset();
        } else if self.selected_track_ids.len() >= 2 {
            self.batch_panel_active = true;
        }

        let custom_pl_count = self.custom_playlist_count();
        if custom_pl_count == 0 {
            self.inspector_playlist_cursor = 0;
        } else {
            self.inspector_playlist_cursor =
                self.inspector_playlist_cursor.min(custom_pl_count - 1);
        }

        self.recompute_filtered_tracks(prev_track_id);
    }

    /// Processes a single crossterm [`KeyEvent`] and returns any async side-effect command.
    pub fn handle_key_event(&mut self, key: KeyEvent) -> Option<AppEffect> {
        if key.kind == KeyEventKind::Release {
            return None;
        }

        // Ctrl+C exits gracefully in every mode and every screen size.
        if key.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('C'))
        {
            self.should_quit = true;
            return None;
        }

        // TooSmall screen only allows quitting (`q` / `Esc` / `Ctrl+C`).
        if self.breakpoint == Breakpoint::TooSmall {
            if key.kind == KeyEventKind::Press
                && matches!(key.code, KeyCode::Char('q') | KeyCode::Esc)
            {
                self.should_quit = true;
            }
            return None;
        }

        let current_mode = self.mode.clone();
        match current_mode {
            InputMode::ModalOverlay(modal) => self.handle_modal_key(key, modal),
            InputMode::EditField(edit) => {
                self.handle_edit_field_key(key, edit);
                None
            }
            InputMode::Filter => {
                self.handle_filter_key(key);
                None
            }
            InputMode::Browse => self.handle_browse_key(key),
        }
    }

    fn handle_browse_key(&mut self, key: KeyEvent) -> Option<AppEffect> {
        let is_repeat = key.kind == KeyEventKind::Repeat;

        // Clear transient non-fatal notice on explicit action keys when appropriate.
        match key.code {
            KeyCode::Char('q') if !is_repeat => {
                self.should_quit = true;
                return None;
            }
            KeyCode::Char('?') if !is_repeat => {
                self.open_help_overlay();
                return None;
            }
            KeyCode::Char(d @ ('1' | '2' | '3' | '4')) if !is_repeat => {
                if let Some(view) = ActiveView::from_digit(d) {
                    self.active_view = view;
                }
                return None;
            }
            KeyCode::Char('s') if !is_repeat => {
                return self.trigger_sync();
            }
            _ => {}
        }

        if self.active_view != ActiveView::Library {
            return None;
        }

        // Library Browse navigation (repeats allowed for smooth scrolling)
        match key.code {
            KeyCode::Tab => {
                self.cycle_focus(true);
                return None;
            }
            KeyCode::BackTab => {
                self.cycle_focus(false);
                return None;
            }
            KeyCode::Char('h') | KeyCode::Left => {
                self.cycle_focus(false);
                return None;
            }
            KeyCode::Char('l') | KeyCode::Right => {
                self.cycle_focus(true);
                return None;
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.move_cursor(1);
                return None;
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.move_cursor(-1);
                return None;
            }
            KeyCode::PageDown => {
                self.move_cursor(10);
                return None;
            }
            KeyCode::PageUp => {
                self.move_cursor(-10);
                return None;
            }
            KeyCode::Home | KeyCode::Char('g') => {
                self.jump_cursor(true);
                return None;
            }
            KeyCode::End | KeyCode::Char('G') => {
                self.jump_cursor(false);
                return None;
            }
            _ => {}
        }

        if is_repeat {
            return None;
        }

        // Discrete Library Browse actions (KeyEventKind::Press only)
        match key.code {
            KeyCode::Char('/') => {
                self.focus = LibraryPane::Tracks;
                self.mode = InputMode::Filter;
            }
            KeyCode::Esc if !self.filter_input.value.is_empty() => {
                self.filter_input.clear();
                self.recompute_filtered_tracks(None);
            }
            KeyCode::Char('p') => {
                if self.breakpoint == Breakpoint::Narrow {
                    self.mode = InputMode::ModalOverlay(ModalKind::NarrowPlaylistDrawer);
                } else {
                    self.focus = LibraryPane::Playlists;
                }
            }
            KeyCode::Char('n') => self.open_create_playlist_modal(),
            KeyCode::Char('r') => self.open_rename_playlist_modal(),
            KeyCode::Char('d') => {
                if self.focus == LibraryPane::Inspector && self.batch_panel_active {
                    self.open_confirm_batch_tombstone_modal();
                } else if self.focus == LibraryPane::Playlists {
                    self.open_confirm_tombstone_playlist_modal();
                } else if !self.selected_track_ids.is_empty() && self.batch_panel_active {
                    self.open_confirm_batch_tombstone_modal();
                } else if self.selected_playlist_id.is_some() {
                    self.open_confirm_tombstone_playlist_modal();
                }
            }
            KeyCode::Delete => {
                if !self.selected_track_ids.is_empty() {
                    self.open_confirm_batch_tombstone_modal();
                }
            }
            KeyCode::Char(' ') => self.handle_space_in_browse(),
            KeyCode::Char('b') => self.open_batch_editor(),
            KeyCode::Char('c') => {
                if !self.selected_track_ids.is_empty() {
                    self.selected_track_ids.clear();
                    self.batch_panel_active = false;
                    self.batch_editor.reset();
                    if self.focus == LibraryPane::Inspector && self.breakpoint != Breakpoint::Wide {
                        self.focus = LibraryPane::Tracks;
                    }
                    self.notice = Some(("Selection cleared".to_string(), false));
                }
            }
            KeyCode::Char('a') => {
                if self.batch_panel_active && !self.selected_track_ids.is_empty() {
                    self.apply_pending_batch_changes();
                }
            }
            KeyCode::Char('i') => {
                self.open_inspector_or_focus();
            }
            KeyCode::Enter => self.handle_enter_in_browse(),
            _ => {}
        }
        None
    }

    fn handle_filter_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                self.filter_input.clear();
                self.recompute_filtered_tracks(None);
                self.mode = InputMode::Browse;
            }
            KeyCode::Enter => {
                self.mode = InputMode::Browse;
            }
            KeyCode::Backspace => {
                self.filter_input.backspace();
                self.recompute_filtered_tracks(None);
            }
            KeyCode::Delete => {
                self.filter_input.delete();
                self.recompute_filtered_tracks(None);
            }
            KeyCode::Left => self.filter_input.move_left(),
            KeyCode::Right => self.filter_input.move_right(),
            KeyCode::Home => self.filter_input.home(),
            KeyCode::End => self.filter_input.end(),
            KeyCode::Char(ch) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.filter_input.insert_char(ch);
                self.recompute_filtered_tracks(None);
            }
            _ => {}
        }
    }

    fn handle_edit_field_key(&mut self, key: KeyEvent, mut edit: BatchFieldEditState) {
        match key.code {
            KeyCode::Esc => {
                self.mode = InputMode::Browse;
            }
            KeyCode::Enter => {
                let trimmed = edit.input.value.trim();
                let candidate = if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed)
                };
                if let Err(err) = validate_track_tag_field(edit.field.key(), candidate) {
                    edit.error = Some(err);
                    self.mode = InputMode::EditField(edit);
                    return;
                }
                self.batch_editor
                    .tag_overrides
                    .insert(edit.field, candidate.map(str::to_string));
                self.mode = if self.breakpoint != Breakpoint::Wide {
                    InputMode::ModalOverlay(ModalKind::DetailDrawer)
                } else {
                    InputMode::Browse
                };
            }
            KeyCode::Backspace => {
                edit.input.backspace();
                edit.error = None;
                self.mode = InputMode::EditField(edit);
            }
            KeyCode::Delete => {
                edit.input.delete();
                edit.error = None;
                self.mode = InputMode::EditField(edit);
            }
            KeyCode::Left => {
                edit.input.move_left();
                self.mode = InputMode::EditField(edit);
            }
            KeyCode::Right => {
                edit.input.move_right();
                self.mode = InputMode::EditField(edit);
            }
            KeyCode::Home => {
                edit.input.home();
                self.mode = InputMode::EditField(edit);
            }
            KeyCode::End => {
                edit.input.end();
                self.mode = InputMode::EditField(edit);
            }
            KeyCode::Char(ch) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                edit.input.insert_char(ch);
                edit.error = None;
                self.mode = InputMode::EditField(edit);
            }
            _ => {}
        }
    }

    fn handle_modal_key(&mut self, key: KeyEvent, modal: ModalKind) -> Option<AppEffect> {
        let is_repeat = key.kind == KeyEventKind::Repeat;
        match modal {
            ModalKind::Help { scroll } => match key.code {
                KeyCode::Esc | KeyCode::Char('?') if !is_repeat => {
                    self.close_help_overlay();
                }
                KeyCode::Char('j') | KeyCode::Down => {
                    self.mode = InputMode::ModalOverlay(ModalKind::Help {
                        scroll: scroll.saturating_add(1),
                    });
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    self.mode = InputMode::ModalOverlay(ModalKind::Help {
                        scroll: scroll.saturating_sub(1),
                    });
                }
                KeyCode::PageDown => {
                    self.mode = InputMode::ModalOverlay(ModalKind::Help {
                        scroll: scroll.saturating_add(8),
                    });
                }
                KeyCode::PageUp => {
                    self.mode = InputMode::ModalOverlay(ModalKind::Help {
                        scroll: scroll.saturating_sub(8),
                    });
                }
                _ => {}
            },
            ModalKind::CreatePlaylist {
                mut input,
                mut error,
            } => match key.code {
                KeyCode::Esc if !is_repeat => self.mode = InputMode::Browse,
                KeyCode::Enter if !is_repeat => {
                    if !self.data.initialized {
                        error = Some(
                            "Device not initialized — run lomus init or lomus pair".to_string(),
                        );
                        self.mode =
                            InputMode::ModalOverlay(ModalKind::CreatePlaylist { input, error });
                        return None;
                    }
                    match lomus_core::create_playlist(&self.backend.store, &input.value) {
                        Ok(created) => {
                            self.selected_playlist_id = Some(created.playlist_id);
                            self.mode = InputMode::Browse;
                            self.reload_now();
                            self.notice =
                                Some((format!("Created Playlist '{}'", created.name), false));
                        }
                        Err(err) => {
                            error = Some(err.to_string());
                            self.mode =
                                InputMode::ModalOverlay(ModalKind::CreatePlaylist { input, error });
                        }
                    }
                }
                KeyCode::Backspace => {
                    input.backspace();
                    self.mode =
                        InputMode::ModalOverlay(ModalKind::CreatePlaylist { input, error: None });
                }
                KeyCode::Delete => {
                    input.delete();
                    self.mode =
                        InputMode::ModalOverlay(ModalKind::CreatePlaylist { input, error: None });
                }
                KeyCode::Left => {
                    input.move_left();
                    self.mode = InputMode::ModalOverlay(ModalKind::CreatePlaylist { input, error });
                }
                KeyCode::Right => {
                    input.move_right();
                    self.mode = InputMode::ModalOverlay(ModalKind::CreatePlaylist { input, error });
                }
                KeyCode::Char(ch) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                    input.insert_char(ch);
                    self.mode =
                        InputMode::ModalOverlay(ModalKind::CreatePlaylist { input, error: None });
                }
                _ => {}
            },
            ModalKind::RenamePlaylist {
                playlist_id,
                original_name,
                mut input,
                mut error,
            } => match key.code {
                KeyCode::Esc if !is_repeat => self.mode = InputMode::Browse,
                KeyCode::Enter if !is_repeat => {
                    if !self.data.initialized {
                        error = Some(
                            "Device not initialized — run lomus init or lomus pair".to_string(),
                        );
                        self.mode = InputMode::ModalOverlay(ModalKind::RenamePlaylist {
                            playlist_id,
                            original_name,
                            input,
                            error,
                        });
                        return None;
                    }
                    match lomus_core::rename_playlist(
                        &self.backend.store,
                        playlist_id,
                        &input.value,
                        self.backend.fs_ops.as_ref(),
                    ) {
                        Ok(updated) => {
                            self.mode = InputMode::Browse;
                            self.reload_now();
                            self.notice =
                                Some((format!("Renamed Playlist -> '{}'", updated.name), false));
                        }
                        Err(err) => {
                            error = Some(err.to_string());
                            self.mode = InputMode::ModalOverlay(ModalKind::RenamePlaylist {
                                playlist_id,
                                original_name,
                                input,
                                error,
                            });
                        }
                    }
                }
                KeyCode::Backspace => {
                    input.backspace();
                    self.mode = InputMode::ModalOverlay(ModalKind::RenamePlaylist {
                        playlist_id,
                        original_name,
                        input,
                        error: None,
                    });
                }
                KeyCode::Delete => {
                    input.delete();
                    self.mode = InputMode::ModalOverlay(ModalKind::RenamePlaylist {
                        playlist_id,
                        original_name,
                        input,
                        error: None,
                    });
                }
                KeyCode::Left => {
                    input.move_left();
                    self.mode = InputMode::ModalOverlay(ModalKind::RenamePlaylist {
                        playlist_id,
                        original_name,
                        input,
                        error,
                    });
                }
                KeyCode::Right => {
                    input.move_right();
                    self.mode = InputMode::ModalOverlay(ModalKind::RenamePlaylist {
                        playlist_id,
                        original_name,
                        input,
                        error,
                    });
                }
                KeyCode::Char(ch) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                    input.insert_char(ch);
                    self.mode = InputMode::ModalOverlay(ModalKind::RenamePlaylist {
                        playlist_id,
                        original_name,
                        input,
                        error: None,
                    });
                }
                _ => {}
            },
            ModalKind::ConfirmTombstonePlaylist {
                playlist_id,
                playlist_name,
                membership_count,
                orphan_count,
                confirm_focused,
            } => match key.code {
                KeyCode::Esc if !is_repeat => self.mode = InputMode::Browse,
                KeyCode::Tab
                | KeyCode::Left
                | KeyCode::Right
                | KeyCode::Char('h')
                | KeyCode::Char('l') => {
                    self.mode = InputMode::ModalOverlay(ModalKind::ConfirmTombstonePlaylist {
                        playlist_id,
                        playlist_name,
                        membership_count,
                        orphan_count,
                        confirm_focused: !confirm_focused,
                    });
                }
                KeyCode::Enter if !is_repeat => {
                    if !confirm_focused {
                        self.mode = InputMode::Browse;
                        return None;
                    }
                    match lomus_core::tombstone_playlist(
                        &self.backend.store,
                        playlist_id,
                        self.backend.fs_ops.as_ref(),
                    ) {
                        Ok(_) => {
                            self.selected_playlist_id = None;
                            self.playlist_cursor = 0;
                            self.mode = InputMode::Browse;
                            self.reload_now();
                            self.notice =
                                Some((format!("Moved Playlist '{playlist_name}' to Trash"), false));
                        }
                        Err(err) => {
                            self.mode = InputMode::Browse;
                            self.notice = Some((err.to_string(), true));
                        }
                    }
                }
                _ => {}
            },
            ModalKind::ConfirmBatchTombstone {
                track_ids,
                confirm_focused,
            } => match key.code {
                KeyCode::Esc if !is_repeat => self.mode = InputMode::Browse,
                KeyCode::Tab
                | KeyCode::Left
                | KeyCode::Right
                | KeyCode::Char('h')
                | KeyCode::Char('l') => {
                    self.mode = InputMode::ModalOverlay(ModalKind::ConfirmBatchTombstone {
                        track_ids,
                        confirm_focused: !confirm_focused,
                    });
                }
                KeyCode::Enter if !is_repeat => {
                    if !confirm_focused {
                        self.mode = InputMode::Browse;
                        return None;
                    }
                    match lomus_core::batch_update_tracks(
                        &self.backend.store,
                        &track_ids,
                        &BatchTrackUpdate {
                            tombstone: true,
                            ..BatchTrackUpdate::default()
                        },
                        self.backend.fs_ops.as_ref(),
                    ) {
                        Ok(res) => {
                            self.selected_track_ids.clear();
                            self.batch_panel_active = false;
                            self.batch_editor.reset();
                            self.mode = InputMode::Browse;
                            self.reload_now();
                            self.notice = Some((
                                format!("Moved {} Track(s) to .lomus/trash/", res.tracks_updated),
                                false,
                            ));
                        }
                        Err(err) => {
                            self.mode = InputMode::Browse;
                            self.notice = Some((err.to_string(), true));
                        }
                    }
                }
                _ => {}
            },
            ModalKind::NarrowPlaylistDrawer => match key.code {
                KeyCode::Esc | KeyCode::Char('p') if !is_repeat => self.mode = InputMode::Browse,
                KeyCode::Char('j') | KeyCode::Down => self.move_playlist_cursor(1),
                KeyCode::Char('k') | KeyCode::Up => self.move_playlist_cursor(-1),
                KeyCode::Enter if !is_repeat => self.mode = InputMode::Browse,
                KeyCode::Char('n') if !is_repeat => self.open_create_playlist_modal(),
                KeyCode::Char('r') if !is_repeat => self.open_rename_playlist_modal(),
                KeyCode::Char('d') if !is_repeat => self.open_confirm_tombstone_playlist_modal(),
                _ => {}
            },
            ModalKind::DetailDrawer => match key.code {
                KeyCode::Esc | KeyCode::Char('i') if !is_repeat => {
                    self.mode = InputMode::Browse;
                }
                KeyCode::Char('?') if !is_repeat => self.open_help_overlay(),
                KeyCode::Char('j') | KeyCode::Down => self.move_inspector_cursor(1),
                KeyCode::Char('k') | KeyCode::Up => self.move_inspector_cursor(-1),
                KeyCode::Char(' ') | KeyCode::Enter if !is_repeat => {
                    self.activate_inspector_row();
                }
                KeyCode::Char('a') if !is_repeat => {
                    if self.batch_panel_active && !self.selected_track_ids.is_empty() {
                        self.apply_pending_batch_changes();
                    }
                }
                KeyCode::Char('d') | KeyCode::Delete if !is_repeat => {
                    if self.batch_panel_active && !self.selected_track_ids.is_empty() {
                        self.open_confirm_batch_tombstone_modal();
                    }
                }
                KeyCode::Char('c') if !is_repeat => {
                    self.selected_track_ids.clear();
                    self.batch_panel_active = false;
                    self.batch_editor.reset();
                    self.mode = InputMode::Browse;
                }
                _ => {}
            },
        }
        None
    }

    fn open_help_overlay(&mut self) {
        self.saved_mode_before_help = Some(Box::new(self.mode.clone()));
        self.saved_focus_before_help = Some(self.focus);
        self.mode = InputMode::ModalOverlay(ModalKind::Help { scroll: 0 });
    }

    fn close_help_overlay(&mut self) {
        if let Some(prev_mode) = self.saved_mode_before_help.take() {
            self.mode = *prev_mode;
        } else {
            self.mode = InputMode::Browse;
        }
        if let Some(prev_focus) = self.saved_focus_before_help.take() {
            self.focus = prev_focus;
        }
    }

    fn open_create_playlist_modal(&mut self) {
        self.mode = InputMode::ModalOverlay(ModalKind::CreatePlaylist {
            input: TextInput::default(),
            error: None,
        });
    }

    fn open_rename_playlist_modal(&mut self) {
        let Some(PlaylistFilterItem::Playlist { playlist, .. }) =
            self.data.playlists.get(self.playlist_cursor)
        else {
            self.notice = Some(("All Tracks cannot be renamed".to_string(), false));
            return;
        };
        self.mode = InputMode::ModalOverlay(ModalKind::RenamePlaylist {
            playlist_id: playlist.playlist_id,
            original_name: playlist.name.clone(),
            input: TextInput::new(playlist.name.clone()),
            error: None,
        });
    }

    fn open_confirm_tombstone_playlist_modal(&mut self) {
        let Some(PlaylistFilterItem::Playlist {
            playlist,
            track_count,
        }) = self.data.playlists.get(self.playlist_cursor)
        else {
            self.notice = Some(("All Tracks cannot be moved to Trash".to_string(), false));
            return;
        };
        let pid = playlist.playlist_id;
        let orphan_count = self
            .data
            .tracks
            .iter()
            .filter(|tr| tr.playlist_ids.contains(&pid) && tr.playlist_ids.len() == 1)
            .count();
        self.mode = InputMode::ModalOverlay(ModalKind::ConfirmTombstonePlaylist {
            playlist_id: pid,
            playlist_name: playlist.name.clone(),
            membership_count: *track_count,
            orphan_count,
            confirm_focused: false, // Safety-critical default: Cancel focused
        });
    }

    fn open_confirm_batch_tombstone_modal(&mut self) {
        let mut ids: Vec<Uuid> = self
            .data
            .tracks
            .iter()
            .filter(|tr| self.selected_track_ids.contains(&tr.track.track_id))
            .map(|tr| tr.track.track_id)
            .collect();
        if ids.is_empty() {
            return;
        }
        ids.sort();
        self.mode = InputMode::ModalOverlay(ModalKind::ConfirmBatchTombstone {
            track_ids: ids,
            confirm_focused: false, // Safety-critical default: Cancel focused
        });
    }

    fn open_inspector_or_focus(&mut self) {
        if self.breakpoint == Breakpoint::Wide {
            self.focus = LibraryPane::Inspector;
        } else {
            self.mode = InputMode::ModalOverlay(ModalKind::DetailDrawer);
        }
    }

    fn open_batch_editor(&mut self) {
        if self.selected_track_ids.is_empty() {
            if let Some(tr) = self.focused_track() {
                let id = tr.track.track_id;
                self.selected_track_ids.insert(id);
            } else {
                return;
            }
        }
        self.batch_panel_active = true;
        if self.breakpoint == Breakpoint::Wide {
            self.focus = LibraryPane::Inspector;
        } else {
            self.mode = InputMode::ModalOverlay(ModalKind::DetailDrawer);
        }
    }

    fn cycle_focus(&mut self, forward: bool) {
        let order: &[LibraryPane] = match self.breakpoint {
            Breakpoint::Wide => &[
                LibraryPane::Playlists,
                LibraryPane::Tracks,
                LibraryPane::Inspector,
            ],
            Breakpoint::Medium => &[LibraryPane::Playlists, LibraryPane::Tracks],
            Breakpoint::Narrow | Breakpoint::TooSmall => &[LibraryPane::Tracks],
        };
        let pos = order.iter().position(|&p| p == self.focus).unwrap_or(0);
        let next = if forward {
            (pos + 1) % order.len()
        } else {
            (pos + order.len() - 1) % order.len()
        };
        self.focus = order[next];
    }

    fn move_cursor(&mut self, delta: isize) {
        match self.focus {
            LibraryPane::Playlists => self.move_playlist_cursor(delta),
            LibraryPane::Tracks => self.move_track_cursor(delta),
            LibraryPane::Inspector => self.move_inspector_cursor(delta),
        }
    }

    fn jump_cursor(&mut self, top: bool) {
        match self.focus {
            LibraryPane::Playlists => {
                if !self.data.playlists.is_empty() {
                    let target = if top {
                        0
                    } else {
                        self.data.playlists.len() - 1
                    };
                    self.set_playlist_cursor(target);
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
                let len = self.inspector_row_count();
                if len > 0 {
                    let target = if top { 0 } else { len - 1 };
                    self.set_inspector_cursor(target);
                }
            }
        }
    }

    fn move_playlist_cursor(&mut self, delta: isize) {
        let len = self.data.playlists.len();
        if len == 0 {
            return;
        }
        let next = (self.playlist_cursor as isize + delta).clamp(0, len as isize - 1) as usize;
        self.set_playlist_cursor(next);
    }

    fn set_playlist_cursor(&mut self, idx: usize) {
        self.playlist_cursor = idx;
        self.selected_playlist_id = match self.data.playlists.get(idx) {
            Some(PlaylistFilterItem::Playlist { playlist, .. }) => Some(playlist.playlist_id),
            _ => None,
        };
        self.track_cursor = 0;
        self.recompute_filtered_tracks(None);
    }

    fn move_track_cursor(&mut self, delta: isize) {
        let len = self.filtered_track_indices.len();
        if len == 0 {
            return;
        }
        self.track_cursor =
            (self.track_cursor as isize + delta).clamp(0, len as isize - 1) as usize;
    }

    fn move_inspector_cursor(&mut self, delta: isize) {
        let len = self.inspector_row_count();
        if len == 0 {
            return;
        }
        let current = self.inspector_cursor();
        let next = (current as isize + delta).clamp(0, len as isize - 1) as usize;
        self.set_inspector_cursor(next);
    }

    fn inspector_row_count(&self) -> usize {
        if self.batch_panel_active && !self.selected_track_ids.is_empty() {
            batch_action_rows(&self.data).len()
        } else {
            self.custom_playlist_count()
        }
    }

    fn inspector_cursor(&self) -> usize {
        if self.batch_panel_active && !self.selected_track_ids.is_empty() {
            self.batch_editor.cursor
        } else {
            self.inspector_playlist_cursor
        }
    }

    fn set_inspector_cursor(&mut self, idx: usize) {
        if self.batch_panel_active && !self.selected_track_ids.is_empty() {
            self.batch_editor.cursor = idx;
        } else {
            self.inspector_playlist_cursor = idx;
        }
    }

    fn custom_playlist_count(&self) -> usize {
        self.data
            .playlists
            .iter()
            .filter(|p| matches!(p, PlaylistFilterItem::Playlist { .. }))
            .count()
    }

    fn handle_space_in_browse(&mut self) {
        if self.focus == LibraryPane::Inspector {
            self.activate_inspector_row();
            return;
        }
        let Some(track_id) = self.focused_track().map(|tr| tr.track.track_id) else {
            return;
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
    }

    fn handle_enter_in_browse(&mut self) {
        match self.focus {
            LibraryPane::Playlists => {
                self.focus = LibraryPane::Tracks;
            }
            LibraryPane::Tracks => {
                self.open_inspector_or_focus();
            }
            LibraryPane::Inspector => {
                self.activate_inspector_row();
            }
        }
    }

    fn activate_inspector_row(&mut self) {
        if self.batch_panel_active && !self.selected_track_ids.is_empty() {
            self.activate_batch_row();
            return;
        }
        let Some(track_id) = self.focused_track().map(|tr| tr.track.track_id) else {
            return;
        };
        let playlists: Vec<Uuid> = self
            .data
            .playlists
            .iter()
            .filter_map(|p| match p {
                PlaylistFilterItem::Playlist { playlist, .. } => Some(playlist.playlist_id),
                _ => None,
            })
            .collect();
        let Some(&playlist_id) = playlists.get(self.inspector_playlist_cursor) else {
            return;
        };
        let currently_member = self
            .focused_track()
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

        match lomus_core::batch_update_tracks(
            &self.backend.store,
            &[track_id],
            &update,
            self.backend.fs_ops.as_ref(),
        ) {
            Ok(_) => {
                self.reload_now();
                self.notice = Some((
                    if currently_member {
                        "Removed Playlist Membership".to_string()
                    } else {
                        "Added Playlist Membership".to_string()
                    },
                    false,
                ));
            }
            Err(err) => self.notice = Some((err.to_string(), true)),
        }
    }

    fn activate_batch_row(&mut self) {
        let rows = batch_action_rows(&self.data);
        let Some(&row) = rows.get(self.batch_editor.cursor) else {
            return;
        };
        let selected: Vec<&TrackRow> = self
            .data
            .tracks
            .iter()
            .filter(|tr| self.selected_track_ids.contains(&tr.track.track_id))
            .collect();

        match row {
            BatchActionRow::Playlist(pid) => {
                let current = effective_batch_membership_state(&selected, pid, &self.batch_editor);
                let next_on = current.next_toggle() == super::state::TriState::On;
                self.batch_editor.membership_overrides.insert(pid, next_on);
            }
            BatchActionRow::TagField(field) => {
                let initial = match effective_shared_tag_state(&selected, field, &self.batch_editor)
                {
                    SharedTagState::Uniform(v) => v,
                    SharedTagState::Empty | SharedTagState::Mixed => String::new(),
                };
                self.mode = InputMode::EditField(BatchFieldEditState {
                    field,
                    input: TextInput::new(initial),
                    error: None,
                });
            }
            BatchActionRow::Apply => self.apply_pending_batch_changes(),
            BatchActionRow::ClearSelection => {
                self.selected_track_ids.clear();
                self.batch_panel_active = false;
                self.batch_editor.reset();
                self.mode = InputMode::Browse;
            }
            BatchActionRow::Tombstone => self.open_confirm_batch_tombstone_modal(),
        }
    }

    fn apply_pending_batch_changes(&mut self) {
        if !self.data.initialized {
            self.notice = Some((
                "Device not initialized — run lomus init or lomus pair".to_string(),
                true,
            ));
            return;
        }
        let track_ids: Vec<Uuid> = self
            .data
            .tracks
            .iter()
            .filter(|tr| self.selected_track_ids.contains(&tr.track.track_id))
            .map(|tr| tr.track.track_id)
            .collect();
        if track_ids.is_empty() {
            return;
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

        match lomus_core::batch_update_tracks(
            &self.backend.store,
            &track_ids,
            &update,
            self.backend.fs_ops.as_ref(),
        ) {
            Ok(res) => {
                self.batch_editor.reset();
                if matches!(self.mode, InputMode::ModalOverlay(ModalKind::DetailDrawer)) {
                    self.mode = InputMode::Browse;
                }
                self.reload_now();
                self.notice = Some((
                    format!("Applied batch edits to {} Track(s)", res.tracks_updated),
                    false,
                ));
            }
            Err(err) => self.notice = Some((err.to_string(), true)),
        }
    }

    fn trigger_sync(&mut self) -> Option<AppEffect> {
        if !self.data.initialized {
            self.notice = Some((
                "Device not initialized — run lomus init or lomus pair".to_string(),
                true,
            ));
            return None;
        }
        if self.sync_in_flight_req_id.is_some() {
            self.notice = Some(("Sync already running…".to_string(), false));
            return None;
        }
        let req = self.alloc_request_id();
        self.sync_in_flight_req_id = Some(req);
        self.notice = Some(("Syncing Catalog in background…".to_string(), false));
        Some(AppEffect::RunSync { request_id: req })
    }

    fn focused_track(&self) -> Option<&TrackRow> {
        self.filtered_track_indices
            .get(self.track_cursor)
            .and_then(|&idx| self.data.tracks.get(idx))
    }

    fn recompute_filtered_tracks(&mut self, preserve_track_id: Option<Uuid>) {
        let query = self.filter_input.value.trim().to_lowercase();
        let pid_filter = self.selected_playlist_id;

        self.filtered_track_indices = self
            .data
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
                .position(|&idx| self.data.tracks[idx].track.track_id == tid)
        {
            self.track_cursor = pos;
            return;
        }

        self.track_cursor = self
            .track_cursor
            .min(self.filtered_track_indices.len().saturating_sub(1));
    }
}

/// Runs the production interactive TUI inside `ratatui::run` + async crossterm event stream.
pub async fn run_interactive_tui(backend: TuiBackend) -> anyhow::Result<()> {
    let theme = Theme::from_env();
    let (init_w, init_h) = crossterm::terminal::size().unwrap_or((120, 40));
    let mut app = TuiApp::new(backend.clone(), theme, init_w, init_h)?;

    let mut terminal = ratatui::init();
    let res = run_tui_loop(&mut terminal, &mut app).await;
    ratatui::restore();
    res
}

async fn run_tui_loop(
    terminal: &mut ratatui::DefaultTerminal,
    app: &mut TuiApp,
) -> anyhow::Result<()> {
    let (tx, mut rx) = mpsc::unbounded_channel::<AppMessage>();
    let mut events = EventStream::new();

    loop {
        terminal.draw(|frame| app.render(frame))?;
        if app.should_quit {
            break;
        }

        tokio::select! {
            maybe_msg = rx.recv() => {
                if let Some(msg) = maybe_msg {
                    app.apply_message(msg);
                }
            }
            maybe_event = events.next() => {
                match maybe_event {
                    Some(Ok(Event::Key(key))) => {
                        if let Some(effect) = app.handle_key_event(key) {
                            spawn_effect(&app.backend, &tx, effect);
                        }
                    }
                    Some(Ok(Event::Resize(w, h))) => {
                        app.handle_resize(w, h);
                    }
                    Some(Ok(_)) => {}
                    Some(Err(err)) => return Err(err.into()),
                    None => break,
                }
            }
        }
    }

    Ok(())
}

/// Spawns non-blocking background work for an [`AppEffect`].
pub fn spawn_effect(
    backend: &TuiBackend,
    tx: &mpsc::UnboundedSender<AppMessage>,
    effect: AppEffect,
) {
    let backend = backend.clone();
    let tx = tx.clone();
    tokio::spawn(async move {
        match effect {
            AppEffect::ReloadSnapshot { request_id } => {
                let b = backend.clone();
                let res = tokio::task::spawn_blocking(move || {
                    b.load_library_data().map_err(|e| e.to_string())
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
                let _ = tx.send(AppMessage::SnapshotLoaded {
                    request_id,
                    result: res,
                });
            }
            AppEffect::RunSync { request_id } => {
                let result = backend.run_sync().await.map_err(|e| e.to_string());
                let b = backend.clone();
                let refreshed = tokio::task::spawn_blocking(move || {
                    b.load_library_data().map_err(|e| e.to_string())
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
                let _ = tx.send(AppMessage::SyncFinished {
                    request_id,
                    result,
                    refreshed,
                });
            }
        }
    });
}
