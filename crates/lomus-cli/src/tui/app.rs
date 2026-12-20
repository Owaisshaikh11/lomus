use super::devices_view::{DevicesViewAction, DevicesViewWorkflow};
use super::effect_runner::TuiEffectRunner;
use super::hygiene_view::{HygieneViewAction, HygieneViewWorkflow};
use super::library::{LibraryAction, LibraryCtx, LibraryWorkflow, surface_operation_warnings};
use super::onboarding::{
    LibraryRootProbe, MintedPairQr, OnboardingKeyCtx, OnboardingMode, OnboardingOutcome,
    OnboardingWorkflow, SeedReconcileModalCtx, SeedReconcileModalOutcome,
    handle_cancel_sync_modal_key, handle_seed_reconcile_modal_key, is_reduced_motion_env,
    render_onboarding,
};
use super::ports::{
    ExternalLauncher, ImageFilePicker, RfdImageFilePicker, SystemExternalLauncher,
    collect_cover_art_dimensions,
};
use super::shell::{ShellRenderState, render_app_frame};
use super::state::{
    ActiveView, Breakpoint, HygieneTab, InputMode, LibraryData, LibraryPane, ModalKind, Notice,
};
use super::sync_coordinator::{SeedReconcileDispatch, SyncCompletion, SyncCoordinator, SyncOrigin};
use super::sync_view::{
    FleetSnapshot, LanServeMeta, LanServeStatus, SyncViewAction, SyncViewWorkflow,
};
use super::theme::Theme;
use crate::credentials::detect_credential_storage_label;
use crossterm::event::{Event, EventStream, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use futures::StreamExt;
use lomus_core::{
    CatalogRemote, ConflictResolution, ConsolidateDuplicatesResponse, CoreError, CredentialStore,
    DeviceDiscovery, DuplicateIgnoreResponse, FsOps, LocalStore, RealFsOps,
    ResolveConflictResponse, SeedReconcilePlan, SessionAdapters, SyncCancelToken, SyncMode,
    SyncObserver, SyncOutcome, SyncPhase, SyncProgressEvent, SyncRunOptions, SyncSession,
    SyncSummary,
};
use ratatui::Frame;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::process::Command as StdCommand;
use std::sync::Arc;
use std::time::{Duration, Instant};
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
    pub image_picker: Arc<dyn ImageFilePicker>,
    pub external_launcher: Arc<dyn ExternalLauncher>,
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
            image_picker: Arc::new(RfdImageFilePicker),
            external_launcher: Arc::new(SystemExternalLauncher),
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

    pub fn with_image_picker(mut self, picker: Arc<dyn ImageFilePicker>) -> Self {
        self.image_picker = picker;
        self
    }

    pub fn with_external_launcher(mut self, launcher: Arc<dyn ExternalLauncher>) -> Self {
        self.external_launcher = launcher;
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
        let pending_fs_ops = self.store.list_pending_fs_ops()?;
        let pending_fs_ops_count = pending_fs_ops.len();
        let local_trash_count = self.store.list_local_trash()?.len();
        let hygiene_summary = self.store.query_hygiene_summary().unwrap_or_default();
        let snapshot = self.store.effective_library_snapshot()?;
        let local_files = self.store.list_local_files()?;
        let cover_art_dimensions =
            collect_cover_art_dimensions(&self.store, library_root.as_deref(), &snapshot);

        Ok(LibraryData::from_parts(super::state::LibraryDataParts {
            initialized,
            device_id,
            server_url,
            library_root,
            sync_mode,
            last_pulled_seq,
            pending_outbox_count,
            pending_fs_ops_count,
            pending_fs_ops,
            local_trash_count,
            hygiene_summary,
            snapshot,
            local_files: &local_files,
            cover_art_dimensions,
        }))
    }

    pub(super) fn session_adapters(&self) -> SessionAdapters {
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

    pub async fn run_sync_interactive(
        &self,
        progress: Option<SyncObserver>,
        cancel: Option<SyncCancelToken>,
    ) -> Result<TuiSyncOutcome, CoreError> {
        let session = self.open_session()?;
        match session
            .sync_interactive(SyncRunOptions {
                progress,
                cancel,
                ..SyncRunOptions::default()
            })
            .await?
        {
            SyncOutcome::Completed(summary) => Ok(TuiSyncOutcome::Completed(
                format_sync_summary_message(&summary),
            )),
            SyncOutcome::NeedsSeedReconcileConfirm(plan) => {
                Ok(TuiSyncOutcome::NeedsSeedReconcileConfirm(Box::new(plan)))
            }
        }
    }

    pub async fn apply_seed_reconciliation_and_sync(
        &self,
        plan: SeedReconcilePlan,
        progress: Option<SyncObserver>,
        cancel: Option<SyncCancelToken>,
    ) -> Result<String, CoreError> {
        let session = self.open_session()?;
        let summary = session
            .apply_seed_reconciliation_and_sync(
                plan,
                SyncRunOptions {
                    progress,
                    cancel,
                    ..SyncRunOptions::default()
                },
            )
            .await?;
        Ok(format_sync_summary_message(&summary))
    }
}

/// Non-blocking outcome of [`TuiBackend::run_sync_interactive`].
#[derive(Debug)]
pub enum TuiSyncOutcome {
    Completed(String),
    NeedsSeedReconcileConfirm(Box<SeedReconcilePlan>),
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
    SyncNeedsSeedReconcile {
        request_id: u64,
        plan: Box<SeedReconcilePlan>,
    },
    SyncFinished {
        request_id: u64,
        result: Result<String, String>,
        refreshed: Result<LibraryData, String>,
        probe: Option<LibraryRootProbe>,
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
    CoverArtReplaced {
        request_id: u64,
        result: Result<Option<CoverArtUpdateOutcome>, String>,
        refreshed: Option<Result<LibraryData, String>>,
    },
    ExternalHandoffFinished {
        request_id: u64,
        result: Result<String, String>,
    },
    FleetRefreshed {
        request_id: u64,
        result: Result<FleetSnapshot, String>,
    },
    LanServeStarted {
        request_id: u64,
        result: Result<LanServeMeta, String>,
    },
    LanServeStopped {
        request_id: u64,
        result: Result<Option<std::net::SocketAddr>, String>,
    },
    DeviceRevoked {
        request_id: u64,
        device_name: String,
        result: Result<lomus_core::RevokeDeviceResponse, String>,
        fleet: Option<Result<FleetSnapshot, String>>,
    },
    SeedReconcilePlanned {
        request_id: u64,
        result: Result<Box<SeedReconcilePlan>, String>,
    },
    TrashTrackRestored {
        request_id: u64,
        label: String,
        result: Result<Vec<String>, String>,
        refreshed: Option<Result<LibraryData, String>>,
    },
    TrashEntryPurged {
        request_id: u64,
        label: String,
        result: Result<bool, String>,
        refreshed: Option<Result<LibraryData, String>>,
    },
    ConflictResolved {
        request_id: u64,
        label: String,
        action: ConflictResolution,
        result: Result<ResolveConflictResponse, String>,
        refreshed: Option<Result<LibraryData, String>>,
    },
    DuplicatesConsolidated {
        request_id: u64,
        label: String,
        result: Result<ConsolidateDuplicatesResponse, String>,
        refreshed: Option<Result<LibraryData, String>>,
    },
    DuplicatePairIgnored {
        request_id: u64,
        label: String,
        result: Result<DuplicateIgnoreResponse, String>,
        refreshed: Option<Result<LibraryData, String>>,
    },
}

/// Outcome returned after picking and applying a replacement Cover Art image.
#[derive(Debug, Clone)]
pub struct CoverArtUpdateOutcome {
    pub summary: String,
    pub warnings: Vec<String>,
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
    RunInteractiveSync {
        request_id: u64,
        cancel: SyncCancelToken,
    },
    ApplySeedReconcileAndSync {
        request_id: u64,
        plan: Box<SeedReconcilePlan>,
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
    PickAndReplaceCoverArt {
        request_id: u64,
        track_id: Uuid,
        initial_dir: Option<PathBuf>,
    },
    OpenInExternalPlayer {
        request_id: u64,
        local_paths: Vec<String>,
    },
    ShowInFolder {
        request_id: u64,
        local_paths: Vec<String>,
    },
    RefreshFleet {
        request_id: u64,
    },
    StartLanServe {
        request_id: u64,
    },
    StopLanServe {
        request_id: u64,
    },
    RevokeDevice {
        request_id: u64,
        device_id: Uuid,
        device_name: String,
    },
    PlanSeedReconcile {
        request_id: u64,
        cancel: SyncCancelToken,
    },
    RestoreTrashTrack {
        request_id: u64,
        track_id: Uuid,
        target_playlist_ids: Vec<Uuid>,
        label: String,
    },
    PurgeTrashEntry {
        request_id: u64,
        track_id: Uuid,
        label: String,
    },
    ResolveConflict {
        request_id: u64,
        conflict_id: Uuid,
        action: ConflictResolution,
        label: String,
    },
    ConsolidateDuplicates {
        request_id: u64,
        kept_track_id: Uuid,
        dropped_track_ids: Vec<Uuid>,
        label: String,
    },
    IgnoreDuplicatePair {
        request_id: u64,
        track_a_id: Uuid,
        track_b_id: Uuid,
        label: String,
    },
}

/// Pure Elm-Architecture model for the Desktop TUI.
pub struct TuiApp {
    pub(crate) backend: TuiBackend,
    pub(crate) theme: Theme,
    pub(crate) active_view: ActiveView,
    pub(crate) breakpoint: Breakpoint,
    pub(crate) mode: InputMode,
    pub(crate) data: LibraryData,
    library: LibraryWorkflow,
    sync_view: SyncViewWorkflow,
    devices_view: DevicesViewWorkflow,
    hygiene_view: HygieneViewWorkflow,
    pub(crate) latest_snapshot_req_id: u64,
    latest_cover_art_req_id: u64,
    latest_handoff_req_id: u64,
    latest_fleet_req_id: u64,
    latest_serve_req_id: u64,
    next_request_id: u64,
    pub(crate) sync: SyncCoordinator,
    pub(crate) notice: Option<Notice>,
    pub(crate) should_quit: bool,
    pub(crate) onboarding: Option<OnboardingWorkflow>,
    reduced_motion: bool,
    saved_mode_before_help: Option<Box<InputMode>>,
    saved_focus_before_help: Option<LibraryPane>,
}

pub(super) fn alloc_request_id(next_request_id: &mut u64) -> u64 {
    let id = *next_request_id;
    *next_request_id += 1;
    id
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
            OnboardingWorkflow::new(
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
            mode: InputMode::Browse,
            data,
            library: LibraryWorkflow::default(),
            sync_view: SyncViewWorkflow::new(),
            devices_view: DevicesViewWorkflow::new(),
            hygiene_view: HygieneViewWorkflow::default(),
            latest_snapshot_req_id: 0,
            latest_cover_art_req_id: 0,
            latest_handoff_req_id: 0,
            latest_fleet_req_id: 0,
            latest_serve_req_id: 0,
            next_request_id: 1,
            sync: SyncCoordinator::default(),
            notice: None,
            should_quit: false,
            onboarding,
            reduced_motion: reduced_motion || theme.no_color,
            saved_mode_before_help: None,
            saved_focus_before_help: None,
        };
        app.library.recompute_filtered_tracks(&app.data, None);
        Ok(app)
    }

    pub fn is_onboarding(&self) -> bool {
        self.onboarding.is_some()
    }

    pub fn onboarding_animation_settled(&self) -> bool {
        self.onboarding
            .as_ref()
            .is_none_or(OnboardingWorkflow::is_animation_settled)
    }

    pub fn tick(&mut self, now: Instant) {
        if let Some(onboarding) = &mut self.onboarding {
            onboarding.tick(now);
        }
        self.sync.tick(now);
    }

    pub fn tick_interval(&self) -> Option<Duration> {
        let sync_tick = self.sync.tick_interval();
        if let Some(onboarding) = &self.onboarding {
            if onboarding.needs_fast_tick() {
                return Some(Duration::from_millis(33));
            }
            if sync_tick.is_some() {
                return sync_tick;
            }
            if onboarding.needs_slow_tick(&self.sync) {
                return Some(Duration::from_millis(250));
            }
            return None;
        }
        if sync_tick.is_none()
            && self.devices_view.has_live_pair_qr()
            && matches!(self.mode, InputMode::ModalOverlay(ModalKind::PairDeviceQr))
        {
            return Some(Duration::from_millis(250));
        }
        sync_tick
    }

    pub fn advance_onboarding_animation_by(&mut self, delta: Duration) {
        if let Some(onboarding) = &mut self.onboarding {
            onboarding.advance_animation_by(delta);
        }
    }

    /// Updates layout breakpoint on terminal resize without discarding state.
    pub fn handle_resize(&mut self, width: u16, height: u16) {
        self.breakpoint = Breakpoint::from_size(width, height);
        self.library.handle_resize(self.breakpoint);
    }

    /// Renders a single complete frame onto any `ratatui` backend (`CrosstermBackend` or `TestBackend`).
    pub fn render(&self, frame: &mut Frame<'_>) {
        if let Some(onboarding) = &self.onboarding {
            render_onboarding(frame, onboarding, &self.sync, &self.mode, self.theme);
            if let InputMode::ModalOverlay(ModalKind::Help { scroll }) = self.mode {
                super::help::render_help_overlay(
                    frame,
                    frame.area(),
                    &super::help::HelpRenderCtx {
                        scroll,
                        view: self.active_view,
                        pane: self.library.focus(),
                        batch_active: false,
                        onboarding_stage: Some(onboarding.stage()),
                        mode: &self.mode,
                        theme: self.theme,
                    },
                );
            }
            return;
        }
        let shell_state = ShellRenderState {
            active_view: self.active_view,
            hygiene_tab: self.hygiene_view.active_tab,
            data: &self.data,
            mode: &self.mode,
            theme: self.theme,
            library: &self.library,
            sync_view: &self.sync_view,
            devices_view: &self.devices_view,
            hygiene_view: &self.hygiene_view,
            sync_in_flight: self.sync.is_in_flight(),
            sync_progress: self.sync.progress(),
            notice: self.notice.as_ref(),
        };
        render_app_frame(frame, &shell_state);
    }

    fn set_info_notice(&mut self, msg: impl Into<String>) {
        self.notice = Some(Notice::info(msg));
    }

    fn set_error_notice(&mut self, msg: impl Into<String>) {
        self.notice = Some(Notice::error(msg));
    }

    pub fn backend(&self) -> &TuiBackend {
        &self.backend
    }

    pub fn active_view(&self) -> ActiveView {
        self.active_view
    }

    pub fn mode(&self) -> &InputMode {
        &self.mode
    }

    pub fn data(&self) -> &LibraryData {
        &self.data
    }

    pub fn sync(&self) -> &SyncCoordinator {
        &self.sync
    }

    pub fn latest_snapshot_req_id(&self) -> u64 {
        self.latest_snapshot_req_id
    }

    pub fn should_quit(&self) -> bool {
        self.should_quit
    }

    pub fn notice(&self) -> Option<&Notice> {
        self.notice.as_ref()
    }

    pub fn set_notice(&mut self, notice: Option<Notice>) {
        self.notice = notice;
    }

    pub fn onboarding(&self) -> Option<&OnboardingWorkflow> {
        self.onboarding.as_ref()
    }

    pub fn onboarding_mut(&mut self) -> Option<&mut OnboardingWorkflow> {
        self.onboarding.as_mut()
    }

    pub fn library(&self) -> &LibraryWorkflow {
        &self.library
    }

    pub fn sync_view(&self) -> &SyncViewWorkflow {
        &self.sync_view
    }

    pub fn hygiene_tab(&self) -> HygieneTab {
        self.hygiene_view.active_tab
    }

    pub fn is_batch_mode(&self) -> bool {
        self.library.is_batch_mode()
    }

    /// Applies an asynchronous [`AppMessage`], discarding stale `request_id` responses.
    pub fn apply_message(&mut self, msg: AppMessage) -> Option<AppEffect> {
        match msg {
            AppMessage::SnapshotLoaded { request_id, result } => {
                if request_id >= self.latest_snapshot_req_id {
                    self.latest_snapshot_req_id = request_id;
                    match result {
                        Ok(new_data) => self.apply_library_data(new_data),
                        Err(err) => self.set_error_notice(err),
                    }
                }
                if self.sync.on_snapshot_loaded(Instant::now()) {
                    return self.dispatch_live_snapshot_refresh();
                }
                None
            }
            AppMessage::SyncProgress { request_id, event } => {
                if self.sync.handle_progress(
                    request_id,
                    &event,
                    self.reduced_motion,
                    Instant::now(),
                ) {
                    return self.dispatch_live_snapshot_refresh();
                }
                None
            }
            AppMessage::SyncNeedsSeedReconcile { request_id, plan } => {
                match self.sync.handle_needs_seed_reconcile(request_id, *plan) {
                    Some(SeedReconcileDispatch::PromptUser { origin: _, summary }) => {
                        if let Some(onboarding) = self.onboarding.as_mut() {
                            onboarding.handle_sync_needs_seed_reconcile_prompt();
                        }
                        self.mode = InputMode::ModalOverlay(ModalKind::ConfirmSeedReconcile {
                            summary,
                            confirm_focused: false,
                        });
                    }
                    Some(SeedReconcileDispatch::Cancelled {
                        origin: _,
                        should_quit,
                    }) => {
                        if should_quit {
                            self.should_quit = true;
                            return None;
                        }
                        if let Some(onboarding) = self.onboarding.as_mut() {
                            onboarding.handle_sync_needs_seed_reconcile_cancelled();
                        } else {
                            self.set_info_notice("Sync cancelled cleanly");
                        }
                    }
                    None => {}
                }
                None
            }
            AppMessage::SyncFinished {
                request_id,
                result,
                refreshed,
                probe,
            } => {
                self.apply_sync_outcome(request_id, result, refreshed, probe);
                if self.active_view == ActiveView::SyncAndServe && self.data.initialized {
                    return self.trigger_fleet_refresh();
                }
                None
            }
            AppMessage::LibraryRootProbed { request_id, probe } => {
                if let Some(onboarding) = self.onboarding.as_mut() {
                    onboarding.handle_library_root_probed(request_id, probe);
                }
                None
            }
            AppMessage::DirectoryPicked { request_id, result } => {
                let onboarding = self.onboarding.as_mut()?;
                onboarding.handle_directory_picked(
                    request_id,
                    result,
                    &mut self.mode,
                    &mut self.next_request_id,
                )
            }
            AppMessage::OnboardingAuthFinished {
                request_id,
                mode,
                result,
                refreshed,
                probe,
            } => {
                let matched = self.onboarding.as_mut().is_some_and(|onboarding| {
                    onboarding.handle_auth_finished(
                        request_id,
                        mode,
                        result,
                        probe,
                        &mut self.mode,
                        &mut self.sync,
                    )
                });
                if matched && let Ok(new_data) = refreshed {
                    self.apply_library_data(new_data);
                }
                None
            }
            AppMessage::PairingCodeMinted { request_id, result } => {
                if let Some(onboarding) = self.onboarding.as_mut() {
                    onboarding.handle_pairing_code_minted(request_id, result);
                } else {
                    self.devices_view.on_pair_code_minted(request_id, result);
                }
                None
            }
            AppMessage::CoverArtReplaced {
                request_id,
                result,
                refreshed,
            } => {
                if request_id < self.latest_cover_art_req_id {
                    return None;
                }
                self.library.set_cover_art_busy(false);
                if let Some(Ok(new_data)) = refreshed {
                    self.apply_library_data(new_data);
                }
                match result {
                    Ok(Some(outcome)) => {
                        surface_operation_warnings(
                            &mut self.notice,
                            &outcome.warnings,
                            outcome.summary,
                        );
                        self.library
                            .set_inspector_footer(if outcome.warnings.is_empty() {
                                None
                            } else {
                                Some(Notice::warning(outcome.warnings.join(" · ")))
                            });
                    }
                    Ok(None) => {
                        let msg = "Cover Art selection cancelled";
                        self.set_info_notice(msg);
                        self.library.set_inspector_footer(Some(Notice::info(msg)));
                    }
                    Err(err) => {
                        let msg = format!("Cover Art update failed: {err}");
                        self.set_error_notice(msg.clone());
                        self.library.set_inspector_footer(Some(Notice::error(msg)));
                    }
                }
                None
            }
            AppMessage::ExternalHandoffFinished { request_id, result } => {
                if request_id < self.latest_handoff_req_id {
                    return None;
                }
                match result {
                    Ok(msg) => {
                        self.set_info_notice(msg);
                        self.library.set_inspector_footer(None);
                    }
                    Err(err) => {
                        self.set_error_notice(err.clone());
                        self.library.set_inspector_footer(Some(Notice::error(err)));
                    }
                }
                None
            }
            AppMessage::FleetRefreshed { request_id, result } => {
                if request_id < self.latest_fleet_req_id {
                    return None;
                }
                self.sync_view.apply_refresh_result(result);
                None
            }
            AppMessage::LanServeStarted { request_id, result } => {
                if request_id < self.latest_serve_req_id {
                    return None;
                }
                match result {
                    Ok(meta) => {
                        let addr = meta.local_addr;
                        self.sync_view.serve_status = LanServeStatus::Active(meta);
                        self.set_info_notice(format!("LAN transfer serving on {addr}"));
                    }
                    Err(err) => {
                        self.sync_view.serve_status = LanServeStatus::Stopped;
                        self.set_error_notice(format!("LAN serve failed: {err}"));
                    }
                }
                None
            }
            AppMessage::LanServeStopped { request_id, result } => {
                if request_id < self.latest_serve_req_id {
                    return None;
                }
                self.sync_view.serve_status = LanServeStatus::Stopped;
                match result {
                    Ok(Some(addr)) => self.set_info_notice(format!("Stopped LAN serve on {addr}")),
                    Ok(None) => {}
                    Err(err) => self.set_error_notice(format!("LAN stop error: {err}")),
                }
                None
            }
            AppMessage::DeviceRevoked {
                device_name,
                result,
                fleet,
                ..
            } => {
                let ok = result.is_ok();
                let msg = self.devices_view.on_revoke_finished(&device_name, result);
                if ok {
                    self.set_info_notice(msg);
                    if let Some(fleet_res) = fleet {
                        self.sync_view.apply_refresh_result(fleet_res);
                    }
                } else {
                    self.set_error_notice(msg);
                }
                None
            }
            AppMessage::SeedReconcilePlanned { request_id, result } => {
                if !self.devices_view.take_seed_scan_if_current(request_id) {
                    return None;
                }
                match result {
                    Ok(plan) => {
                        let summary = self.sync.set_pending_reconcile_plan(*plan);
                        self.mode = InputMode::ModalOverlay(ModalKind::ConfirmSeedReconcile {
                            summary,
                            confirm_focused: false,
                        });
                    }
                    Err(err) => {
                        let msg = self.devices_view.on_seed_scan_failed(&err);
                        self.set_error_notice(msg);
                    }
                }
                None
            }
            AppMessage::TrashTrackRestored {
                label,
                result,
                refreshed,
                ..
            } => {
                let (ok, msg) = self.devices_view.on_restore_finished(&label, result);
                self.apply_refresh_and_notice(ok, msg, refreshed);
                None
            }
            AppMessage::TrashEntryPurged {
                label,
                result,
                refreshed,
                ..
            } => {
                let (ok, msg) = self.devices_view.on_purge_finished(&label, result);
                self.apply_refresh_and_notice(ok, msg, refreshed);
                None
            }
            AppMessage::ConflictResolved {
                label,
                action,
                result,
                refreshed,
                ..
            } => {
                let (ok, msg) = self
                    .hygiene_view
                    .on_conflict_resolved(&label, action, result);
                self.apply_refresh_and_notice(ok, msg, refreshed);
                None
            }
            AppMessage::DuplicatesConsolidated {
                label,
                result,
                refreshed,
                ..
            } => {
                let (ok, msg) = self.hygiene_view.on_duplicates_consolidated(&label, result);
                self.apply_refresh_and_notice(ok, msg, refreshed);
                None
            }
            AppMessage::DuplicatePairIgnored {
                label,
                result,
                refreshed,
                ..
            } => {
                let (ok, msg) = self.hygiene_view.on_duplicate_pair_ignored(&label, result);
                self.apply_refresh_and_notice(ok, msg, refreshed);
                None
            }
        }
    }

    fn dispatch_live_snapshot_refresh(&mut self) -> Option<AppEffect> {
        let req = self.alloc_request_id();
        Some(AppEffect::LoadSnapshot { request_id: req })
    }

    fn apply_sync_outcome(
        &mut self,
        request_id: u64,
        result: Result<String, String>,
        refreshed: Result<LibraryData, String>,
        probe: Option<LibraryRootProbe>,
    ) {
        let Some(completion) = self.sync.finish_sync(request_id, result) else {
            return;
        };
        self.latest_snapshot_req_id = self.alloc_request_id();

        let origin = completion.origin();
        match refreshed {
            Ok(new_data) => self.apply_library_data(new_data),
            Err(err) if origin == SyncOrigin::Background => self.set_error_notice(err),
            Err(_) => {}
        }

        if completion.should_quit() {
            self.should_quit = true;
            return;
        }

        if origin == SyncOrigin::Background {
            match completion {
                SyncCompletion::Succeeded { summary, .. } => self.set_info_notice(summary),
                SyncCompletion::Cancelled { .. } => self.set_info_notice("Sync cancelled cleanly"),
                SyncCompletion::Failed { error, .. } => {
                    self.set_error_notice(format!("Sync error: {error}"));
                }
            }
            return;
        }

        let pulled_seq = self.data.last_pulled_seq;
        if let Some(onboarding) = self.onboarding.as_mut() {
            onboarding.handle_sync_completion(&completion, probe, pulled_seq);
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
        alloc_request_id(&mut self.next_request_id)
    }

    pub fn apply_library_data(&mut self, new_data: LibraryData) {
        let prev_track_id = self
            .library
            .focused_track(&self.data)
            .map(|tr| tr.track.track_id);
        self.data = new_data;
        self.library.apply_library_data(&self.data, prev_track_id);
        self.hygiene_view.clamp_cursors(&self.data);
    }

    fn apply_library_action(&mut self, action: LibraryAction) -> Option<AppEffect> {
        match action {
            LibraryAction::None => None,
            LibraryAction::ReloadLibrary => {
                self.reload_now();
                None
            }
            LibraryAction::OpenHelp => {
                self.open_help_overlay();
                None
            }
            LibraryAction::PickCoverArt { track_id } => {
                self.library.set_cover_art_busy(true);
                self.library.set_inspector_footer(None);
                let request_id = self.alloc_request_id();
                self.latest_cover_art_req_id = request_id;
                Some(AppEffect::PickAndReplaceCoverArt {
                    request_id,
                    track_id,
                    initial_dir: self.data.library_root.clone(),
                })
            }
            LibraryAction::OpenInPlayer { local_paths } => {
                self.library.set_inspector_footer(None);
                let request_id = self.alloc_request_id();
                self.latest_handoff_req_id = request_id;
                Some(AppEffect::OpenInExternalPlayer {
                    request_id,
                    local_paths,
                })
            }
            LibraryAction::ShowInFolder { local_paths } => {
                self.library.set_inspector_footer(None);
                let request_id = self.alloc_request_id();
                self.latest_handoff_req_id = request_id;
                Some(AppEffect::ShowInFolder {
                    request_id,
                    local_paths,
                })
            }
        }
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
        if !matches!(
            current_mode,
            InputMode::ModalOverlay(ModalKind::Help { .. })
        ) && let Some(onboarding) = self.onboarding.as_mut()
        {
            let outcome = onboarding.handle_key(
                key,
                OnboardingKeyCtx {
                    mode: &mut self.mode,
                    sync: &mut self.sync,
                    clipboard: &*self.backend.clipboard,
                    last_pulled_seq: self.data.last_pulled_seq,
                    reduced_motion: self.reduced_motion,
                    next_request_id: &mut self.next_request_id,
                },
            );
            return self.apply_onboarding_outcome(outcome);
        }

        match current_mode {
            InputMode::ModalOverlay(modal) => self.handle_modal_key(key, modal),
            InputMode::EditField(edit) => {
                self.library
                    .handle_edit_field_key(key, edit, &self.data, &mut self.mode);
                None
            }
            InputMode::EditTrackField(edit) => {
                let action = self.library.handle_track_edit_field_key(
                    key,
                    edit,
                    LibraryCtx {
                        data: &self.data,
                        mode: &mut self.mode,
                        backend: &self.backend,
                        notice: &mut self.notice,
                    },
                );
                self.apply_library_action(action)
            }
            InputMode::OnboardingEdit(_) => None,
            InputMode::Filter => {
                self.library
                    .handle_filter_key(key, &self.data, &mut self.mode);
                None
            }
            InputMode::Browse => self.handle_browse_key(key),
        }
    }

    fn apply_onboarding_outcome(&mut self, outcome: OnboardingOutcome) -> Option<AppEffect> {
        match outcome {
            OnboardingOutcome::None => None,
            OnboardingOutcome::Effect(eff) => Some(eff),
            OnboardingOutcome::Quit => {
                self.should_quit = true;
                None
            }
            OnboardingOutcome::OpenHelp => {
                self.open_help_overlay();
                None
            }
            OnboardingOutcome::ExitToLibrary {
                background_sync,
                done_notice,
            } => {
                self.onboarding = None;
                self.mode = InputMode::Browse;
                self.active_view = ActiveView::Library;
                self.library.set_focus(LibraryPane::Tracks);
                self.reload_now();
                if background_sync {
                    self.set_info_notice(
                        "Sync running in background — Library refreshes automatically",
                    );
                } else if let Some(msg) = done_notice {
                    self.set_info_notice(msg);
                }
                None
            }
        }
    }

    fn request_quit_or_confirm_cancel(&mut self) {
        if self.sync.is_in_flight() {
            if self.sync.is_cancelling() {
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
                        || !self.library.has_active_filter())
                    && self.sync.is_in_flight() =>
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
                    let entering_fleet_view =
                        matches!(view, ActiveView::SyncAndServe | ActiveView::DevicesAndTrash)
                            && self.active_view != view;
                    self.active_view = view;
                    if entering_fleet_view && self.data.initialized {
                        return self.trigger_fleet_refresh();
                    }
                }
                return None;
            }
            KeyCode::Char('s') if !is_repeat => {
                if self.devices_view.seed_scanning {
                    self.set_info_notice(
                        "Seed Reconciliation scan in progress — wait or press Esc to cancel",
                    );
                    return None;
                }
                return self.trigger_sync();
            }
            _ => {}
        }

        if self.active_view == ActiveView::SyncAndServe {
            let action = self.sync_view.handle_browse_key(
                key,
                self.data.sync_mode,
                self.data.pending_fs_ops.len(),
            );
            return self.apply_sync_view_action(action);
        }

        if self.active_view == ActiveView::Hygiene {
            let action = self.hygiene_view.handle_key(key, &self.data);
            return self.apply_hygiene_view_action(key, action);
        }

        if self.active_view == ActiveView::DevicesAndTrash {
            let action = self.devices_view.handle_key(
                key,
                self.sync_view.fleet.as_ref(),
                &self.data,
                chrono::Utc::now(),
            );
            return self.apply_devices_view_action(action);
        }

        if self.active_view != ActiveView::Library {
            return None;
        }

        let action = self.library.handle_browse_key(
            key,
            self.breakpoint,
            LibraryCtx {
                data: &self.data,
                mode: &mut self.mode,
                backend: &self.backend,
                notice: &mut self.notice,
            },
        );
        self.apply_library_action(action)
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
            ModalKind::ConfirmSeedReconcile {
                summary,
                confirm_focused,
            } => {
                match handle_seed_reconcile_modal_key(
                    key,
                    summary,
                    confirm_focused,
                    SeedReconcileModalCtx {
                        mode: &mut self.mode,
                        sync: &mut self.sync,
                        onboarding: self.onboarding.as_mut(),
                        next_request_id: &mut self.next_request_id,
                        reduced_motion: self.reduced_motion,
                    },
                ) {
                    SeedReconcileModalOutcome::None => return None,
                    SeedReconcileModalOutcome::Effect(eff) => return Some(eff),
                    SeedReconcileModalOutcome::CancelledInBackground => {
                        self.set_info_notice("Seed Reconciliation cancelled");
                        return None;
                    }
                }
            }
            ModalKind::ConfirmCancelSync { confirm_focused } => {
                if handle_cancel_sync_modal_key(
                    key,
                    confirm_focused,
                    &mut self.mode,
                    &mut self.sync,
                ) {
                    self.should_quit = true;
                }
                return None;
            }
            mut hygiene_modal @ ModalKind::ConfirmConsolidateDuplicates { .. } => {
                let action = self.hygiene_view.handle_modal_key(&mut hygiene_modal, key);
                if matches!(action, HygieneViewAction::None) {
                    self.mode = InputMode::ModalOverlay(hygiene_modal);
                    return None;
                }
                self.mode = InputMode::Browse;
                return self.apply_hygiene_view_action(key, action);
            }
            mut devices_modal @ (ModalKind::PairDeviceQr
            | ModalKind::ConfirmRevokeDevice { .. }
            | ModalKind::ConfirmPurgeTrash { .. }
            | ModalKind::RestoreTrashPlaylistPicker { .. }) => {
                let action =
                    self.devices_view
                        .handle_modal_key(&mut devices_modal, key, &self.data);
                if matches!(action, DevicesViewAction::None) {
                    self.mode = InputMode::ModalOverlay(devices_modal);
                    return None;
                }
                return self.apply_devices_view_action(action);
            }
            library_modal => {
                let action = self.library.handle_modal_key(
                    key,
                    library_modal,
                    LibraryCtx {
                        data: &self.data,
                        mode: &mut self.mode,
                        backend: &self.backend,
                        notice: &mut self.notice,
                    },
                );
                return self.apply_library_action(action);
            }
        }
        None
    }

    fn open_help_overlay(&mut self) {
        self.saved_mode_before_help = Some(Box::new(self.mode.clone()));
        self.saved_focus_before_help = Some(self.library.focus());
        self.mode = InputMode::ModalOverlay(ModalKind::Help { scroll: 0 });
    }

    fn close_help_overlay(&mut self) {
        if let Some(prev_mode) = self.saved_mode_before_help.take() {
            self.mode = *prev_mode;
        } else {
            self.mode = InputMode::Browse;
        }
        if let Some(prev_focus) = self.saved_focus_before_help.take() {
            self.library.set_focus(prev_focus);
        }
    }

    fn trigger_sync(&mut self) -> Option<AppEffect> {
        if !self.data.initialized {
            self.set_error_notice("Device not initialized — run lomus init or lomus pair");
            return None;
        }
        if self.sync.is_in_flight() {
            self.set_info_notice("Sync already running…");
            return None;
        }
        let req = self.alloc_request_id();
        let initial_phase = if self.data.last_pulled_seq == 0 {
            SyncPhase::PlanningSeed
        } else {
            SyncPhase::PullingCatalog
        };
        let cancel = self.sync.start_interactive(
            req,
            SyncOrigin::Background,
            initial_phase,
            self.reduced_motion,
        );
        self.notice = None;
        Some(AppEffect::RunInteractiveSync {
            request_id: req,
            cancel,
        })
    }

    fn trigger_fleet_refresh(&mut self) -> Option<AppEffect> {
        if !self.data.initialized {
            self.set_error_notice("Device not initialized — run lomus init or lomus pair");
            return None;
        }
        let req = self.alloc_request_id();
        self.latest_fleet_req_id = req;
        self.sync_view.begin_refresh();
        Some(AppEffect::RefreshFleet { request_id: req })
    }

    fn toggle_lan_serve(&mut self) -> Option<AppEffect> {
        if !self.data.initialized {
            self.set_error_notice("Device not initialized — run lomus init or lomus pair");
            return None;
        }
        if self.sync_view.serve_status.is_transitioning() {
            return None;
        }
        let req = self.alloc_request_id();
        self.latest_serve_req_id = req;
        if self.sync_view.serve_status.is_active() {
            self.sync_view.serve_status = LanServeStatus::Stopping;
            Some(AppEffect::StopLanServe { request_id: req })
        } else {
            self.sync_view.serve_status = LanServeStatus::Starting;
            Some(AppEffect::StartLanServe { request_id: req })
        }
    }

    fn apply_sync_view_action(&mut self, action: SyncViewAction) -> Option<AppEffect> {
        match action {
            SyncViewAction::None => None,
            SyncViewAction::PersistSyncMode(new_mode) => {
                match self.backend.store.set_sync_mode(new_mode) {
                    Ok(()) => {
                        self.data.sync_mode = new_mode;
                        self.set_info_notice(format!(
                            "Sync Mode set to {}",
                            super::sync_view::sync_mode_label(new_mode)
                        ));
                    }
                    Err(err) => {
                        self.set_error_notice(format!("Failed saving Sync Mode: {err}"));
                    }
                }
                None
            }
            SyncViewAction::RefreshFleet => self.trigger_fleet_refresh(),
            SyncViewAction::ToggleLanServe => self.toggle_lan_serve(),
            SyncViewAction::JumpToHygiene(tab) => {
                self.hygiene_view.set_tab(tab);
                self.active_view = ActiveView::Hygiene;
                None
            }
        }
    }

    fn apply_hygiene_view_action(
        &mut self,
        key: KeyEvent,
        action: HygieneViewAction,
    ) -> Option<AppEffect> {
        match action {
            HygieneViewAction::None => None,
            HygieneViewAction::Status(msg) => {
                self.set_info_notice(msg);
                None
            }
            HygieneViewAction::Error(msg) => {
                self.set_error_notice(msg);
                None
            }
            HygieneViewAction::OpenModal(modal) => {
                self.mode = InputMode::ModalOverlay(modal);
                None
            }
            HygieneViewAction::ResolveConflict {
                conflict_id,
                action,
                label,
            } => {
                let req = self.alloc_request_id();
                self.hygiene_view.start_busy(req, "Resolving…");
                Some(AppEffect::ResolveConflict {
                    request_id: req,
                    conflict_id,
                    action,
                    label,
                })
            }
            HygieneViewAction::ConsolidateDuplicates {
                kept_track_id,
                dropped_track_ids,
                label,
            } => {
                let req = self.alloc_request_id();
                self.hygiene_view.start_busy(req, "Consolidating…");
                Some(AppEffect::ConsolidateDuplicates {
                    request_id: req,
                    kept_track_id,
                    dropped_track_ids,
                    label,
                })
            }
            HygieneViewAction::IgnoreDuplicatePair {
                track_a_id,
                track_b_id,
                label,
            } => {
                let req = self.alloc_request_id();
                self.hygiene_view.start_busy(req, "Saving ignore…");
                Some(AppEffect::IgnoreDuplicatePair {
                    request_id: req,
                    track_a_id,
                    track_b_id,
                    label,
                })
            }
            HygieneViewAction::JumpToTrackEditor {
                track_id,
                field,
                focus_cover_art,
            } => {
                self.active_view = ActiveView::Library;
                let jumped = self.library.jump_to_track_editor(
                    &self.data,
                    track_id,
                    field,
                    focus_cover_art,
                    self.breakpoint,
                    &mut self.mode,
                );
                if !jumped {
                    self.set_error_notice("Track is no longer in the local Catalog.");
                }
                None
            }
            HygieneViewAction::ForwardToTrash => {
                let action =
                    self.devices_view
                        .handle_trash_key(key, &self.data, chrono::Utc::now());
                self.apply_devices_view_action(action)
            }
        }
    }

    fn apply_refresh_and_notice(
        &mut self,
        ok: bool,
        msg: String,
        refreshed: Option<Result<LibraryData, String>>,
    ) {
        if let Some(Ok(new_data)) = refreshed {
            self.apply_library_data(new_data);
        }
        if ok {
            self.set_info_notice(msg);
        } else {
            self.set_error_notice(msg);
        }
    }

    fn apply_devices_view_action(&mut self, action: DevicesViewAction) -> Option<AppEffect> {
        match action {
            DevicesViewAction::None => None,
            DevicesViewAction::MintPairingCode => {
                if !self.data.initialized {
                    self.set_error_notice("Device not initialized — run lomus init or lomus pair");
                    return None;
                }
                let Some(server_url) = self.data.server_url.clone() else {
                    self.set_error_notice("Server URL not configured for pairing");
                    return None;
                };
                let req = self.alloc_request_id();
                self.devices_view.start_pair_mint_with_id(req);
                self.mode = InputMode::ModalOverlay(ModalKind::PairDeviceQr);
                Some(AppEffect::MintPairingCode {
                    request_id: req,
                    server_url,
                })
            }
            DevicesViewAction::CopyPairingUri(uri) => {
                match self.backend.clipboard.write_text(&uri) {
                    Ok(()) => {
                        self.devices_view.mark_pair_uri_copied();
                        self.set_info_notice("Copied pairing URI to clipboard");
                    }
                    Err(err) => {
                        self.set_error_notice(format!("Clipboard copy failed: {err}"));
                    }
                }
                None
            }
            DevicesViewAction::RevokeDevice {
                device_id,
                device_name,
            } => {
                self.mode = InputMode::Browse;
                self.devices_view.on_revoke_started(device_id);
                let req = self.alloc_request_id();
                Some(AppEffect::RevokeDevice {
                    request_id: req,
                    device_id,
                    device_name,
                })
            }
            DevicesViewAction::StartSeedReconcile => {
                if !self.data.initialized {
                    self.set_error_notice("Device not initialized — run lomus init or lomus pair");
                    return None;
                }
                if self.sync.is_in_flight() {
                    self.set_info_notice(
                        "Sync already in progress — wait before starting Seed Reconciliation",
                    );
                    return None;
                }
                let req = self.alloc_request_id();
                let cancel = SyncCancelToken::new();
                self.devices_view.begin_seed_scan(req, cancel.clone());
                Some(AppEffect::PlanSeedReconcile {
                    request_id: req,
                    cancel,
                })
            }
            DevicesViewAction::CancelSeedReconcile => {
                if let Some(msg) = self.devices_view.cancel_seed_scan() {
                    self.set_info_notice(msg);
                }
                None
            }
            DevicesViewAction::RefreshFleet => self.trigger_fleet_refresh(),
            DevicesViewAction::RestoreTrash {
                track_id,
                target_playlist_ids,
                label,
            } => {
                self.mode = InputMode::Browse;
                self.devices_view.on_restore_started(track_id);
                let req = self.alloc_request_id();
                Some(AppEffect::RestoreTrashTrack {
                    request_id: req,
                    track_id,
                    target_playlist_ids,
                    label,
                })
            }
            DevicesViewAction::PurgeTrash { track_id, label } => {
                self.mode = InputMode::Browse;
                self.devices_view.on_purge_started(track_id);
                let req = self.alloc_request_id();
                Some(AppEffect::PurgeTrashEntry {
                    request_id: req,
                    track_id,
                    label,
                })
            }
            DevicesViewAction::OpenModal(modal) => {
                self.mode = InputMode::ModalOverlay(modal);
                None
            }
            DevicesViewAction::CloseModal => {
                self.mode = InputMode::Browse;
                None
            }
            DevicesViewAction::Status(msg) => {
                self.set_info_notice(msg);
                None
            }
        }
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
    let mut runner = TuiEffectRunner::new(app.backend.clone());
    let mut events = EventStream::new();

    loop {
        app.tick(Instant::now());
        terminal.draw(|frame| app.render(frame))?;
        if app.should_quit {
            break;
        }

        let tick_duration = app.tick_interval();

        tokio::select! {
            maybe_msg = runner.recv() => {
                if let Some(msg) = maybe_msg {
                    runner.apply_and_coalesce(app, msg);
                }
            }
            maybe_event = events.next() => {
                match maybe_event {
                    Some(Ok(Event::Key(key))) => {
                        runner.spawn_opt(app.handle_key_event(key));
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

    runner.shutdown_active_serve().await;
    Ok(())
}

async fn sleep_if_tick(duration: Option<Duration>) {
    match duration {
        Some(d) => tokio::time::sleep(d).await,
        None => std::future::pending().await,
    }
}

fn pluralize<'a>(count: usize, singular: &'a str, plural: &'a str) -> String {
    if count == 1 {
        format!("{count} {singular}")
    } else {
        format!("{count} {plural}")
    }
}

pub(crate) fn format_sync_summary_message(summary: &SyncSummary) -> String {
    let files = summary.transferred_blobs();
    let mut msg = if let Some(reconcile) = &summary.seed_reconcile {
        let mut s = format!(
            "Matched {} · {} moved to Trash",
            pluralize(reconcile.summary.matched_tracks, "track", "tracks"),
            reconcile.trashed_files,
        );
        if files > 0 {
            s.push_str(&format!(
                " · transferred {}",
                pluralize(files, "file", "files")
            ));
        }
        s
    } else {
        let mut parts: Vec<String> = Vec::new();
        if summary.tracks_synced > 0 {
            parts.push(pluralize(summary.tracks_synced, "track", "tracks"));
        }
        if summary.playlists_synced > 0 {
            if summary.tracks_synced > 0 {
                parts.push(pluralize(summary.playlists_synced, "playlist", "playlists"));
            } else {
                parts.push(format!(
                    "{} updated",
                    pluralize(summary.playlists_synced, "playlist", "playlists")
                ));
            }
        }
        if summary.tag_edits_synced > 0 {
            parts.push(pluralize(summary.tag_edits_synced, "tag edit", "tag edits"));
        }
        if summary.memberships_synced > 0
            && summary.tracks_synced == 0
            && summary.playlists_synced == 0
        {
            parts.push(pluralize(
                summary.memberships_synced,
                "playlist change",
                "playlist changes",
            ));
        }
        if files > 0 {
            parts.push(format!("transferred {}", pluralize(files, "file", "files")));
        }
        if parts.is_empty() {
            if summary.pushed_mutations > 0 || summary.pulled_deltas > 0 {
                "Synced · library updated".to_string()
            } else {
                "Synced · up to date".to_string()
            }
        } else {
            format!("Synced · {}", parts.join(", "))
        }
    };
    append_sync_warnings(&mut msg, summary.deferred_fs_ops, &summary.warnings);
    msg
}

fn append_sync_warnings(out: &mut String, deferred_fs_ops: usize, warnings: &[String]) {
    if deferred_fs_ops > 0 {
        out.push_str(&format!(
            " · {} deferred",
            pluralize(deferred_fs_ops, "file move", "file moves")
        ));
    }
    for w in warnings {
        out.push_str(&format!(" · Warning: {w}"));
    }
}

#[cfg(test)]
mod sync_summary_tests {
    use super::*;
    use lomus_core::{SeedReconcileOutcome, SeedReconcileSummary};

    #[test]
    fn formats_track_and_playlist_sync_without_raw_mutation_counts() {
        let summary = SyncSummary {
            pushed_mutations: 240,
            pulled_deltas: 240,
            tracks_synced: 21,
            playlists_synced: 3,
            memberships_synced: 21,
            last_pulled_seq: 240,
            ..Default::default()
        };
        assert_eq!(
            format_sync_summary_message(&summary),
            "Synced · 21 tracks, 3 playlists"
        );
    }

    #[test]
    fn formats_metadata_only_sync_with_tags_and_playlist_update() {
        let summary = SyncSummary {
            pushed_mutations: 4,
            playlists_synced: 1,
            tag_edits_synced: 3,
            ..Default::default()
        };
        assert_eq!(
            format_sync_summary_message(&summary),
            "Synced · 1 playlist updated, 3 tag edits"
        );
    }

    #[test]
    fn formats_membership_only_sync() {
        let summary = SyncSummary {
            pushed_mutations: 1,
            memberships_synced: 1,
            ..Default::default()
        };
        assert_eq!(
            format_sync_summary_message(&summary),
            "Synced · 1 playlist change"
        );
    }

    #[test]
    fn formats_up_to_date_and_blob_transfers() {
        assert_eq!(
            format_sync_summary_message(&SyncSummary::default()),
            "Synced · up to date"
        );
        let with_files = SyncSummary {
            tracks_synced: 2,
            staged_blobs: 1,
            downloaded_tracks: 1,
            downloaded_cover_arts: 1,
            deferred_fs_ops: 2,
            ..Default::default()
        };
        assert_eq!(
            format_sync_summary_message(&with_files),
            "Synced · 2 tracks, transferred 3 files · 2 file moves deferred"
        );
    }

    #[test]
    fn formats_seed_reconcile_plain_language() {
        let summary = SyncSummary {
            seed_reconcile: Some(SeedReconcileOutcome {
                summary: SeedReconcileSummary {
                    matched_tracks: 5,
                    ..Default::default()
                },
                pulled_entries: 12,
                acked_blobs: 0,
                placed_memberships: 0,
                removed_memberships: 0,
                renamed_files: 0,
                retagged_files: 0,
                trashed_files: 1,
                deferred_fs_ops: 0,
                warnings: Vec::new(),
            }),
            downloaded_cover_arts: 1,
            ..Default::default()
        };
        assert_eq!(
            format_sync_summary_message(&summary),
            "Matched 5 tracks · 1 moved to Trash · transferred 1 file"
        );
    }
}
