use super::batch::{
    BatchActionRow, batch_action_rows, effective_batch_membership_state, effective_shared_tag_state,
};
use super::library::LibraryRenderCtx;
use super::onboarding::{
    LibraryRootProbe, MintedPairQr, OnboardingMode, OnboardingStage, OnboardingState,
    ReadySyncStatus, build_qr_lines, is_reduced_motion_env, probe_library_root, render_onboarding,
};
use super::shell::{ShellRenderState, render_app_frame};
use super::state::{
    ActiveView, BatchEditorState, BatchFieldEditState, BatchTagField, Breakpoint, InputMode,
    LibraryData, LibraryPane, ModalKind, Notice, OnboardingFieldEditState, OnboardingFormField,
    PlaylistFilterItem, SharedTagState, TextInput, TextInputKeyOutcome, TrackRow,
};
use super::sync_progress::{SyncLiveState, SyncOrigin};
use super::theme::Theme;
use crate::credentials::detect_credential_storage_label;
use chrono::Utc;
use crossterm::event::{Event, EventStream, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use futures::StreamExt;
use lomus_core::{
    BatchTrackUpdate, CatalogRemote, CoreError, CredentialStore, DeviceDiscovery, FsOps,
    InitOptions, LocalStore, PairOptions, RealFsOps, SeedReconcilePlan, SessionAdapters,
    SyncCancelToken, SyncMode, SyncObserver, SyncPhase, SyncProgressEvent, SyncRunOptions,
    SyncSession, build_pairing_uri, validate_track_tag_field,
};
use ratatui::Frame;
use std::collections::HashSet;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::process::Command as StdCommand;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use uuid::Uuid;

/// Async directory picker port (`rfd` in production, deterministic mock in tests).
pub trait DirectoryPicker: Send + Sync {
    fn pick_directory(
        &self,
        initial: Option<PathBuf>,
    ) -> Pin<Box<dyn Future<Output = Result<Option<PathBuf>, String>> + Send>>;
}

/// Production directory picker backed by `rfd::AsyncFileDialog`.
pub struct RfdDirectoryPicker;

impl DirectoryPicker for RfdDirectoryPicker {
    fn pick_directory(
        &self,
        initial: Option<PathBuf>,
    ) -> Pin<Box<dyn Future<Output = Result<Option<PathBuf>, String>> + Send>> {
        Box::pin(async move {
            let mut dialog = rfd::AsyncFileDialog::new().set_title("Select Lomus Library Root");
            if let Some(dir) = initial.filter(|p| p.is_dir()) {
                dialog = dialog.set_directory(dir);
            }
            Ok(dialog
                .pick_folder()
                .await
                .map(|handle| handle.path().to_path_buf()))
        })
    }
}

/// Clipboard port for copying pairing URIs (`wl-copy`/`xclip`/`clip` in production, spy in tests).
pub trait ClipboardPort: Send + Sync {
    fn write_text(&self, text: &str) -> Result<(), String>;
}

/// Best-effort OS clipboard writer supporting Wayland, X11, macOS, and Windows.
pub struct SystemClipboardPort;

impl ClipboardPort for SystemClipboardPort {
    fn write_text(&self, text: &str) -> Result<(), String> {
        let candidates: &[(&str, &[&str])] = if cfg!(target_os = "windows") {
            &[("cmd", &["/C", "clip"])]
        } else if cfg!(target_os = "macos") {
            &[("pbcopy", &[])]
        } else {
            &[
                ("wl-copy", &[]),
                ("xclip", &["-selection", "clipboard"]),
                ("xsel", &["--clipboard", "--input"]),
            ]
        };
        for (bin, args) in candidates {
            if let Ok(mut child) = StdCommand::new(bin)
                .args(*args)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
            {
                if let Some(mut stdin) = child.stdin.take() {
                    use std::io::Write;
                    let _ = stdin.write_all(text.as_bytes());
                }
                if let Ok(status) = child.wait()
                    && status.success()
                {
                    return Ok(());
                }
            }
        }
        Err("No clipboard utility found — copy the Pair URI manually".to_string())
    }
}

/// Backend service adapters powering both live `lomus` runs and deterministic `TestBackend` harnesses.
#[derive(Clone)]
pub struct TuiBackend {
    pub store: LocalStore,
    pub credentials: Arc<dyn CredentialStore>,
    pub fs_ops: Arc<dyn FsOps>,
    pub remote_override: Option<Arc<dyn CatalogRemote>>,
    pub discovery_override: Option<Arc<dyn DeviceDiscovery>>,
    pub directory_picker: Arc<dyn DirectoryPicker>,
    pub clipboard: Arc<dyn ClipboardPort>,
    pub credential_storage_label: &'static str,
}

impl TuiBackend {
    pub fn from_store(store: LocalStore, credentials: Arc<dyn CredentialStore>) -> Self {
        Self {
            store,
            credentials,
            fs_ops: Arc::new(RealFsOps),
            remote_override: None,
            discovery_override: None,
            directory_picker: Arc::new(RfdDirectoryPicker),
            clipboard: Arc::new(SystemClipboardPort),
            credential_storage_label: "local 0600 file",
        }
    }

    pub fn with_credential_storage_label(mut self, use_os_keyring: bool) -> Self {
        self.credential_storage_label = detect_credential_storage_label(use_os_keyring);
        self
    }

    pub fn with_directory_picker(mut self, picker: Arc<dyn DirectoryPicker>) -> Self {
        self.directory_picker = picker;
        self
    }

    pub fn with_clipboard(mut self, clipboard: Arc<dyn ClipboardPort>) -> Self {
        self.clipboard = clipboard;
        self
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

    fn session_adapters(&self) -> SessionAdapters {
        SessionAdapters {
            remote: self.remote_override.clone(),
            fs_ops: self.fs_ops.clone(),
            discovery: self
                .discovery_override
                .clone()
                .unwrap_or_else(|| SessionAdapters::default().discovery),
            ..SessionAdapters::default()
        }
    }

    pub fn open_session(&self) -> Result<SyncSession, CoreError> {
        SyncSession::open_with(
            self.store.clone(),
            self.credentials.clone(),
            self.session_adapters(),
        )
    }

    pub async fn run_sync(&self) -> Result<String, CoreError> {
        self.run_sync_with(None, None).await
    }

    pub async fn run_sync_with(
        &self,
        progress: Option<SyncObserver>,
        cancel: Option<SyncCancelToken>,
    ) -> Result<String, CoreError> {
        let session = self.open_session()?;
        let summary = session
            .sync_with(SyncRunOptions {
                progress,
                cancel,
                ..SyncRunOptions::default()
            })
            .await?;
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
    SyncProgress {
        request_id: u64,
        event: SyncProgressEvent,
    },
    SyncFinished {
        request_id: u64,
        result: Result<String, String>,
        refreshed: Result<LibraryData, String>,
    },
    LibraryRootProbed {
        request_id: u64,
        probe: LibraryRootProbe,
    },
    DirectoryPicked {
        request_id: u64,
        result: Result<Option<PathBuf>, String>,
    },
    OnboardingAuthFinished {
        request_id: u64,
        mode: OnboardingMode,
        result: Result<i64, String>,
        refreshed: Result<LibraryData, String>,
        probe: LibraryRootProbe,
    },
    PairingCodeMinted {
        request_id: u64,
        result: Result<MintedPairQr, String>,
    },
    OnboardingReconcilePlanned {
        request_id: u64,
        result: Result<Box<SeedReconcilePlan>, String>,
    },
    OnboardingSyncFinished {
        request_id: u64,
        result: Result<String, String>,
        refreshed: Result<LibraryData, String>,
        probe: Option<LibraryRootProbe>,
    },
}

/// Owned payload for [`AppEffect::OnboardingInit`].
#[derive(Debug, Clone)]
pub struct OnboardingInitParams {
    pub server_url: String,
    pub bootstrap_secret: String,
    pub device_name: String,
    pub platform: String,
    pub library_root: PathBuf,
}

/// Owned payload for [`AppEffect::OnboardingPair`].
#[derive(Debug, Clone)]
pub struct OnboardingPairParams {
    pub server_url: String,
    pub code: String,
    pub device_name: String,
    pub platform: String,
    pub library_root: PathBuf,
}

/// Side-effect commands dispatched asynchronously by the pure TEA update step.
#[derive(Debug, Clone)]
pub enum AppEffect {
    LoadSnapshot {
        request_id: u64,
    },
    RunSync {
        request_id: u64,
        cancel: SyncCancelToken,
    },
    ProbeLibraryRoot {
        request_id: u64,
        path: PathBuf,
    },
    BrowseLibraryRoot {
        request_id: u64,
        initial: Option<PathBuf>,
    },
    OnboardingInit {
        request_id: u64,
        params: Box<OnboardingInitParams>,
    },
    OnboardingPair {
        request_id: u64,
        params: Box<OnboardingPairParams>,
    },
    MintPairingCode {
        request_id: u64,
        server_url: String,
    },
    PlanOnboardingReconcile {
        request_id: u64,
        cancel: SyncCancelToken,
    },
    ApplyOnboardingReconcile {
        request_id: u64,
        plan: Box<SeedReconcilePlan>,
        cancel: SyncCancelToken,
    },
    OnboardingFirstSync {
        request_id: u64,
        cancel: SyncCancelToken,
    },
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
    pub sync_progress: Option<SyncLiveState>,
    pub active_sync_cancel: Option<SyncCancelToken>,
    pub latest_probe_req_id: u64,
    pub browse_in_flight_req_id: Option<u64>,
    pub onboarding_req_id: Option<u64>,
    pub notice: Option<Notice>,
    pub should_quit: bool,
    pub onboarding: Option<OnboardingState>,
    pending_background_reconcile_plan: Option<SeedReconcilePlan>,
    live_refresh_in_flight: bool,
    live_refresh_queued: bool,
    last_live_refresh_at: Option<Instant>,
    quit_after_sync_cancel: bool,
    reduced_motion: bool,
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
        Self::new_with_options(
            backend,
            theme,
            width,
            height,
            false,
            is_reduced_motion_env(),
        )
    }

    /// Initializes `TuiApp` with explicit onboarding replay (`--welcome`) and reduced-motion flags.
    pub fn new_with_options(
        backend: TuiBackend,
        theme: Theme,
        width: u16,
        height: u16,
        force_welcome: bool,
        reduced_motion: bool,
    ) -> Result<Self, CoreError> {
        let data = backend.load_library_data()?;
        let enter_onboarding = force_welcome || !data.initialized;
        let onboarding = enter_onboarding.then(|| {
            OnboardingState::new(
                theme.no_color,
                reduced_motion,
                backend.credential_storage_label.to_string(),
                data.initialized,
                data.server_url.clone(),
                data.library_root.clone(),
            )
        });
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
            sync_progress: None,
            active_sync_cancel: None,
            latest_probe_req_id: 0,
            browse_in_flight_req_id: None,
            onboarding_req_id: None,
            notice: None,
            should_quit: false,
            onboarding,
            pending_background_reconcile_plan: None,
            live_refresh_in_flight: false,
            live_refresh_queued: false,
            last_live_refresh_at: None,
            quit_after_sync_cancel: false,
            reduced_motion: reduced_motion || theme.no_color,
            saved_mode_before_help: None,
            saved_focus_before_help: None,
        };
        app.recompute_filtered_tracks(None);
        Ok(app)
    }

    pub fn is_onboarding(&self) -> bool {
        self.onboarding.is_some()
    }

    pub fn onboarding_animation_settled(&self) -> bool {
        self.onboarding.as_ref().is_none_or(|o| o.anim_settled)
    }

    pub fn tick(&mut self, now: Instant) {
        if let Some(onboarding) = &mut self.onboarding {
            onboarding.tick(now);
        }
        if let Some(progress) = &mut self.sync_progress {
            progress.tick(now);
        }
    }

    pub fn tick_interval(&self) -> Option<Duration> {
        let sync_tick = self
            .sync_progress
            .as_ref()
            .filter(|p| p.is_active())
            .map(|p| Duration::from_millis(if p.reduced_motion { 250 } else { 120 }));
        if let Some(onboarding) = &self.onboarding {
            if onboarding.needs_fast_tick() {
                return Some(Duration::from_millis(33));
            }
            if sync_tick.is_some() {
                return sync_tick;
            }
            if onboarding.needs_slow_tick() {
                return Some(Duration::from_millis(250));
            }
            return None;
        }
        sync_tick
    }

    pub fn is_any_sync_in_flight(&self) -> bool {
        self.sync_in_flight_req_id.is_some()
            || (self.onboarding_req_id.is_some()
                && self.onboarding.as_ref().is_some_and(|o| {
                    matches!(
                        o.sync_status,
                        ReadySyncStatus::Planning | ReadySyncStatus::Syncing
                    )
                }))
    }

    pub fn advance_onboarding_animation_by(&mut self, delta: Duration) {
        if let Some(onboarding) = &mut self.onboarding {
            onboarding.advance_animation_by(delta);
        }
    }

    /// Updates layout breakpoint on terminal resize without discarding state.
    pub fn handle_resize(&mut self, width: u16, height: u16) {
        self.breakpoint = Breakpoint::from_size(width, height);
        if self.breakpoint == Breakpoint::Medium && self.focus == LibraryPane::Inspector {
            self.focus = LibraryPane::Tracks;
        }
    }

    /// Renders a single complete frame onto any `ratatui` backend (`CrosstermBackend` or `TestBackend`).
    pub fn render(&self, frame: &mut Frame<'_>) {
        if let Some(onboarding) = &self.onboarding {
            render_onboarding(
                frame,
                onboarding,
                &self.mode,
                self.sync_progress.as_ref(),
                self.theme,
            );
            if let InputMode::ModalOverlay(ModalKind::Help { scroll }) = self.mode {
                super::help::render_help_overlay(
                    frame,
                    frame.area(),
                    &super::help::HelpRenderCtx {
                        scroll,
                        view: self.active_view,
                        pane: self.focus,
                        batch_active: false,
                        onboarding_stage: Some(onboarding.stage),
                        mode: &self.mode,
                        theme: self.theme,
                    },
                );
            }
            return;
        }
        let area = frame.area();
        let bp = Breakpoint::from_size(area.width, area.height);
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
            sync_progress: self.sync_progress.as_ref(),
            notice: self.notice.as_ref(),
        };
        render_app_frame(frame, &shell_state);
    }

    fn set_info_notice(&mut self, msg: impl Into<String>) {
        self.notice = Some(Notice::info(msg));
    }

    fn set_warning_notice(&mut self, msg: impl Into<String>) {
        self.notice = Some(Notice::warning(msg));
    }

    fn set_error_notice(&mut self, msg: impl Into<String>) {
        self.notice = Some(Notice::error(msg));
    }

    fn surface_operation_warnings(&mut self, warnings: &[String], ok_msg: String) {
        if warnings.is_empty() {
            self.set_info_notice(ok_msg);
        } else {
            self.set_warning_notice(warnings.join(" · "));
        }
    }

    pub fn is_batch_mode(&self) -> bool {
        self.batch_panel_active && !self.selected_track_ids.is_empty()
    }

    fn selected_tracks(&self) -> Vec<&TrackRow> {
        self.data
            .tracks
            .iter()
            .filter(|tr| self.selected_track_ids.contains(&tr.track.track_id))
            .collect()
    }

    /// Applies an asynchronous [`AppMessage`], discarding stale `request_id` responses.
    pub fn apply_message(&mut self, msg: AppMessage) -> Option<AppEffect> {
        match msg {
            AppMessage::SnapshotLoaded { request_id, result } => {
                self.live_refresh_in_flight = false;
                if request_id >= self.latest_snapshot_req_id {
                    self.latest_snapshot_req_id = request_id;
                    match result {
                        Ok(new_data) => self.apply_library_data(new_data),
                        Err(err) => self.set_error_notice(err),
                    }
                }
                if self.live_refresh_queued && self.sync_in_flight_req_id.is_some() {
                    self.live_refresh_queued = false;
                    return self.dispatch_live_snapshot_refresh();
                }
                self.live_refresh_queued = false;
                None
            }
            AppMessage::SyncProgress { request_id, event } => {
                let matches_active = self.onboarding_req_id == Some(request_id)
                    || self.sync_in_flight_req_id == Some(request_id);
                if !matches_active {
                    return None;
                }
                let now = Instant::now();
                if let Some(progress) = self.sync_progress.as_mut() {
                    progress.apply_event(event.clone(), now);
                } else {
                    let origin = if self.onboarding.is_some() {
                        SyncOrigin::FirstRun
                    } else {
                        SyncOrigin::Background
                    };
                    let mut live =
                        SyncLiveState::new_at(origin, event.phase, self.reduced_motion, now);
                    live.apply_event(event.clone(), now);
                    self.sync_progress = Some(live);
                }
                if self.onboarding.is_none() {
                    return self.maybe_queue_live_refresh(&event, now);
                }
                None
            }
            AppMessage::SyncFinished {
                request_id,
                result,
                refreshed,
            } => {
                self.apply_background_sync_outcome(request_id, result, refreshed);
                None
            }
            AppMessage::LibraryRootProbed { request_id, probe } => {
                if request_id < self.latest_probe_req_id {
                    return None;
                }
                self.latest_probe_req_id = request_id;
                if let Some(onboarding) = self.onboarding.as_mut() {
                    onboarding.library_probe = Some(probe);
                }
                None
            }
            AppMessage::DirectoryPicked { request_id, result } => {
                if self.browse_in_flight_req_id != Some(request_id) {
                    return None;
                }
                self.browse_in_flight_req_id = None;
                let onboarding = self.onboarding.as_mut()?;
                onboarding.browse_in_flight = false;
                match result {
                    Ok(Some(path)) => {
                        let path_str = path.to_string_lossy().into_owned();
                        onboarding.set_form_field_value(
                            OnboardingFormField::LibraryRoot,
                            path_str.clone(),
                        );
                        onboarding.inline_error = None;
                        if let InputMode::OnboardingEdit(ref mut edit) = self.mode
                            && edit.field == OnboardingFormField::LibraryRoot
                        {
                            edit.input = TextInput::new(path_str);
                        }
                        self.request_library_root_probe(path)
                    }
                    Ok(None) => None,
                    Err(err) => {
                        onboarding.inline_error = Some(err);
                        None
                    }
                }
            }
            AppMessage::OnboardingAuthFinished {
                request_id,
                mode,
                result,
                refreshed,
                probe,
            } => {
                if self.onboarding_req_id != Some(request_id) {
                    return None;
                }
                self.onboarding_req_id = None;
                if let Ok(new_data) = refreshed {
                    self.apply_library_data(new_data);
                }
                let onboarding = self.onboarding.as_mut()?;
                onboarding.connect_in_flight = false;
                onboarding.library_probe = Some(probe);
                match result {
                    Ok(catalog_seq) => {
                        onboarding.catalog_seq = catalog_seq;
                        onboarding.inline_error = None;
                        onboarding.qr = None;
                        onboarding.pending_reconcile_plan = None;
                        onboarding.sync_status = ReadySyncStatus::Idle;
                        self.mode = InputMode::Browse;
                        match mode {
                            OnboardingMode::Init => {
                                onboarding.stage = OnboardingStage::PostInitGate;
                                onboarding.gate_choice = 0;
                            }
                            OnboardingMode::Pair => {
                                onboarding.stage = OnboardingStage::DeviceReady;
                                onboarding.ready_choice = 0;
                            }
                        }
                    }
                    Err(err) => {
                        onboarding.inline_error = Some(err);
                    }
                }
                None
            }
            AppMessage::PairingCodeMinted { request_id, result } => {
                if self.onboarding_req_id != Some(request_id) {
                    return None;
                }
                self.onboarding_req_id = None;
                let onboarding = self.onboarding.as_mut()?;
                onboarding.mint_in_flight = false;
                match result {
                    Ok(qr) => {
                        onboarding.qr_now = Utc::now();
                        onboarding.qr = Some(qr);
                        onboarding.inline_error = None;
                    }
                    Err(err) => {
                        onboarding.inline_error = Some(err);
                    }
                }
                None
            }
            AppMessage::OnboardingReconcilePlanned { request_id, result } => {
                let in_onboarding =
                    self.onboarding.is_some() && self.onboarding_req_id == Some(request_id);
                let in_background =
                    self.onboarding.is_none() && self.sync_in_flight_req_id == Some(request_id);
                if !in_onboarding && !in_background {
                    return None;
                }
                if in_onboarding {
                    self.onboarding_req_id = None;
                } else {
                    self.sync_in_flight_req_id = None;
                }
                let cancel_requested = self.quit_after_sync_cancel
                    || self
                        .active_sync_cancel
                        .as_ref()
                        .is_some_and(SyncCancelToken::is_cancelled);
                if cancel_requested {
                    self.active_sync_cancel = None;
                    self.sync_progress = None;
                    self.live_refresh_queued = false;
                    if self.quit_after_sync_cancel {
                        self.should_quit = true;
                        return None;
                    }
                    if let Some(onboarding) = self.onboarding.as_mut() {
                        onboarding.sync_status = ReadySyncStatus::Idle;
                        onboarding.inline_error = Some("Sync cancelled cleanly".to_string());
                    } else {
                        self.set_info_notice("Sync cancelled cleanly");
                    }
                    return None;
                }
                match result {
                    Ok(plan) => {
                        let summary = plan.summary.clone();
                        let needs_confirm = summary.catalog_seq > 0
                            && (summary.matched_tracks > 0 || summary.tombstoned_files > 0);
                        if needs_confirm {
                            if let Some(onboarding) = self.onboarding.as_mut() {
                                onboarding.pending_reconcile_plan = Some(*plan);
                                onboarding.sync_status = ReadySyncStatus::Idle;
                                onboarding.inline_error = None;
                            } else {
                                self.pending_background_reconcile_plan = Some(*plan);
                            }
                            self.active_sync_cancel = None;
                            self.sync_progress = None;
                            self.mode = InputMode::ModalOverlay(ModalKind::ConfirmSeedReconcile {
                                summary,
                                confirm_focused: false,
                            });
                            None
                        } else {
                            let sync_req = self.alloc_request_id();
                            let cancel = SyncCancelToken::new();
                            self.active_sync_cancel = Some(cancel.clone());
                            let now = Instant::now();
                            if let Some(progress) = self.sync_progress.as_mut() {
                                progress.reset_for_followup_sync(
                                    SyncPhase::PullingCatalog,
                                    true,
                                    now,
                                );
                            } else {
                                let origin = if in_onboarding {
                                    SyncOrigin::FirstRun
                                } else {
                                    SyncOrigin::Background
                                };
                                self.sync_progress = Some(SyncLiveState::new_at(
                                    origin,
                                    SyncPhase::PullingCatalog,
                                    self.reduced_motion,
                                    now,
                                ));
                            }
                            if let Some(onboarding) = self.onboarding.as_mut() {
                                self.onboarding_req_id = Some(sync_req);
                                onboarding.pending_reconcile_plan = None;
                                onboarding.sync_status = ReadySyncStatus::Syncing;
                                onboarding.inline_error = None;
                            } else {
                                self.sync_in_flight_req_id = Some(sync_req);
                            }
                            Some(AppEffect::OnboardingFirstSync {
                                request_id: sync_req,
                                cancel,
                            })
                        }
                    }
                    Err(err) => {
                        self.active_sync_cancel = None;
                        let cancelled = err == CoreError::SyncCancelled.to_string();
                        if cancelled {
                            self.sync_progress = None;
                            if self.quit_after_sync_cancel {
                                self.should_quit = true;
                                return None;
                            }
                            if let Some(onboarding) = self.onboarding.as_mut() {
                                onboarding.sync_status = ReadySyncStatus::Idle;
                                onboarding.inline_error =
                                    Some("Sync cancelled cleanly".to_string());
                            } else {
                                self.set_info_notice("Sync cancelled cleanly");
                            }
                            return None;
                        }
                        if let Some(progress) = self.sync_progress.as_mut() {
                            progress.mark_failed(err.clone());
                        }
                        if self.quit_after_sync_cancel {
                            self.should_quit = true;
                            return None;
                        }
                        if let Some(onboarding) = self.onboarding.as_mut() {
                            onboarding.sync_status = ReadySyncStatus::Error(err);
                        } else {
                            self.set_error_notice(format!("Sync error: {err}"));
                        }
                        None
                    }
                }
            }
            AppMessage::OnboardingSyncFinished {
                request_id,
                result,
                refreshed,
                probe,
            } => {
                if self.onboarding.is_none() && self.sync_in_flight_req_id == Some(request_id) {
                    self.apply_background_sync_outcome(request_id, result, refreshed);
                } else {
                    self.apply_onboarding_sync_outcome(request_id, result, refreshed, probe);
                }
                None
            }
        }
    }

    fn dispatch_live_snapshot_refresh(&mut self) -> Option<AppEffect> {
        let req = self.alloc_request_id();
        self.live_refresh_in_flight = true;
        self.last_live_refresh_at = Some(Instant::now());
        Some(AppEffect::LoadSnapshot { request_id: req })
    }

    fn maybe_queue_live_refresh(
        &mut self,
        event: &SyncProgressEvent,
        now: Instant,
    ) -> Option<AppEffect> {
        let phase_boundary = event.phase_completed
            && matches!(
                event.phase,
                SyncPhase::ScanningLibrary
                    | SyncPhase::ApplyingSeed
                    | SyncPhase::PullingCatalog
                    | SyncPhase::ReconcilingCatalog
                    | SyncPhase::DownloadingTracks
            );
        let throttled_tick = matches!(
            event.phase,
            SyncPhase::ScanningLibrary | SyncPhase::ApplyingSeed | SyncPhase::DownloadingTracks
        ) && self
            .last_live_refresh_at
            .is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_secs(1));

        if !phase_boundary && !throttled_tick {
            return None;
        }
        if self.live_refresh_in_flight {
            self.live_refresh_queued = true;
            return None;
        }
        self.dispatch_live_snapshot_refresh()
    }

    fn apply_background_sync_outcome(
        &mut self,
        request_id: u64,
        result: Result<String, String>,
        refreshed: Result<LibraryData, String>,
    ) {
        if self.sync_in_flight_req_id != Some(request_id) {
            return;
        }
        self.sync_in_flight_req_id = None;
        self.active_sync_cancel = None;
        self.live_refresh_queued = false;
        self.latest_snapshot_req_id = self.alloc_request_id();

        match refreshed {
            Ok(new_data) => self.apply_library_data(new_data),
            Err(err) => self.set_error_notice(err),
        }

        match result {
            Ok(summary) => {
                if let Some(progress) = self.sync_progress.as_mut() {
                    progress.mark_finished(summary.clone());
                }
                if self.quit_after_sync_cancel {
                    self.should_quit = true;
                    return;
                }
                self.set_info_notice(summary);
            }
            Err(err) if err == CoreError::SyncCancelled.to_string() => {
                self.sync_progress = None;
                if self.quit_after_sync_cancel {
                    self.should_quit = true;
                    return;
                }
                self.set_info_notice("Sync cancelled cleanly");
            }
            Err(err) => {
                if let Some(progress) = self.sync_progress.as_mut() {
                    progress.mark_failed(err.clone());
                }
                if self.quit_after_sync_cancel {
                    self.should_quit = true;
                    return;
                }
                self.set_error_notice(format!("Sync error: {err}"));
            }
        }
    }

    fn apply_onboarding_sync_outcome(
        &mut self,
        request_id: u64,
        result: Result<String, String>,
        refreshed: Result<LibraryData, String>,
        probe: Option<LibraryRootProbe>,
    ) {
        if self.onboarding_req_id != Some(request_id) {
            return;
        }
        self.onboarding_req_id = None;
        self.active_sync_cancel = None;
        self.live_refresh_queued = false;
        self.latest_snapshot_req_id = self.alloc_request_id();
        if let Ok(new_data) = refreshed {
            self.apply_library_data(new_data);
        }
        let pulled_seq = self.data.last_pulled_seq;
        let cancelled = matches!(&result, Err(err) if *err == CoreError::SyncCancelled.to_string());
        if cancelled {
            self.sync_progress = None;
            if self.quit_after_sync_cancel {
                self.should_quit = true;
                return;
            }
        }
        if let Some(onboarding) = self.onboarding.as_mut() {
            if let Some(p) = probe {
                onboarding.library_probe = Some(p);
            }
            onboarding.catalog_seq = pulled_seq;
            match result {
                Ok(msg) => {
                    if let Some(progress) = self.sync_progress.as_mut() {
                        progress.mark_finished(msg.clone());
                    }
                    onboarding.sync_status = ReadySyncStatus::Done(msg);
                }
                Err(_) if cancelled => {
                    onboarding.sync_status = ReadySyncStatus::Idle;
                    onboarding.inline_error = Some("Sync cancelled cleanly".to_string());
                }
                Err(err) => {
                    if let Some(progress) = self.sync_progress.as_mut() {
                        progress.mark_failed(err.clone());
                    }
                    if self.quit_after_sync_cancel {
                        self.should_quit = true;
                        return;
                    }
                    onboarding.sync_status = ReadySyncStatus::Error(err);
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
            Err(err) => self.set_error_notice(err.to_string()),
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
        if self.onboarding.is_some()
            && !matches!(
                current_mode,
                InputMode::ModalOverlay(ModalKind::Help { .. })
            )
        {
            return self.handle_onboarding_key(key, current_mode);
        }

        match current_mode {
            InputMode::ModalOverlay(modal) => self.handle_modal_key(key, modal),
            InputMode::EditField(edit) => {
                self.handle_edit_field_key(key, edit);
                None
            }
            InputMode::OnboardingEdit(_) => None,
            InputMode::Filter => {
                self.handle_filter_key(key);
                None
            }
            InputMode::Browse => self.handle_browse_key(key),
        }
    }

    fn handle_onboarding_key(
        &mut self,
        key: KeyEvent,
        current_mode: InputMode,
    ) -> Option<AppEffect> {
        match current_mode {
            InputMode::ModalOverlay(ModalKind::ConfirmSeedReconcile {
                summary,
                confirm_focused,
            }) => {
                return self.handle_seed_reconcile_modal_key(key, summary, confirm_focused);
            }
            InputMode::ModalOverlay(ModalKind::ConfirmCancelSync { confirm_focused }) => {
                return self.handle_cancel_sync_modal_key(key, confirm_focused);
            }
            _ => {}
        }
        let stage = self.onboarding.as_ref()?.stage;
        match stage {
            OnboardingStage::Welcome => self.handle_onboarding_welcome_key(key),
            OnboardingStage::Form => match current_mode {
                InputMode::OnboardingEdit(edit) => self.handle_onboarding_edit_key(key, edit),
                _ => self.handle_onboarding_form_browse_key(key),
            },
            OnboardingStage::PostInitGate => self.handle_onboarding_post_init_key(key),
            OnboardingStage::DeviceReady => self.handle_onboarding_ready_key(key),
        }
    }

    fn request_library_root_probe(&mut self, path: PathBuf) -> Option<AppEffect> {
        let request_id = self.alloc_request_id();
        self.latest_probe_req_id = request_id;
        Some(AppEffect::ProbeLibraryRoot { request_id, path })
    }

    fn trigger_browse_library_root(&mut self) -> Option<AppEffect> {
        let initial = {
            let onboarding = self.onboarding.as_mut()?;
            if onboarding.browse_in_flight {
                return None;
            }
            onboarding.browse_in_flight = true;
            onboarding.inline_error = None;
            let trimmed = onboarding.library_root.trim();
            (!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
        };
        let request_id = self.alloc_request_id();
        self.browse_in_flight_req_id = Some(request_id);
        Some(AppEffect::BrowseLibraryRoot {
            request_id,
            initial,
        })
    }

    fn commit_onboarding_field_edit(
        &mut self,
        edit: OnboardingFieldEditState,
    ) -> Option<AppEffect> {
        let (needs_probe, library_path) = {
            let onboarding = self.onboarding.as_mut()?;
            let prev_root = onboarding.library_root.clone();
            onboarding.set_form_field_value(edit.field, edit.input.value);
            onboarding.inline_error = None;
            let changed_root = edit.field == OnboardingFormField::LibraryRoot
                && (onboarding.library_root != prev_root || onboarding.library_probe.is_none());
            (changed_root, PathBuf::from(&onboarding.library_root))
        };
        if needs_probe {
            self.request_library_root_probe(library_path)
        } else {
            None
        }
    }

    fn handle_onboarding_welcome_key(&mut self, key: KeyEvent) -> Option<AppEffect> {
        let is_repeat = key.kind == KeyEventKind::Repeat;
        let onboarding = self.onboarding.as_mut()?;
        if !onboarding.anim_settled {
            onboarding.settle_animation();
            return None;
        }
        match key.code {
            KeyCode::Char('q') if !is_repeat => {
                self.should_quit = true;
            }
            KeyCode::Char('?') if !is_repeat => {
                self.open_help_overlay();
            }
            KeyCode::Char('l') | KeyCode::Esc
                if !is_repeat && onboarding.replayed_from_initialized =>
            {
                self.onboarding = None;
                self.active_view = ActiveView::Library;
            }
            KeyCode::Char('1') if !is_repeat => {
                onboarding.welcome_choice = 0;
            }
            KeyCode::Char('2') if !is_repeat => {
                onboarding.welcome_choice = 1;
            }
            KeyCode::Up | KeyCode::Char('k') => {
                onboarding.welcome_choice = if onboarding.welcome_choice == 0 { 1 } else { 0 };
            }
            KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab | KeyCode::BackTab => {
                onboarding.welcome_choice = if onboarding.welcome_choice == 0 { 1 } else { 0 };
            }
            KeyCode::Enter if !is_repeat => {
                let lib_path = {
                    let onboarding = self.onboarding.as_mut()?;
                    onboarding.mode = if onboarding.welcome_choice == 0 {
                        OnboardingMode::Init
                    } else {
                        OnboardingMode::Pair
                    };
                    onboarding.stage = OnboardingStage::Form;
                    onboarding.focused_field = OnboardingFormField::ServerUrl;
                    onboarding.inline_error = None;
                    self.mode = InputMode::OnboardingEdit(
                        onboarding.open_edit_session(OnboardingFormField::ServerUrl),
                    );
                    PathBuf::from(&onboarding.library_root)
                };
                return self.request_library_root_probe(lib_path);
            }
            _ => {}
        }
        None
    }

    fn handle_onboarding_edit_key(
        &mut self,
        key: KeyEvent,
        mut edit: OnboardingFieldEditState,
    ) -> Option<AppEffect> {
        let is_repeat = key.kind == KeyEventKind::Repeat;
        let is_ctrl_r =
            matches!(key.code, KeyCode::Char('r')) && key.modifiers.contains(KeyModifiers::CONTROL);
        let is_ctrl_o =
            matches!(key.code, KeyCode::Char('o')) && key.modifiers.contains(KeyModifiers::CONTROL);

        if is_ctrl_r {
            if !is_repeat && let Some(onboarding) = self.onboarding.as_mut() {
                onboarding.show_secret = !onboarding.show_secret;
            }
            self.mode = InputMode::OnboardingEdit(edit);
            return None;
        }
        if is_ctrl_o {
            if is_repeat {
                self.mode = InputMode::OnboardingEdit(edit);
                return None;
            }
            let _ = self.commit_onboarding_field_edit(edit);
            if let Some(onboarding) = self.onboarding.as_mut() {
                onboarding.focused_field = OnboardingFormField::LibraryRoot;
            }
            self.mode = InputMode::Browse;
            return self.trigger_browse_library_root();
        }

        match key.code {
            KeyCode::Esc if !is_repeat => {
                // Discard uncommitted edits back to [NORMAL] inside Stage 2.
                self.mode = InputMode::Browse;
                None
            }
            KeyCode::Enter if !is_repeat => {
                self.mode = InputMode::Browse;
                self.commit_onboarding_field_edit(edit)
            }
            KeyCode::Esc | KeyCode::Enter => {
                self.mode = InputMode::OnboardingEdit(edit);
                None
            }
            KeyCode::Tab | KeyCode::BackTab => {
                let forward = key.code == KeyCode::Tab;
                let current_field = edit.field;
                let effect = self.commit_onboarding_field_edit(edit);
                if let Some(onboarding) = self.onboarding.as_mut() {
                    let next = OnboardingState::next_field(current_field, forward);
                    onboarding.focused_field = next;
                    if OnboardingState::is_text_field(next) {
                        self.mode = InputMode::OnboardingEdit(onboarding.open_edit_session(next));
                    } else {
                        self.mode = InputMode::Browse;
                    }
                }
                effect
            }
            _ => {
                if matches!(edit.input.handle_key(key), TextInputKeyOutcome::Edited)
                    && let Some(onboarding) = self.onboarding.as_mut()
                {
                    onboarding.inline_error = None;
                }
                self.mode = InputMode::OnboardingEdit(edit);
                None
            }
        }
    }

    fn handle_onboarding_form_browse_key(&mut self, key: KeyEvent) -> Option<AppEffect> {
        let is_repeat = key.kind == KeyEventKind::Repeat;
        let is_ctrl_r =
            matches!(key.code, KeyCode::Char('r')) && key.modifiers.contains(KeyModifiers::CONTROL);
        let is_ctrl_o =
            matches!(key.code, KeyCode::Char('o')) && key.modifiers.contains(KeyModifiers::CONTROL);

        if is_ctrl_r || (!is_repeat && matches!(key.code, KeyCode::Char('v'))) {
            if let Some(onboarding) = self.onboarding.as_mut() {
                onboarding.show_secret = !onboarding.show_secret;
            }
            return None;
        }
        if is_ctrl_o || (!is_repeat && matches!(key.code, KeyCode::Char('b'))) {
            if let Some(onboarding) = self.onboarding.as_mut() {
                onboarding.focused_field = OnboardingFormField::LibraryRoot;
            }
            return self.trigger_browse_library_root();
        }

        match key.code {
            KeyCode::Char('q') if !is_repeat => {
                self.should_quit = true;
                None
            }
            KeyCode::Char('?') if !is_repeat => {
                self.open_help_overlay();
                None
            }
            KeyCode::Esc if !is_repeat => {
                if let Some(onboarding) = self.onboarding.as_mut() {
                    onboarding.return_to_welcome();
                }
                None
            }
            KeyCode::Tab | KeyCode::Down | KeyCode::Char('j') => {
                if let Some(onboarding) = self.onboarding.as_mut() {
                    onboarding.focused_field =
                        OnboardingState::next_field(onboarding.focused_field, true);
                }
                None
            }
            KeyCode::BackTab | KeyCode::Up | KeyCode::Char('k') => {
                if let Some(onboarding) = self.onboarding.as_mut() {
                    onboarding.focused_field =
                        OnboardingState::next_field(onboarding.focused_field, false);
                }
                None
            }
            KeyCode::Left | KeyCode::Right => {
                if !is_repeat
                    && let Some(onboarding) = self.onboarding.as_mut()
                    && onboarding.focused_field == OnboardingFormField::Platform
                {
                    onboarding.platform = onboarding.platform.toggle();
                    onboarding.inline_error = None;
                }
                None
            }
            KeyCode::Char(' ') if !is_repeat => {
                if let Some(onboarding) = self.onboarding.as_mut()
                    && onboarding.focused_field == OnboardingFormField::Platform
                {
                    onboarding.platform = onboarding.platform.toggle();
                    onboarding.inline_error = None;
                }
                None
            }
            KeyCode::Enter if !is_repeat => {
                let focused = self.onboarding.as_ref()?.focused_field;
                match focused {
                    OnboardingFormField::ServerUrl
                    | OnboardingFormField::SecretOrCode
                    | OnboardingFormField::DeviceName
                    | OnboardingFormField::LibraryRoot => {
                        let onboarding = self.onboarding.as_ref()?;
                        self.mode =
                            InputMode::OnboardingEdit(onboarding.open_edit_session(focused));
                        None
                    }
                    OnboardingFormField::Platform => {
                        if let Some(onboarding) = self.onboarding.as_mut() {
                            onboarding.platform = onboarding.platform.toggle();
                        }
                        None
                    }
                    OnboardingFormField::Back => {
                        if let Some(onboarding) = self.onboarding.as_mut() {
                            onboarding.return_to_welcome();
                        }
                        None
                    }
                    OnboardingFormField::Submit => {
                        let validated = {
                            let onboarding = self.onboarding.as_mut()?;
                            if onboarding.connect_in_flight {
                                return None;
                            }
                            if let Err(err) = onboarding.validate_form() {
                                onboarding.inline_error = Some(err);
                                return None;
                            }
                            onboarding.connect_in_flight = true;
                            onboarding.inline_error = None;
                            (
                                onboarding.mode,
                                onboarding.server_url.trim().to_string(),
                                onboarding.pairing_code.trim().to_string(),
                                onboarding.bootstrap_secret.clone(),
                                onboarding.device_name.trim().to_string(),
                                onboarding.platform.as_str().to_string(),
                                PathBuf::from(onboarding.library_root.trim()),
                            )
                        };
                        let request_id = self.alloc_request_id();
                        self.onboarding_req_id = Some(request_id);
                        let (
                            mode,
                            server_url,
                            code,
                            bootstrap_secret,
                            device_name,
                            platform,
                            library_root,
                        ) = validated;
                        match mode {
                            OnboardingMode::Init => Some(AppEffect::OnboardingInit {
                                request_id,
                                params: Box::new(OnboardingInitParams {
                                    server_url,
                                    bootstrap_secret,
                                    device_name,
                                    platform,
                                    library_root,
                                }),
                            }),
                            OnboardingMode::Pair => Some(AppEffect::OnboardingPair {
                                request_id,
                                params: Box::new(OnboardingPairParams {
                                    server_url,
                                    code,
                                    device_name,
                                    platform,
                                    library_root,
                                }),
                            }),
                        }
                    }
                }
            }
            _ => None,
        }
    }

    fn handle_onboarding_post_init_key(&mut self, key: KeyEvent) -> Option<AppEffect> {
        let is_repeat = key.kind == KeyEventKind::Repeat;
        match key.code {
            KeyCode::Char('q') if !is_repeat => {
                self.should_quit = true;
                None
            }
            KeyCode::Char('?') if !is_repeat => {
                self.open_help_overlay();
                None
            }
            KeyCode::Esc if !is_repeat => {
                if let Some(onboarding) = self.onboarding.as_mut() {
                    onboarding.return_to_welcome();
                }
                None
            }
            KeyCode::Up
            | KeyCode::Char('k')
            | KeyCode::Down
            | KeyCode::Char('j')
            | KeyCode::Tab
            | KeyCode::BackTab => {
                if let Some(onboarding) = self.onboarding.as_mut() {
                    onboarding.gate_choice = if onboarding.gate_choice == 0 { 1 } else { 0 };
                }
                None
            }
            KeyCode::Char('c') if !is_repeat => {
                let clipboard = self.backend.clipboard.clone();
                if let Some(onboarding) = self.onboarding.as_mut()
                    && let Some(qr) = onboarding.qr.as_mut()
                {
                    match clipboard.write_text(&qr.uri) {
                        Ok(()) => {
                            qr.copied = true;
                            onboarding.inline_error = None;
                        }
                        Err(err) => {
                            onboarding.inline_error = Some(format!(
                                "Clipboard unavailable ({err}) — copy the Pair URI shown above"
                            ));
                        }
                    }
                }
                None
            }
            KeyCode::Enter if !is_repeat => {
                let should_mint = {
                    let onboarding = self.onboarding.as_mut()?;
                    if onboarding.mint_in_flight {
                        return None;
                    }
                    if onboarding.gate_choice == 1 {
                        onboarding.stage = OnboardingStage::DeviceReady;
                        onboarding.ready_choice = 0;
                        onboarding.inline_error = None;
                        return None;
                    }
                    let needs_mint = onboarding
                        .qr
                        .as_ref()
                        .is_none_or(|qr| qr.expires_at <= onboarding.qr_now);
                    if !needs_mint {
                        onboarding.stage = OnboardingStage::DeviceReady;
                        onboarding.ready_choice = 0;
                        onboarding.inline_error = None;
                        return None;
                    }
                    onboarding.mint_in_flight = true;
                    onboarding.inline_error = None;
                    Some(onboarding.server_url.trim().to_string())
                };
                if let Some(server_url) = should_mint {
                    let request_id = self.alloc_request_id();
                    self.onboarding_req_id = Some(request_id);
                    Some(AppEffect::MintPairingCode {
                        request_id,
                        server_url,
                    })
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn finish_onboarding_to_library(&mut self) {
        let in_flight = self.onboarding.as_ref().is_some_and(|o| {
            matches!(
                o.sync_status,
                ReadySyncStatus::Planning | ReadySyncStatus::Syncing
            )
        });
        let done_notice = self.onboarding.as_ref().and_then(|o| match &o.sync_status {
            ReadySyncStatus::Done(msg) => Some(msg.clone()),
            _ => None,
        });
        let pending_plan = self
            .onboarding
            .as_mut()
            .and_then(|o| o.pending_reconcile_plan.take());
        if in_flight && let Some(req_id) = self.onboarding_req_id.take() {
            self.sync_in_flight_req_id = Some(req_id);
            if let Some(progress) = self.sync_progress.as_mut() {
                progress.origin = SyncOrigin::Background;
            }
        } else {
            self.sync_progress = None;
        }
        self.pending_background_reconcile_plan = pending_plan;
        self.onboarding = None;
        self.mode = InputMode::Browse;
        self.active_view = ActiveView::Library;
        self.focus = LibraryPane::Tracks;
        self.reload_now();
        if in_flight {
            self.set_info_notice("Sync running in background — Library refreshes automatically");
        } else if let Some(msg) = done_notice {
            self.set_info_notice(msg);
        }
    }

    fn request_quit_or_confirm_cancel(&mut self) {
        if self.is_any_sync_in_flight() {
            if self.sync_progress.as_ref().is_some_and(|p| p.cancelling) {
                self.should_quit = true;
            } else {
                self.mode = InputMode::ModalOverlay(ModalKind::ConfirmCancelSync {
                    confirm_focused: false,
                });
            }
        } else {
            self.should_quit = true;
        }
    }

    fn start_onboarding_first_sync(&mut self) -> Option<AppEffect> {
        let need_plan = self.data.last_pulled_seq == 0;
        let request_id = self.alloc_request_id();
        let cancel = SyncCancelToken::new();
        self.onboarding_req_id = Some(request_id);
        self.active_sync_cancel = Some(cancel.clone());
        let initial_phase = if need_plan {
            SyncPhase::PlanningSeed
        } else {
            SyncPhase::PullingCatalog
        };
        self.sync_progress = Some(SyncLiveState::new(
            SyncOrigin::FirstRun,
            initial_phase,
            self.reduced_motion,
        ));
        if let Some(onboarding) = self.onboarding.as_mut() {
            onboarding.inline_error = None;
            onboarding.sync_status = if need_plan {
                ReadySyncStatus::Planning
            } else {
                ReadySyncStatus::Syncing
            };
        }
        if need_plan {
            Some(AppEffect::PlanOnboardingReconcile { request_id, cancel })
        } else {
            Some(AppEffect::OnboardingFirstSync { request_id, cancel })
        }
    }

    fn handle_onboarding_ready_key(&mut self, key: KeyEvent) -> Option<AppEffect> {
        let is_repeat = key.kind == KeyEventKind::Repeat;
        let sync_status = self.onboarding.as_ref()?.sync_status.clone();
        let in_flight = matches!(
            sync_status,
            ReadySyncStatus::Planning | ReadySyncStatus::Syncing
        );

        match key.code {
            KeyCode::Char('q') if !is_repeat => {
                self.request_quit_or_confirm_cancel();
                None
            }
            KeyCode::Esc if !is_repeat && in_flight => {
                self.request_quit_or_confirm_cancel();
                None
            }
            KeyCode::Char('?') if !is_repeat => {
                self.open_help_overlay();
                None
            }
            KeyCode::Char('l') if !is_repeat => {
                self.finish_onboarding_to_library();
                None
            }
            KeyCode::Char('b') if !is_repeat && in_flight => {
                self.finish_onboarding_to_library();
                None
            }
            KeyCode::Up
            | KeyCode::Char('k')
            | KeyCode::Down
            | KeyCode::Char('j')
            | KeyCode::Tab
            | KeyCode::BackTab
                if matches!(sync_status, ReadySyncStatus::Idle) =>
            {
                if let Some(onboarding) = self.onboarding.as_mut() {
                    onboarding.ready_choice = if onboarding.ready_choice == 0 { 1 } else { 0 };
                }
                None
            }
            KeyCode::Enter if !is_repeat => match sync_status {
                ReadySyncStatus::Idle => {
                    let choice = self.onboarding.as_ref()?.ready_choice;
                    if choice == 1 {
                        self.finish_onboarding_to_library();
                        None
                    } else {
                        self.start_onboarding_first_sync()
                    }
                }
                ReadySyncStatus::Planning | ReadySyncStatus::Syncing => None,
                ReadySyncStatus::Done(_) => {
                    self.finish_onboarding_to_library();
                    None
                }
                ReadySyncStatus::Error(_) => self.start_onboarding_first_sync(),
            },
            _ => None,
        }
    }

    fn handle_seed_reconcile_modal_key(
        &mut self,
        key: KeyEvent,
        summary: lomus_core::SeedReconcileSummary,
        confirm_focused: bool,
    ) -> Option<AppEffect> {
        let is_repeat = key.kind == KeyEventKind::Repeat;
        match key.code {
            KeyCode::Esc if !is_repeat => {
                self.mode = InputMode::Browse;
                self.pending_background_reconcile_plan = None;
                if let Some(onboarding) = self.onboarding.as_mut() {
                    onboarding.pending_reconcile_plan = None;
                    onboarding.sync_status = ReadySyncStatus::Idle;
                }
                None
            }
            KeyCode::Tab
            | KeyCode::BackTab
            | KeyCode::Left
            | KeyCode::Right
            | KeyCode::Char('h')
            | KeyCode::Char('l') => {
                self.mode = InputMode::ModalOverlay(ModalKind::ConfirmSeedReconcile {
                    summary,
                    confirm_focused: !confirm_focused,
                });
                None
            }
            KeyCode::Enter if !is_repeat => {
                if !confirm_focused {
                    self.mode = InputMode::Browse;
                    self.pending_background_reconcile_plan = None;
                    if let Some(onboarding) = self.onboarding.as_mut() {
                        onboarding.pending_reconcile_plan = None;
                        onboarding.sync_status = ReadySyncStatus::Idle;
                    }
                    return None;
                }
                let plan = self
                    .onboarding
                    .as_mut()
                    .and_then(|o| o.pending_reconcile_plan.take())
                    .or_else(|| self.pending_background_reconcile_plan.take())?;
                self.mode = InputMode::Browse;
                let request_id = self.alloc_request_id();
                let cancel = SyncCancelToken::new();
                self.active_sync_cancel = Some(cancel.clone());
                let origin = if self.onboarding.is_some() {
                    self.onboarding_req_id = Some(request_id);
                    if let Some(onboarding) = self.onboarding.as_mut() {
                        onboarding.sync_status = ReadySyncStatus::Syncing;
                    }
                    SyncOrigin::FirstRun
                } else {
                    self.sync_in_flight_req_id = Some(request_id);
                    SyncOrigin::Background
                };
                self.sync_progress = Some(SyncLiveState::new(
                    origin,
                    SyncPhase::ApplyingSeed,
                    self.reduced_motion,
                ));
                Some(AppEffect::ApplyOnboardingReconcile {
                    request_id,
                    plan: Box::new(plan),
                    cancel,
                })
            }
            _ => None,
        }
    }

    fn handle_cancel_sync_modal_key(
        &mut self,
        key: KeyEvent,
        confirm_focused: bool,
    ) -> Option<AppEffect> {
        let is_repeat = key.kind == KeyEventKind::Repeat;
        match key.code {
            KeyCode::Esc if !is_repeat => {
                self.mode = InputMode::Browse;
                None
            }
            KeyCode::Char('q') if !is_repeat => {
                if self.sync_progress.as_ref().is_some_and(|p| p.cancelling) {
                    self.should_quit = true;
                }
                None
            }
            KeyCode::Tab
            | KeyCode::BackTab
            | KeyCode::Left
            | KeyCode::Right
            | KeyCode::Char('h')
            | KeyCode::Char('l') => {
                self.mode = InputMode::ModalOverlay(ModalKind::ConfirmCancelSync {
                    confirm_focused: !confirm_focused,
                });
                None
            }
            KeyCode::Enter if !is_repeat => {
                self.mode = InputMode::Browse;
                if confirm_focused {
                    if let Some(cancel) = &self.active_sync_cancel {
                        cancel.cancel();
                    }
                    if let Some(progress) = self.sync_progress.as_mut() {
                        progress.cancelling = true;
                    }
                    self.quit_after_sync_cancel = true;
                }
                None
            }
            _ => None,
        }
    }

    fn handle_browse_key(&mut self, key: KeyEvent) -> Option<AppEffect> {
        let is_repeat = key.kind == KeyEventKind::Repeat;

        // Clear transient non-fatal notice on explicit action keys when appropriate.
        match key.code {
            KeyCode::Char('q') if !is_repeat => {
                self.request_quit_or_confirm_cancel();
                return None;
            }
            KeyCode::Esc
                if !is_repeat
                    && (self.active_view != ActiveView::Library
                        || self.filter_input.value.is_empty())
                    && self.is_any_sync_in_flight() =>
            {
                self.request_quit_or_confirm_cancel();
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
            KeyCode::Char('d') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.move_cursor(8);
                return None;
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.move_cursor(-8);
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
                    if self.focus == LibraryPane::Inspector && self.breakpoint == Breakpoint::Medium
                    {
                        self.focus = LibraryPane::Tracks;
                    }
                    self.set_info_notice("Selection cleared");
                }
            }
            KeyCode::Char('a') => {
                if self.is_batch_mode() {
                    self.apply_pending_batch_changes();
                }
            }
            KeyCode::Char('i') | KeyCode::Char('e') => {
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
            _ => {
                if self.filter_input.handle_key(key) == TextInputKeyOutcome::Edited {
                    self.recompute_filtered_tracks(None);
                }
            }
        }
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

    fn return_after_field_edit(&mut self, from_drawer: bool) {
        self.mode = if from_drawer {
            InputMode::ModalOverlay(ModalKind::DetailDrawer)
        } else {
            InputMode::Browse
        };
    }

    fn handle_edit_field_key(&mut self, key: KeyEvent, mut edit: BatchFieldEditState) {
        match key.code {
            KeyCode::Esc => {
                self.return_after_field_edit(edit.from_drawer);
            }
            KeyCode::Enter => {
                let from_drawer = edit.from_drawer;
                match self.commit_batch_field_edit(edit) {
                    Ok(()) => self.return_after_field_edit(from_drawer),
                    Err(failed) => self.mode = InputMode::EditField(failed),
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
                        if let Some(row_pos) = batch_action_rows(&self.data)
                            .iter()
                            .position(|r| *r == BatchActionRow::TagField(next_field))
                        {
                            self.batch_editor.cursor = row_pos;
                        }
                        self.open_batch_field_edit(next_field, from_drawer);
                    }
                    Err(failed) => self.mode = InputMode::EditField(failed),
                }
            }
            _ => match edit.input.handle_key(key) {
                TextInputKeyOutcome::Edited => {
                    edit.error = None;
                    self.mode = InputMode::EditField(edit);
                }
                TextInputKeyOutcome::MovedCursor | TextInputKeyOutcome::Ignored => {
                    self.mode = InputMode::EditField(edit);
                }
            },
        }
    }

    fn handle_modal_key(&mut self, key: KeyEvent, modal: ModalKind) -> Option<AppEffect> {
        let is_repeat = key.kind == KeyEventKind::Repeat;
        match modal {
            ModalKind::Help { scroll } => match key.code {
                KeyCode::Esc | KeyCode::Char('?') | KeyCode::Char('q') if !is_repeat => {
                    self.close_help_overlay();
                }
                KeyCode::Char('d') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.mode = InputMode::ModalOverlay(ModalKind::Help {
                        scroll: scroll.saturating_add(8),
                    });
                }
                KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.mode = InputMode::ModalOverlay(ModalKind::Help {
                        scroll: scroll.saturating_sub(8),
                    });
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
                    match self
                        .backend
                        .open_session()
                        .and_then(|session| session.create_playlist(&input.value))
                    {
                        Ok(created) => {
                            self.selected_playlist_id = Some(created.playlist_id);
                            self.mode = InputMode::Browse;
                            self.reload_now();
                            self.set_info_notice(format!("Created Playlist '{}'", created.name));
                        }
                        Err(err) => {
                            error = Some(err.to_string());
                            self.mode =
                                InputMode::ModalOverlay(ModalKind::CreatePlaylist { input, error });
                        }
                    }
                }
                _ => {
                    let next_err = match input.handle_key(key) {
                        TextInputKeyOutcome::Edited => None,
                        TextInputKeyOutcome::MovedCursor | TextInputKeyOutcome::Ignored => error,
                    };
                    self.mode = InputMode::ModalOverlay(ModalKind::CreatePlaylist {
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
                    match self
                        .backend
                        .open_session()
                        .and_then(|session| session.rename_playlist(playlist_id, &input.value))
                    {
                        Ok(res) => {
                            self.mode = InputMode::Browse;
                            self.reload_now();
                            self.surface_operation_warnings(
                                &res.warnings,
                                format!("Renamed Playlist -> '{}'", res.playlist.name),
                            );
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
                _ => {
                    let next_err = match input.handle_key(key) {
                        TextInputKeyOutcome::Edited => None,
                        TextInputKeyOutcome::MovedCursor | TextInputKeyOutcome::Ignored => error,
                    };
                    self.mode = InputMode::ModalOverlay(ModalKind::RenamePlaylist {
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
                    match self
                        .backend
                        .open_session()
                        .and_then(|session| session.tombstone_playlist(playlist_id))
                    {
                        Ok(warnings) => {
                            self.selected_playlist_id = None;
                            self.playlist_cursor = 0;
                            self.mode = InputMode::Browse;
                            self.reload_now();
                            self.surface_operation_warnings(
                                &warnings,
                                format!("Moved Playlist '{playlist_name}' to Trash"),
                            );
                        }
                        Err(err) => {
                            self.mode = InputMode::Browse;
                            self.set_error_notice(err.to_string());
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
                    match self.backend.open_session().and_then(|session| {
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
                            self.mode = InputMode::Browse;
                            self.reload_now();
                            self.surface_operation_warnings(
                                &res.warnings,
                                format!("Moved {} Track(s) to .lomus/trash/", res.tracks_updated),
                            );
                        }
                        Err(err) => {
                            self.mode = InputMode::Browse;
                            self.set_error_notice(err.to_string());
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
                KeyCode::Esc | KeyCode::Char('i') | KeyCode::Char('e') if !is_repeat => {
                    self.mode = InputMode::Browse;
                }
                KeyCode::Char('?') if !is_repeat => self.open_help_overlay(),
                KeyCode::Char('j') | KeyCode::Down => self.move_inspector_cursor(1),
                KeyCode::Char('k') | KeyCode::Up => self.move_inspector_cursor(-1),
                KeyCode::Char(' ') | KeyCode::Enter if !is_repeat => {
                    self.activate_inspector_row();
                }
                KeyCode::Char('a') if !is_repeat => {
                    if self.is_batch_mode() {
                        self.apply_pending_batch_changes();
                    }
                }
                KeyCode::Char('d') | KeyCode::Delete if !is_repeat => {
                    if self.is_batch_mode() {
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
            ModalKind::ConfirmSeedReconcile {
                summary,
                confirm_focused,
            } => {
                return self.handle_seed_reconcile_modal_key(key, summary, confirm_focused);
            }
            ModalKind::ConfirmCancelSync { confirm_focused } => {
                return self.handle_cancel_sync_modal_key(key, confirm_focused);
            }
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
            self.set_info_notice("All Tracks cannot be renamed");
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
            self.set_info_notice("All Tracks cannot be moved to Trash");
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
        if self.breakpoint == Breakpoint::Medium {
            self.mode = InputMode::ModalOverlay(ModalKind::DetailDrawer);
        } else {
            self.focus = LibraryPane::Inspector;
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
        if self.breakpoint == Breakpoint::Medium {
            self.mode = InputMode::ModalOverlay(ModalKind::DetailDrawer);
        } else {
            self.focus = LibraryPane::Inspector;
        }
    }

    fn cycle_focus(&mut self, forward: bool) {
        let order: &[LibraryPane] = match self.breakpoint {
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
        if self.is_batch_mode() {
            batch_action_rows(&self.data).len()
        } else {
            self.custom_playlist_count()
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
        if self.is_batch_mode() {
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

        match self
            .backend
            .open_session()
            .and_then(|session| session.batch_update_tracks(&[track_id], &update))
        {
            Ok(res) => {
                self.reload_now();
                let ok_msg = if currently_member {
                    "Removed Playlist Membership".to_string()
                } else {
                    "Added Playlist Membership".to_string()
                };
                self.surface_operation_warnings(&res.warnings, ok_msg);
            }
            Err(err) => self.set_error_notice(err.to_string()),
        }
    }

    fn activate_batch_row(&mut self) {
        let rows = batch_action_rows(&self.data);
        let Some(&row) = rows.get(self.batch_editor.cursor) else {
            return;
        };
        let from_drawer = matches!(self.mode, InputMode::ModalOverlay(ModalKind::DetailDrawer));

        match row {
            BatchActionRow::Playlist(pid) => {
                let selected = self.selected_tracks();
                let current = effective_batch_membership_state(&selected, pid, &self.batch_editor);
                let next_on = current.next_toggle() == super::state::TriState::On;
                self.batch_editor.membership_overrides.insert(pid, next_on);
            }
            BatchActionRow::TagField(field) => {
                self.open_batch_field_edit(field, from_drawer);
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

    fn open_batch_field_edit(&mut self, field: BatchTagField, from_drawer: bool) {
        let selected = self.selected_tracks();
        let initial = match effective_shared_tag_state(&selected, field, &self.batch_editor) {
            SharedTagState::Uniform(v) => v,
            SharedTagState::Empty | SharedTagState::Mixed => String::new(),
        };
        self.mode = InputMode::EditField(BatchFieldEditState {
            field,
            input: TextInput::new(initial),
            error: None,
            from_drawer,
        });
    }

    fn apply_pending_batch_changes(&mut self) {
        if !self.data.initialized {
            self.set_error_notice("Device not initialized — run lomus init or lomus pair");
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

        match self
            .backend
            .open_session()
            .and_then(|session| session.batch_update_tracks(&track_ids, &update))
        {
            Ok(res) => {
                self.batch_editor.reset();
                if matches!(self.mode, InputMode::ModalOverlay(ModalKind::DetailDrawer)) {
                    self.mode = InputMode::Browse;
                }
                self.reload_now();
                self.surface_operation_warnings(
                    &res.warnings,
                    format!("Applied batch edits to {} Track(s)", res.tracks_updated),
                );
            }
            Err(err) => self.set_error_notice(err.to_string()),
        }
    }

    fn trigger_sync(&mut self) -> Option<AppEffect> {
        if !self.data.initialized {
            self.set_error_notice("Device not initialized — run lomus init or lomus pair");
            return None;
        }
        if self.sync_in_flight_req_id.is_some() {
            self.set_info_notice("Sync already running…");
            return None;
        }
        let req = self.alloc_request_id();
        let cancel = SyncCancelToken::new();
        self.sync_in_flight_req_id = Some(req);
        self.active_sync_cancel = Some(cancel.clone());
        self.sync_progress = Some(SyncLiveState::new(
            SyncOrigin::Background,
            SyncPhase::PullingCatalog,
            self.reduced_motion,
        ));
        self.notice = None;
        Some(AppEffect::RunSync {
            request_id: req,
            cancel,
        })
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
    run_interactive_tui_with_options(backend, false).await
}

/// Runs the production interactive TUI with optional `--welcome` onboarding replay.
pub async fn run_interactive_tui_with_options(
    backend: TuiBackend,
    force_welcome: bool,
) -> anyhow::Result<()> {
    let theme = Theme::from_env();
    let reduced_motion = is_reduced_motion_env();
    let (init_w, init_h) = crossterm::terminal::size().unwrap_or((120, 40));
    let mut app = TuiApp::new_with_options(
        backend.clone(),
        theme,
        init_w,
        init_h,
        force_welcome,
        reduced_motion,
    )?;
    if let Some(onboarding) = app.onboarding.as_mut() {
        onboarding.apply_env_defaults();
    }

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
        app.tick(Instant::now());
        terminal.draw(|frame| app.render(frame))?;
        if app.should_quit {
            break;
        }

        let tick_duration = app.tick_interval();

        tokio::select! {
            maybe_msg = rx.recv() => {
                if let Some(msg) = maybe_msg {
                    if let Some(effect) = app.apply_message(msg) {
                        spawn_effect_with_progress(&app.backend, &tx, Some(&tx), effect);
                    }
                    // Coalesce bursts of progress events before redrawing one frame.
                    while let Ok(next_msg) = rx.try_recv() {
                        if let Some(effect) = app.apply_message(next_msg) {
                            spawn_effect_with_progress(&app.backend, &tx, Some(&tx), effect);
                        }
                    }
                }
            }
            maybe_event = events.next() => {
                match maybe_event {
                    Some(Ok(Event::Key(key))) => {
                        if let Some(effect) = app.handle_key_event(key) {
                            spawn_effect_with_progress(&app.backend, &tx, Some(&tx), effect);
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
            _ = sleep_if_tick(tick_duration) => {
                app.tick(Instant::now());
            }
        }
    }

    Ok(())
}

async fn sleep_if_tick(duration: Option<Duration>) {
    match duration {
        Some(d) => tokio::time::sleep(d).await,
        None => std::future::pending().await,
    }
}

/// Spawns non-blocking background work for an [`AppEffect`] without intermediate progress messages.
pub fn spawn_effect(
    backend: &TuiBackend,
    tx: &mpsc::UnboundedSender<AppMessage>,
    effect: AppEffect,
) {
    spawn_effect_with_progress(backend, tx, None, effect);
}

fn build_progress_observer(
    progress_tx: Option<&mpsc::UnboundedSender<AppMessage>>,
    request_id: u64,
) -> Option<SyncObserver> {
    progress_tx.map(|ptx| {
        let ptx = ptx.clone();
        Arc::new(move |event: SyncProgressEvent| {
            let _ = ptx.send(AppMessage::SyncProgress { request_id, event });
        }) as SyncObserver
    })
}

/// Spawns non-blocking background work for an [`AppEffect`], optionally streaming live progress events.
pub fn spawn_effect_with_progress(
    backend: &TuiBackend,
    tx: &mpsc::UnboundedSender<AppMessage>,
    progress_tx: Option<&mpsc::UnboundedSender<AppMessage>>,
    effect: AppEffect,
) {
    let backend = backend.clone();
    let tx = tx.clone();
    let progress_tx = progress_tx.cloned();
    tokio::spawn(async move {
        match effect {
            AppEffect::LoadSnapshot { request_id } => {
                let b = backend.clone();
                let result = tokio::task::spawn_blocking(move || {
                    b.load_library_data().map_err(|e| e.to_string())
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
                let _ = tx.send(AppMessage::SnapshotLoaded { request_id, result });
            }
            AppEffect::RunSync { request_id, cancel } => {
                let observer = build_progress_observer(progress_tx.as_ref(), request_id);
                let result = backend
                    .run_sync_with(observer, Some(cancel))
                    .await
                    .map_err(|e| e.to_string());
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
            AppEffect::ProbeLibraryRoot { request_id, path } => {
                let probe = tokio::task::spawn_blocking(move || probe_library_root(&path))
                    .await
                    .unwrap_or_else(|e| LibraryRootProbe {
                        path: String::new(),
                        exists: false,
                        is_dir: false,
                        playlist_count: 0,
                        audio_file_count: 0,
                        error: Some(e.to_string()),
                    });
                let _ = tx.send(AppMessage::LibraryRootProbed { request_id, probe });
            }
            AppEffect::BrowseLibraryRoot {
                request_id,
                initial,
            } => {
                let result = backend.directory_picker.pick_directory(initial).await;
                let _ = tx.send(AppMessage::DirectoryPicked { request_id, result });
            }
            AppEffect::OnboardingInit { request_id, params } => {
                let lib_root = params.library_root.clone();
                let auth_backend = backend.clone();
                spawn_onboarding_auth(
                    &backend,
                    &tx,
                    request_id,
                    OnboardingMode::Init,
                    lib_root,
                    async move {
                        let adapters = auth_backend.session_adapters();
                        SyncSession::init_with(
                            auth_backend.store,
                            auth_backend.credentials,
                            InitOptions {
                                server_url: &params.server_url,
                                name: &params.device_name,
                                platform: &params.platform,
                                bootstrap_secret: &params.bootstrap_secret,
                                library_root: &params.library_root,
                            },
                            adapters,
                        )
                        .await
                        .map(|(_session, resp)| resp.catalog_seq)
                        .map_err(|e| e.to_string())
                    },
                )
                .await;
            }
            AppEffect::OnboardingPair { request_id, params } => {
                let lib_root = params.library_root.clone();
                let auth_backend = backend.clone();
                spawn_onboarding_auth(
                    &backend,
                    &tx,
                    request_id,
                    OnboardingMode::Pair,
                    lib_root,
                    async move {
                        let adapters = auth_backend.session_adapters();
                        SyncSession::pair_with(
                            auth_backend.store,
                            auth_backend.credentials,
                            PairOptions {
                                server_url: &params.server_url,
                                code: &params.code,
                                name: &params.device_name,
                                platform: &params.platform,
                                library_root: &params.library_root,
                            },
                            adapters,
                        )
                        .await
                        .map(|(_session, resp)| resp.catalog_seq)
                        .map_err(|e| e.to_string())
                    },
                )
                .await;
            }
            AppEffect::MintPairingCode {
                request_id,
                server_url,
            } => {
                let result = async {
                    let session = backend.open_session()?;
                    let minted = session.mint_pairing_code(None).await?;
                    let uri = build_pairing_uri(&server_url, &minted.code);
                    let qr_lines = build_qr_lines(&uri, true).unwrap_or_default();
                    Ok::<_, CoreError>(MintedPairQr {
                        code: minted.code,
                        uri,
                        expires_at: minted.expires_at,
                        qr_lines,
                        copied: false,
                    })
                }
                .await
                .map_err(|e| e.to_string());
                let _ = tx.send(AppMessage::PairingCodeMinted { request_id, result });
            }
            AppEffect::PlanOnboardingReconcile { request_id, cancel } => {
                let observer = build_progress_observer(progress_tx.as_ref(), request_id);
                let result = async {
                    let session = backend.open_session()?;
                    session
                        .plan_seed_reconciliation_with_options(observer, Some(cancel))
                        .await
                }
                .await
                .map(Box::new)
                .map_err(|e| e.to_string());
                let _ = tx.send(AppMessage::OnboardingReconcilePlanned { request_id, result });
            }
            AppEffect::ApplyOnboardingReconcile {
                request_id,
                plan,
                cancel,
            } => {
                let observer = build_progress_observer(progress_tx.as_ref(), request_id);
                let result = async {
                    let session = backend.open_session()?;
                    let outcome = session
                        .apply_seed_reconciliation_with_options(
                            *plan,
                            observer.clone(),
                            Some(cancel.clone()),
                        )
                        .await?;
                    let summary = session
                        .sync_with(SyncRunOptions {
                            progress: observer,
                            cancel: Some(cancel),
                            ..SyncRunOptions::default()
                        })
                        .await?;
                    let blobs = summary.staged_blobs
                        + summary.downloaded_tracks
                        + summary.downloaded_cover_arts;
                    let mut msg = if blobs > 0 {
                        format!(
                            "Reconciled {} matched / {} quarantined · pulled {} delta(s) · transferred {} blob(s)",
                            outcome.summary.matched_tracks,
                            outcome.trashed_files,
                            summary.pulled_deltas,
                            blobs
                        )
                    } else {
                        format!(
                            "Reconciled {} matched / {} quarantined · pulled {} delta(s)",
                            outcome.summary.matched_tracks,
                            outcome.trashed_files,
                            summary.pulled_deltas
                        )
                    };
                    let deferred = outcome.deferred_fs_ops + summary.deferred_fs_ops;
                    let mut warnings = outcome.warnings;
                    warnings.extend(summary.warnings);
                    append_onboarding_warnings(&mut msg, deferred, &warnings);
                    Ok::<_, CoreError>(msg)
                }
                .await
                .map_err(|e| e.to_string());
                let (refreshed, probe) = load_data_and_registered_probe(&backend).await;
                let _ = tx.send(AppMessage::OnboardingSyncFinished {
                    request_id,
                    result,
                    refreshed,
                    probe,
                });
            }
            AppEffect::OnboardingFirstSync { request_id, cancel } => {
                let observer = build_progress_observer(progress_tx.as_ref(), request_id);
                let result = async {
                    let session = backend.open_session()?;
                    let summary = session
                        .sync_with(SyncRunOptions {
                            progress: observer,
                            cancel: Some(cancel),
                            ..SyncRunOptions::default()
                        })
                        .await?;
                    let blobs = summary.staged_blobs
                        + summary.downloaded_tracks
                        + summary.downloaded_cover_arts;
                    let mut msg = if blobs > 0 {
                        format!(
                            "Synced: pushed {}, pulled {}, transferred {} blob(s)",
                            summary.pushed_mutations, summary.pulled_deltas, blobs
                        )
                    } else {
                        format!(
                            "Synced: pushed {}, pulled {}",
                            summary.pushed_mutations, summary.pulled_deltas
                        )
                    };
                    append_onboarding_warnings(
                        &mut msg,
                        summary.deferred_fs_ops,
                        &summary.warnings,
                    );
                    Ok::<_, CoreError>(msg)
                }
                .await
                .map_err(|e| e.to_string());
                let (refreshed, probe) = load_data_and_registered_probe(&backend).await;
                let _ = tx.send(AppMessage::OnboardingSyncFinished {
                    request_id,
                    result,
                    refreshed,
                    probe,
                });
            }
        }
    });
}

async fn spawn_onboarding_auth<F>(
    backend: &TuiBackend,
    tx: &mpsc::UnboundedSender<AppMessage>,
    request_id: u64,
    mode: OnboardingMode,
    library_root: PathBuf,
    auth_future: F,
) where
    F: Future<Output = Result<i64, String>>,
{
    let result = match std::fs::create_dir_all(&library_root) {
        Ok(()) => auth_future.await,
        Err(err) => Err(format!("Cannot prepare Library Root: {err}")),
    };
    let (refreshed, probe) = load_data_and_probe(backend, &library_root).await;
    let _ = tx.send(AppMessage::OnboardingAuthFinished {
        request_id,
        mode,
        result,
        refreshed,
        probe,
    });
}

fn append_onboarding_warnings(out: &mut String, deferred_fs_ops: usize, warnings: &[String]) {
    if deferred_fs_ops > 0 {
        out.push_str(&format!(" · deferred_fs_ops={deferred_fs_ops}"));
    }
    for w in warnings {
        out.push_str(&format!(" · Warning: {w}"));
    }
}

async fn load_data_and_probe(
    backend: &TuiBackend,
    library_root: &std::path::Path,
) -> (Result<LibraryData, String>, LibraryRootProbe) {
    let b = backend.clone();
    let root = library_root.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let data = b.load_library_data().map_err(|e| e.to_string());
        let probe = probe_library_root(&root);
        (data, probe)
    })
    .await
    .unwrap_or_else(|e| {
        (
            Err(e.to_string()),
            LibraryRootProbe {
                path: library_root.to_string_lossy().into_owned(),
                exists: false,
                is_dir: false,
                playlist_count: 0,
                audio_file_count: 0,
                error: Some(e.to_string()),
            },
        )
    })
}

async fn load_data_and_registered_probe(
    backend: &TuiBackend,
) -> (Result<LibraryData, String>, Option<LibraryRootProbe>) {
    let b = backend.clone();
    tokio::task::spawn_blocking(move || {
        let data = b.load_library_data().map_err(|e| e.to_string());
        let probe = data
            .as_ref()
            .ok()
            .and_then(|d| d.library_root.as_deref())
            .map(probe_library_root);
        (data, probe)
    })
    .await
    .unwrap_or_else(|e| (Err(e.to_string()), None))
}
