mod render;
mod render_stages;
mod state;

use super::app::{
    AppEffect, ClipboardPort, OnboardingInitParams, OnboardingPairParams, alloc_request_id,
};
use super::state::{
    InputMode, ModalKind, OnboardingFieldEditState, OnboardingFormField, TextInput,
    TextInputKeyOutcome,
};
use super::sync_coordinator::{SyncCompletion, SyncCoordinator, SyncOrigin};
use chrono::Utc;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use lomus_core::{SeedReconcileSummary, SyncPhase};
use std::ops::{Deref, DerefMut};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub use render::render_onboarding;
pub(super) use render_stages::{render_cancel_sync_modal, render_seed_reconcile_modal};
pub use state::{
    LibraryRootProbe, MintedPairQr, OnboardingMode, OnboardingPlatform, OnboardingStage,
    OnboardingState, ReadySyncStatus, build_qr_lines, default_device_name, default_library_root,
    default_platform, is_reduced_motion_env, parse_dotenv_onboarding_values, parse_pairing_uri,
    probe_library_root,
};

/// Shared host context passed to [`OnboardingWorkflow::handle_key`].
pub struct OnboardingKeyCtx<'a> {
    pub mode: &'a mut InputMode,
    pub sync: &'a mut SyncCoordinator,
    pub clipboard: &'a dyn ClipboardPort,
    pub last_pulled_seq: i64,
    pub reduced_motion: bool,
    pub next_request_id: &'a mut u64,
}

/// Outcome returned by [`OnboardingWorkflow::handle_key`] to [`super::app::TuiApp`].
#[derive(Debug)]
pub enum OnboardingOutcome {
    None,
    Effect(AppEffect),
    Quit,
    OpenHelp,
    ExitToLibrary {
        background_sync: bool,
        done_notice: Option<String>,
    },
}

/// Shared host context passed to [`handle_seed_reconcile_modal_key`].
pub(super) struct SeedReconcileModalCtx<'a> {
    pub mode: &'a mut InputMode,
    pub sync: &'a mut SyncCoordinator,
    pub onboarding: Option<&'a mut OnboardingWorkflow>,
    pub next_request_id: &'a mut u64,
    pub reduced_motion: bool,
}

/// Outcome returned by [`handle_seed_reconcile_modal_key`] to its caller.
#[derive(Debug)]
pub(super) enum SeedReconcileModalOutcome {
    None,
    Effect(AppEffect),
    CancelledInBackground,
}

/// Cohesive workflow owner for First-Run Welcome & Device Onboarding (Stages 1–4).
#[derive(Debug)]
pub struct OnboardingWorkflow {
    pub state: OnboardingState,
    latest_probe_req_id: u64,
    browse_in_flight_req_id: Option<u64>,
    onboarding_req_id: Option<u64>,
}

impl Deref for OnboardingWorkflow {
    type Target = OnboardingState;

    fn deref(&self) -> &Self::Target {
        &self.state
    }
}

impl DerefMut for OnboardingWorkflow {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.state
    }
}

impl OnboardingWorkflow {
    pub fn new(
        no_color: bool,
        reduced_motion: bool,
        credential_storage_label: String,
        replayed_from_initialized: bool,
        existing_server_url: Option<String>,
        existing_library_root: Option<PathBuf>,
    ) -> Self {
        Self {
            state: OnboardingState::new(
                no_color,
                reduced_motion,
                credential_storage_label,
                replayed_from_initialized,
                existing_server_url,
                existing_library_root,
            ),
            latest_probe_req_id: 0,
            browse_in_flight_req_id: None,
            onboarding_req_id: None,
        }
    }

    pub fn has_auth_request_in_flight(&self) -> bool {
        self.onboarding_req_id.is_some()
    }

    pub fn tick(&mut self, now: Instant) {
        self.state.tick(now);
    }

    pub fn advance_animation_by(&mut self, delta: Duration) {
        self.state.advance_animation_by(delta);
    }

    pub fn needs_fast_tick(&self) -> bool {
        self.state.needs_fast_tick()
    }

    pub fn needs_slow_tick(&self, sync: &SyncCoordinator) -> bool {
        self.state.needs_slow_tick()
            || (sync.is_in_flight() && sync.active_origin() == Some(SyncOrigin::Onboarding))
    }

