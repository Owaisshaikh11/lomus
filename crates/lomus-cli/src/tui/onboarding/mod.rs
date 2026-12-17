mod keys;
mod render;
mod render_stages;
mod state;

use super::app::{AppEffect, ClipboardPort, alloc_request_id};
use super::state::{InputMode, OnboardingFormField, TextInput};
use super::sync_coordinator::{SyncCompletion, SyncCoordinator, SyncOrigin};
use chrono::Utc;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub(super) use keys::{handle_cancel_sync_modal_key, handle_seed_reconcile_modal_key};
pub use render::render_onboarding;
pub(super) use render_stages::{render_cancel_sync_modal, render_seed_reconcile_modal};
pub use state::{
    LibraryRootProbe, MintedPairQr, OnboardingMode, OnboardingPlatform, OnboardingStage,
    OnboardingState, ReadySyncStatus, build_qr_lines, default_device_name, default_library_root,
    default_platform, is_reduced_motion_env, parse_dotenv_onboarding_values, parse_pairing_uri,
    probe_library_root,
};

/// Shared host context passed to [`OnboardingWorkflow::handle_key`].
pub(crate) struct OnboardingKeyCtx<'a> {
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
    pub(crate) state: OnboardingState,
    latest_probe_req_id: u64,
    browse_in_flight_req_id: Option<u64>,
    onboarding_req_id: Option<u64>,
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

    pub fn apply_env_prefill(&mut self, server_url: Option<&str>, bootstrap_secret: Option<&str>) {
        self.state.apply_env_prefill(server_url, bootstrap_secret);
    }

    pub fn server_url(&self) -> &str {
        &self.state.server_url
    }

    pub fn bootstrap_secret(&self) -> &str {
        &self.state.bootstrap_secret
    }

    pub fn clear_auth_inputs(&mut self) {
        self.state.server_url.clear();
        self.state.bootstrap_secret.clear();
    }

    pub fn advance_to_device_ready(&mut self) {
        self.state.stage = OnboardingStage::DeviceReady;
    }

    pub fn sync_status(&self) -> &ReadySyncStatus {
        &self.state.sync_status
    }

    pub fn is_animation_settled(&self) -> bool {
        self.state.anim_settled
    }

    pub fn stage(&self) -> OnboardingStage {
        self.state.stage
    }

    pub fn apply_env_defaults(&mut self) {
        self.state.apply_env_defaults();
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

    fn request_library_root_probe(
        &mut self,
        path: PathBuf,
        next_request_id: &mut u64,
    ) -> AppEffect {
        let request_id = alloc_request_id(next_request_id);
        self.latest_probe_req_id = request_id;
        AppEffect::ProbeLibraryRoot { request_id, path }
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::app::ClipboardPort;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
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
        assert_eq!(wf.state.library_probe.as_ref().unwrap().path, "/tmp/new");

        // Stale auth response when no auth request is in flight is ignored.
        let matched = wf.handle_auth_finished(
            99,
            OnboardingMode::Init,
            Ok(1),
            wf.state.library_probe.clone().unwrap(),
            &mut mode,
            &mut sync,
        );
        assert!(!matched);
        assert_eq!(wf.state.stage, OnboardingStage::Form);
    }

    #[test]
    fn projects_stage4_sync_status_from_coordinator() {
        let mut wf = make_workflow();
        wf.state.stage = OnboardingStage::DeviceReady;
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