    /// Projects Stage 4 sync status from [`SyncCoordinator`] so in-flight sync state is never duplicated.
    pub fn effective_sync_status(&self, sync: &SyncCoordinator) -> ReadySyncStatus {
        if sync.is_in_flight() && sync.active_origin() == Some(SyncOrigin::Onboarding) {
            ReadySyncStatus::Syncing
        } else {
            self.state.sync_status.clone()
        }
    }

    pub fn handle_library_root_probed(&mut self, request_id: u64, probe: LibraryRootProbe) {
        if request_id < self.latest_probe_req_id {
            return;
        }
        self.latest_probe_req_id = request_id;
        self.state.library_probe = Some(probe);
    }

    pub fn handle_directory_picked(
        &mut self,
        request_id: u64,
        result: Result<Option<PathBuf>, String>,
        mode: &mut InputMode,
        next_request_id: &mut u64,
    ) -> Option<AppEffect> {
        if self.browse_in_flight_req_id != Some(request_id) {
            return None;
        }
        self.browse_in_flight_req_id = None;
        self.state.browse_in_flight = false;
        match result {
            Ok(Some(path)) => {
                let path_str = path.to_string_lossy().into_owned();
                self.state
                    .set_form_field_value(OnboardingFormField::LibraryRoot, path_str.clone());
                self.state.inline_error = None;
                if let InputMode::OnboardingEdit(ref mut edit) = *mode
                    && edit.field == OnboardingFormField::LibraryRoot
                {
                    edit.input = TextInput::new(path_str);
                }
                Some(self.request_library_root_probe(path, next_request_id))
            }
            Ok(None) => None,
            Err(err) => {
                self.state.inline_error = Some(err);
                None
            }
        }
    }

    /// Applies an [`AppMessage::OnboardingAuthFinished`] response if its `request_id` is current.
    ///
    /// Returns `true` when the response matched the active auth request.
    pub fn handle_auth_finished(
        &mut self,
        request_id: u64,
        auth_mode: OnboardingMode,
        result: Result<i64, String>,
        probe: LibraryRootProbe,
        mode: &mut InputMode,
        sync: &mut SyncCoordinator,
    ) -> bool {
        if self.onboarding_req_id != Some(request_id) {
            return false;
        }
        self.onboarding_req_id = None;
        self.state.connect_in_flight = false;
        self.state.library_probe = Some(probe);
        match result {
            Ok(catalog_seq) => {
                self.state.catalog_seq = catalog_seq;
                self.state.inline_error = None;
                self.state.qr = None;
                self.state.sync_status = ReadySyncStatus::Idle;
                sync.clear_pending_reconcile_plan();
                *mode = InputMode::Browse;
                match auth_mode {
                    OnboardingMode::Init => {
                        self.state.stage = OnboardingStage::PostInitGate;
                        self.state.gate_choice = 0;
                    }
                    OnboardingMode::Pair => {
                        self.state.stage = OnboardingStage::DeviceReady;
                        self.state.ready_choice = 0;
                    }
                }
            }
            Err(err) => {
                self.state.inline_error = Some(err);
            }
        }
        true
    }

    pub fn handle_pairing_code_minted(
        &mut self,
        request_id: u64,
        result: Result<MintedPairQr, String>,
    ) {
        if self.onboarding_req_id != Some(request_id) {
            return;
        }
        self.onboarding_req_id = None;
        self.state.mint_in_flight = false;
        match result {
            Ok(qr) => {
                self.state.qr_now = Utc::now();
                self.state.qr = Some(qr);
                self.state.inline_error = None;
            }
            Err(err) => {
                self.state.inline_error = Some(err);
            }
        }
    }

    pub fn handle_sync_needs_seed_reconcile_prompt(&mut self) {
        self.state.sync_status = ReadySyncStatus::Idle;
        self.state.inline_error = None;
    }

    pub fn handle_sync_needs_seed_reconcile_cancelled(&mut self) {
        self.state.sync_status = ReadySyncStatus::Idle;
        self.state.inline_error = Some("Sync cancelled cleanly".to_string());
    }

    pub fn handle_sync_completion(
        &mut self,
        completion: &SyncCompletion,
        probe: Option<LibraryRootProbe>,
        pulled_seq: i64,
    ) {
        if let Some(p) = probe {
            self.state.library_probe = Some(p);
        }
        self.state.catalog_seq = pulled_seq;
        match completion {
            SyncCompletion::Succeeded { summary, .. } => {
                self.state.sync_status = ReadySyncStatus::Done(summary.clone());
            }
            SyncCompletion::Cancelled { .. } => {
                self.state.sync_status = ReadySyncStatus::Idle;
                self.state.inline_error = Some("Sync cancelled cleanly".to_string());
            }
            SyncCompletion::Failed { error, .. } => {
                self.state.sync_status = ReadySyncStatus::Error(error.clone());
            }
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent, ctx: OnboardingKeyCtx<'_>) -> OnboardingOutcome {
        let OnboardingKeyCtx {
            mode,
            sync,
            clipboard,
            last_pulled_seq,
            reduced_motion,
            next_request_id,
        } = ctx;
        match mode.clone() {
            InputMode::ModalOverlay(ModalKind::ConfirmSeedReconcile {
                summary,
                confirm_focused,
            }) => {
                return match handle_seed_reconcile_modal_key(
                    key,
                    summary,
                    confirm_focused,
                    SeedReconcileModalCtx {
                        mode,
                        sync,
                        onboarding: Some(self),
                        next_request_id,
                        reduced_motion,
                    },
                ) {
                    SeedReconcileModalOutcome::None
                    | SeedReconcileModalOutcome::CancelledInBackground => OnboardingOutcome::None,
                    SeedReconcileModalOutcome::Effect(eff) => OnboardingOutcome::Effect(eff),
                };
            }
            InputMode::ModalOverlay(ModalKind::ConfirmCancelSync { confirm_focused }) => {
                if handle_cancel_sync_modal_key(key, confirm_focused, mode, sync) {
                    return OnboardingOutcome::Quit;
                }
                return OnboardingOutcome::None;
            }
            _ => {}
        }

        match self.state.stage {
            OnboardingStage::Welcome => self.handle_welcome_key(key, mode, next_request_id),
            OnboardingStage::Form => match mode.clone() {
                InputMode::OnboardingEdit(edit) => {
                    self.handle_edit_key(key, edit, mode, next_request_id)
                }
                _ => self.handle_form_browse_key(key, mode, next_request_id),
            },
            OnboardingStage::PostInitGate => {
                self.handle_post_init_key(key, clipboard, next_request_id)
            }
            OnboardingStage::DeviceReady => self.handle_ready_key(
                key,
                mode,
                sync,
                last_pulled_seq,
                reduced_motion,
                next_request_id,
            ),
        }
    }

    fn request_library_root_probe(
        &mut self,
        path: PathBuf,
        next_request_id: &mut u64,
    ) -> AppEffect {
        let request_id = alloc_request_id(next_request_id);
        self.latest_probe_req_id = request_id;
        AppEffect::ProbeLibraryRoot { request_id, path }
    }

    fn trigger_browse_library_root(&mut self, next_request_id: &mut u64) -> Option<AppEffect> {
        if self.state.browse_in_flight {
            return None;
        }
        self.state.browse_in_flight = true;
        self.state.inline_error = None;
        let trimmed = self.state.library_root.trim();
        let initial = (!trimmed.is_empty()).then(|| PathBuf::from(trimmed));
        let request_id = alloc_request_id(next_request_id);
        self.browse_in_flight_req_id = Some(request_id);
        Some(AppEffect::BrowseLibraryRoot {
            request_id,
            initial,
        })
    }

    fn commit_field_edit(
        &mut self,
        edit: OnboardingFieldEditState,
        next_request_id: &mut u64,
    ) -> Option<AppEffect> {
        let prev_root = self.state.library_root.clone();
        self.state
            .set_form_field_value(edit.field, edit.input.value);
        self.state.inline_error = None;
        let changed_root = edit.field == OnboardingFormField::LibraryRoot
            && (self.state.library_root != prev_root || self.state.library_probe.is_none());
        if changed_root {
            let path = PathBuf::from(&self.state.library_root);
            Some(self.request_library_root_probe(path, next_request_id))
        } else {
            None
        }
    }

    fn handle_welcome_key(
        &mut self,
        key: KeyEvent,
        mode: &mut InputMode,
        next_request_id: &mut u64,
    ) -> OnboardingOutcome {
        let is_repeat = key.kind == KeyEventKind::Repeat;
        if !self.state.anim_settled {
            self.state.settle_animation();
            return OnboardingOutcome::None;
        }
        match key.code {
            KeyCode::Char('q') if !is_repeat => OnboardingOutcome::Quit,
            KeyCode::Char('?') if !is_repeat => OnboardingOutcome::OpenHelp,
            KeyCode::Char('l') | KeyCode::Esc
                if !is_repeat && self.state.replayed_from_initialized =>
            {
                OnboardingOutcome::ExitToLibrary {
                    background_sync: false,
                    done_notice: None,
                }
            }
            KeyCode::Char('1') if !is_repeat => {
                self.state.welcome_choice = 0;
                OnboardingOutcome::None
            }
            KeyCode::Char('2') if !is_repeat => {
                self.state.welcome_choice = 1;
                OnboardingOutcome::None
            }
            KeyCode::Up
            | KeyCode::Char('k')
            | KeyCode::Down
            | KeyCode::Char('j')
            | KeyCode::Tab
            | KeyCode::BackTab => {
                self.state.welcome_choice = if self.state.welcome_choice == 0 { 1 } else { 0 };
                OnboardingOutcome::None
            }
            KeyCode::Enter if !is_repeat => {
                self.state.mode = if self.state.welcome_choice == 0 {
                    OnboardingMode::Init
                } else {
                    OnboardingMode::Pair
                };
                self.state.stage = OnboardingStage::Form;
                self.state.focused_field = OnboardingFormField::ServerUrl;
                self.state.inline_error = None;
                *mode = InputMode::OnboardingEdit(
                    self.state.open_edit_session(OnboardingFormField::ServerUrl),
                );
                let lib_path = PathBuf::from(&self.state.library_root);
                OnboardingOutcome::Effect(
                    self.request_library_root_probe(lib_path, next_request_id),
                )
            }
            _ => OnboardingOutcome::None,
        }
    }

    fn handle_edit_key(
        &mut self,
        key: KeyEvent,
        mut edit: OnboardingFieldEditState,
        mode: &mut InputMode,
        next_request_id: &mut u64,
    ) -> OnboardingOutcome {
        let is_repeat = key.kind == KeyEventKind::Repeat;
        let is_ctrl_r =
            matches!(key.code, KeyCode::Char('r')) && key.modifiers.contains(KeyModifiers::CONTROL);
        let is_ctrl_o =
            matches!(key.code, KeyCode::Char('o')) && key.modifiers.contains(KeyModifiers::CONTROL);

        if is_ctrl_r {
            if !is_repeat {
                self.state.show_secret = !self.state.show_secret;
            }
            *mode = InputMode::OnboardingEdit(edit);
            return OnboardingOutcome::None;
        }
        if is_ctrl_o {
            if is_repeat {
                *mode = InputMode::OnboardingEdit(edit);
                return OnboardingOutcome::None;
            }
            let _ = self.commit_field_edit(edit, next_request_id);
            self.state.focused_field = OnboardingFormField::LibraryRoot;
            *mode = InputMode::Browse;
            return self
                .trigger_browse_library_root(next_request_id)
                .map_or(OnboardingOutcome::None, OnboardingOutcome::Effect);
        }

        match key.code {
            KeyCode::Esc if !is_repeat => {
                // Discard uncommitted edits back to [NORMAL] inside Stage 2.
                *mode = InputMode::Browse;
                OnboardingOutcome::None
            }
            KeyCode::Enter if !is_repeat => {
                *mode = InputMode::Browse;
                self.commit_field_edit(edit, next_request_id)
                    .map_or(OnboardingOutcome::None, OnboardingOutcome::Effect)
            }
            KeyCode::Esc | KeyCode::Enter => {
                *mode = InputMode::OnboardingEdit(edit);
                OnboardingOutcome::None
            }
            KeyCode::Tab | KeyCode::BackTab => {
                let forward = key.code == KeyCode::Tab;
                let current_field = edit.field;
                let effect = self.commit_field_edit(edit, next_request_id);
                let next = OnboardingState::next_field(current_field, forward);
                self.state.focused_field = next;
                if OnboardingState::is_text_field(next) {
                    *mode = InputMode::OnboardingEdit(self.state.open_edit_session(next));
                } else {
                    *mode = InputMode::Browse;
                }
                effect.map_or(OnboardingOutcome::None, OnboardingOutcome::Effect)
            }
            _ => {
                if matches!(edit.input.handle_key(key), TextInputKeyOutcome::Edited) {
                    self.state.inline_error = None;
                }
                *mode = InputMode::OnboardingEdit(edit);
                OnboardingOutcome::None
            }
        }
    }

    fn handle_form_browse_key(
        &mut self,
        key: KeyEvent,
        mode: &mut InputMode,
        next_request_id: &mut u64,
    ) -> OnboardingOutcome {
        let is_repeat = key.kind == KeyEventKind::Repeat;
        let is_ctrl_r =
            matches!(key.code, KeyCode::Char('r')) && key.modifiers.contains(KeyModifiers::CONTROL);
        let is_ctrl_o =
            matches!(key.code, KeyCode::Char('o')) && key.modifiers.contains(KeyModifiers::CONTROL);

        if is_ctrl_r || (!is_repeat && matches!(key.code, KeyCode::Char('v'))) {
            self.state.show_secret = !self.state.show_secret;
            return OnboardingOutcome::None;
        }
        if is_ctrl_o || (!is_repeat && matches!(key.code, KeyCode::Char('b'))) {
            self.state.focused_field = OnboardingFormField::LibraryRoot;
            return self
                .trigger_browse_library_root(next_request_id)
                .map_or(OnboardingOutcome::None, OnboardingOutcome::Effect);
        }

        match key.code {
            KeyCode::Char('q') if !is_repeat => OnboardingOutcome::Quit,
            KeyCode::Char('?') if !is_repeat => OnboardingOutcome::OpenHelp,
            KeyCode::Esc if !is_repeat => {
                self.state.return_to_welcome();
                OnboardingOutcome::None
            }
            KeyCode::Tab | KeyCode::Down | KeyCode::Char('j') => {
                self.state.focused_field =
                    OnboardingState::next_field(self.state.focused_field, true);
                OnboardingOutcome::None
            }
            KeyCode::BackTab | KeyCode::Up | KeyCode::Char('k') => {
                self.state.focused_field =
                    OnboardingState::next_field(self.state.focused_field, false);
                OnboardingOutcome::None
            }
            KeyCode::Left | KeyCode::Right | KeyCode::Char(' ') => {
                if !is_repeat && self.state.focused_field == OnboardingFormField::Platform {
                    self.state.platform = self.state.platform.toggle();
                    self.state.inline_error = None;
                }
                OnboardingOutcome::None
            }
            KeyCode::Enter if !is_repeat => {
                let focused = self.state.focused_field;
                match focused {
                    OnboardingFormField::ServerUrl
                    | OnboardingFormField::SecretOrCode
                    | OnboardingFormField::DeviceName
                    | OnboardingFormField::LibraryRoot => {
                        *mode = InputMode::OnboardingEdit(self.state.open_edit_session(focused));
                        OnboardingOutcome::None
                    }
                    OnboardingFormField::Platform => {
                        self.state.platform = self.state.platform.toggle();
                        OnboardingOutcome::None
                    }
                    OnboardingFormField::Back => {
                        self.state.return_to_welcome();
                        OnboardingOutcome::None
                    }
                    OnboardingFormField::Submit => {
                        if self.state.connect_in_flight {
                            return OnboardingOutcome::None;
                        }
                        if let Err(err) = self.state.validate_form() {
                            self.state.inline_error = Some(err);
                            return OnboardingOutcome::None;
                        }
                        self.state.connect_in_flight = true;
                        self.state.inline_error = None;
                        let request_id = alloc_request_id(next_request_id);
                        self.onboarding_req_id = Some(request_id);
                        let server_url = self.state.server_url.trim().to_string();
                        let device_name = self.state.device_name.trim().to_string();
                        let platform = self.state.platform.as_str().to_string();
                        let library_root = PathBuf::from(self.state.library_root.trim());
                        let effect = match self.state.mode {
                            OnboardingMode::Init => AppEffect::OnboardingInit {
                                request_id,
                                params: Box::new(OnboardingInitParams {
                                    server_url,
                                    bootstrap_secret: self.state.bootstrap_secret.clone(),
                                    device_name,
                                    platform,
                                    library_root,
                                }),
                            },
                            OnboardingMode::Pair => AppEffect::OnboardingPair {
                                request_id,
                                params: Box::new(OnboardingPairParams {
                                    server_url,
                                    code: self.state.pairing_code.trim().to_string(),
                                    device_name,
                                    platform,
                                    library_root,
                                }),
                            },
                        };
                        OnboardingOutcome::Effect(effect)
                    }
                }
            }
            _ => OnboardingOutcome::None,
        }
    }

    fn handle_post_init_key(
        &mut self,
        key: KeyEvent,
        clipboard: &dyn ClipboardPort,
        next_request_id: &mut u64,
    ) -> OnboardingOutcome {
        let is_repeat = key.kind == KeyEventKind::Repeat;
        match key.code {
            KeyCode::Char('q') if !is_repeat => OnboardingOutcome::Quit,
            KeyCode::Char('?') if !is_repeat => OnboardingOutcome::OpenHelp,
            KeyCode::Esc if !is_repeat => {
                self.state.return_to_welcome();
                OnboardingOutcome::None
            }
            KeyCode::Up
            | KeyCode::Char('k')
            | KeyCode::Down
            | KeyCode::Char('j')
            | KeyCode::Tab
            | KeyCode::BackTab => {
                self.state.gate_choice = if self.state.gate_choice == 0 { 1 } else { 0 };
                OnboardingOutcome::None
            }
            KeyCode::Char('c') if !is_repeat => {
                if let Some(qr) = self.state.qr.as_mut() {
                    match clipboard.write_text(&qr.uri) {
                        Ok(()) => {
                            qr.copied = true;
                            self.state.inline_error = None;
                        }
                        Err(err) => {
                            self.state.inline_error = Some(format!(
                                "Clipboard unavailable ({err}) — copy the Pair URI shown above"
                            ));
                        }
                    }
                }
                OnboardingOutcome::None
            }
            KeyCode::Enter if !is_repeat => {
                if self.state.mint_in_flight {
                    return OnboardingOutcome::None;
                }
                if self.state.gate_choice == 1 {
                    self.state.stage = OnboardingStage::DeviceReady;
                    self.state.ready_choice = 0;
                    self.state.inline_error = None;
                    return OnboardingOutcome::None;
                }
                let needs_mint = self
                    .state
                    .qr
                    .as_ref()
                    .is_none_or(|qr| qr.expires_at <= self.state.qr_now);
                if !needs_mint {
                    self.state.stage = OnboardingStage::DeviceReady;
                    self.state.ready_choice = 0;
                    self.state.inline_error = None;
                    return OnboardingOutcome::None;
                }
                self.state.mint_in_flight = true;
                self.state.inline_error = None;
                let server_url = self.state.server_url.trim().to_string();
                let request_id = alloc_request_id(next_request_id);
                self.onboarding_req_id = Some(request_id);
                OnboardingOutcome::Effect(AppEffect::MintPairingCode {
                    request_id,
                    server_url,
                })
            }
            _ => OnboardingOutcome::None,
        }
    }

    fn finish_to_library(&self, sync: &mut SyncCoordinator) -> OnboardingOutcome {
        let done_notice = match &self.state.sync_status {
            ReadySyncStatus::Done(msg) => Some(msg.clone()),
            _ => None,
        };
        let background_sync = sync.handoff_to_background();
        OnboardingOutcome::ExitToLibrary {
            background_sync,
            done_notice,
        }
    }

    fn start_first_sync(
        &mut self,
        sync: &mut SyncCoordinator,
        last_pulled_seq: i64,
        reduced_motion: bool,
        next_request_id: &mut u64,
    ) -> OnboardingOutcome {
        let initial_phase = if last_pulled_seq == 0 {
            SyncPhase::PlanningSeed
        } else {
            SyncPhase::PullingCatalog
        };
        let request_id = alloc_request_id(next_request_id);
        let cancel = sync.start_interactive(
            request_id,
            SyncOrigin::Onboarding,
            initial_phase,
            reduced_motion,
        );
        self.state.inline_error = None;
        self.state.sync_status = ReadySyncStatus::Syncing;
        OnboardingOutcome::Effect(AppEffect::RunInteractiveSync { request_id, cancel })
    }

    fn handle_ready_key(
        &mut self,
        key: KeyEvent,
        mode: &mut InputMode,
        sync: &mut SyncCoordinator,
        last_pulled_seq: i64,
        reduced_motion: bool,
        next_request_id: &mut u64,
    ) -> OnboardingOutcome {
        let is_repeat = key.kind == KeyEventKind::Repeat;
        let sync_status = self.effective_sync_status(sync);
        let in_flight = matches!(sync_status, ReadySyncStatus::Syncing);

        match key.code {
            KeyCode::Char('q') if !is_repeat => {
                if sync.is_in_flight() {
                    if sync.is_cancelling() {
                        OnboardingOutcome::Quit
                    } else {
                        *mode = InputMode::ModalOverlay(ModalKind::ConfirmCancelSync {
                            confirm_focused: false,
                        });
                        OnboardingOutcome::None
                    }
                } else {
                    OnboardingOutcome::Quit
                }
            }
            KeyCode::Esc if !is_repeat && in_flight => {
                if sync.is_in_flight() {
                    if sync.is_cancelling() {
                        OnboardingOutcome::Quit
                    } else {
                        *mode = InputMode::ModalOverlay(ModalKind::ConfirmCancelSync {
                            confirm_focused: false,
                        });
                        OnboardingOutcome::None
                    }
                } else {
                    OnboardingOutcome::Quit
                }
            }
            KeyCode::Char('?') if !is_repeat => OnboardingOutcome::OpenHelp,
            KeyCode::Char('l') if !is_repeat => self.finish_to_library(sync),
            KeyCode::Char('b') if !is_repeat && in_flight => self.finish_to_library(sync),
            KeyCode::Up
            | KeyCode::Char('k')
            | KeyCode::Down
            | KeyCode::Char('j')
            | KeyCode::Tab
            | KeyCode::BackTab
                if matches!(sync_status, ReadySyncStatus::Idle) =>
            {
                self.state.ready_choice = if self.state.ready_choice == 0 { 1 } else { 0 };
                OnboardingOutcome::None
            }
            KeyCode::Enter if !is_repeat => match sync_status {
                ReadySyncStatus::Idle => {
                    if self.state.ready_choice == 1 {
                        self.finish_to_library(sync)
                    } else {
                        self.start_first_sync(
                            sync,
                            last_pulled_seq,
                            reduced_motion,
                            next_request_id,
                        )
                    }
                }
                ReadySyncStatus::Syncing => OnboardingOutcome::None,
                ReadySyncStatus::Done(_) => self.finish_to_library(sync),
                ReadySyncStatus::Error(_) => {
                    self.start_first_sync(sync, last_pulled_seq, reduced_motion, next_request_id)
                }
            },
            _ => OnboardingOutcome::None,
        }
    }
}

pub(super) fn handle_seed_reconcile_modal_key(
    key: KeyEvent,
    summary: SeedReconcileSummary,
    confirm_focused: bool,
    ctx: SeedReconcileModalCtx<'_>,
) -> SeedReconcileModalOutcome {
    let SeedReconcileModalCtx {
        mode,
        sync,
        onboarding,
        next_request_id,
        reduced_motion,
    } = ctx;
    let is_repeat = key.kind == KeyEventKind::Repeat;
    match key.code {
        KeyCode::Esc if !is_repeat => {
            *mode = InputMode::Browse;
            sync.clear_pending_reconcile_plan();
            if let Some(wf) = onboarding {
                wf.state.sync_status = ReadySyncStatus::Idle;
                SeedReconcileModalOutcome::None
            } else {
                SeedReconcileModalOutcome::CancelledInBackground
            }
        }
        KeyCode::Tab
        | KeyCode::BackTab
        | KeyCode::Left
        | KeyCode::Right
        | KeyCode::Char('h')
        | KeyCode::Char('l') => {
            *mode = InputMode::ModalOverlay(ModalKind::ConfirmSeedReconcile {
                summary,
                confirm_focused: !confirm_focused,
            });
            SeedReconcileModalOutcome::None
        }
        KeyCode::Enter if !is_repeat => {
            if !confirm_focused {
                *mode = InputMode::Browse;
                sync.clear_pending_reconcile_plan();
                return if let Some(wf) = onboarding {
                    wf.state.sync_status = ReadySyncStatus::Idle;
                    SeedReconcileModalOutcome::None
                } else {
                    SeedReconcileModalOutcome::CancelledInBackground
                };
            }
            let Some(plan) = sync.take_pending_reconcile_plan() else {
                return SeedReconcileModalOutcome::None;
            };
            *mode = InputMode::Browse;
            let request_id = alloc_request_id(next_request_id);
            let origin = if let Some(wf) = onboarding {
                wf.state.sync_status = ReadySyncStatus::Syncing;
                SyncOrigin::Onboarding
            } else {
                SyncOrigin::Background
            };
            let cancel = sync.start_apply_reconcile(request_id, origin, reduced_motion);
            SeedReconcileModalOutcome::Effect(AppEffect::ApplySeedReconcileAndSync {
                request_id,
                plan: Box::new(plan),
                cancel,
            })
        }
        _ => SeedReconcileModalOutcome::None,
    }
}

/// Handles keys for [`ModalKind::ConfirmCancelSync`]; returns `true` when the app should quit.
pub(super) fn handle_cancel_sync_modal_key(
    key: KeyEvent,
    confirm_focused: bool,
    mode: &mut InputMode,
    sync: &mut SyncCoordinator,
) -> bool {
    let is_repeat = key.kind == KeyEventKind::Repeat;
    match key.code {
        KeyCode::Esc if !is_repeat => {
            *mode = InputMode::Browse;
            false
        }
        KeyCode::Char('q') if !is_repeat => sync.is_cancelling(),
        KeyCode::Tab
        | KeyCode::BackTab
        | KeyCode::Left
        | KeyCode::Right
        | KeyCode::Char('h')
        | KeyCode::Char('l') => {
            *mode = InputMode::ModalOverlay(ModalKind::ConfirmCancelSync {
                confirm_focused: !confirm_focused,
            });
            false
        }
        KeyCode::Enter if !is_repeat => {
            *mode = InputMode::Browse;
            if confirm_focused {
                sync.cancel_active(true);
            }
            false
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::app::ClipboardPort;
    use lomus_core::SyncPhase;

    struct NoopClipboard;
    impl ClipboardPort for NoopClipboard {
        fn write_text(&self, _text: &str) -> Result<(), String> {
            Ok(())
        }
    }

    fn make_workflow() -> OnboardingWorkflow {
        OnboardingWorkflow::new(
            true,
            true,
            "keyring".to_string(),
            false,
            Some("http://127.0.0.1:8080".to_string()),
            Some(PathBuf::from("/tmp/music")),
        )
    }

    fn press(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn discards_stale_probe_and_auth_responses() {
        let mut wf = make_workflow();
        let mut mode = InputMode::Browse;
        let mut sync = SyncCoordinator::default();
        let mut next_id = 1u64;

        // Enter Form (requests probe id = 1), then simulate newer probe id = 5.
        let out = wf.handle_key(
            press(KeyCode::Enter),
            OnboardingKeyCtx {
                mode: &mut mode,
                sync: &mut sync,
                clipboard: &NoopClipboard,
                last_pulled_seq: 0,
                reduced_motion: true,
                next_request_id: &mut next_id,
            },
        );
        assert!(matches!(
            out,
            OnboardingOutcome::Effect(AppEffect::ProbeLibraryRoot { request_id: 1, .. })
        ));

        wf.handle_library_root_probed(
            5,
            LibraryRootProbe {
                path: "/tmp/new".to_string(),
                exists: true,
                is_dir: true,
                playlist_count: 2,
                audio_file_count: 10,
                error: None,
            },
        );
        // Stale probe id = 3 must be ignored.
        wf.handle_library_root_probed(
            3,
            LibraryRootProbe {
                path: "/tmp/old".to_string(),
                exists: false,
                is_dir: false,
                playlist_count: 0,
                audio_file_count: 0,
                error: None,
            },
        );
        assert_eq!(wf.library_probe.as_ref().unwrap().path, "/tmp/new");

        // Stale auth response when no auth request is in flight is ignored.
        let matched = wf.handle_auth_finished(
            99,
            OnboardingMode::Init,
            Ok(1),
            wf.library_probe.clone().unwrap(),
            &mut mode,
            &mut sync,
        );
        assert!(!matched);
        assert_eq!(wf.stage, OnboardingStage::Form);
    }

    #[test]
    fn projects_stage4_sync_status_from_coordinator() {
        let mut wf = make_workflow();
        wf.stage = OnboardingStage::DeviceReady;
        let mut sync = SyncCoordinator::default();
        assert_eq!(wf.effective_sync_status(&sync), ReadySyncStatus::Idle);

        let _cancel =
            sync.start_interactive(10, SyncOrigin::Onboarding, SyncPhase::ScanningLibrary, true);
        assert_eq!(wf.effective_sync_status(&sync), ReadySyncStatus::Syncing);

        // Background handoff stops projecting Onboarding Syncing.
        assert!(sync.handoff_to_background());
        assert_eq!(wf.effective_sync_status(&sync), ReadySyncStatus::Idle);
    }
}
