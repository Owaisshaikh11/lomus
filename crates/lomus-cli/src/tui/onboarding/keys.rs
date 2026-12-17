use super::super::app::{
    AppEffect, ClipboardPort, OnboardingInitParams, OnboardingPairParams, alloc_request_id,
};
use super::super::state::{
    InputMode, ModalKind, OnboardingFieldEditState, OnboardingFormField, TextInputKeyOutcome,
};
use super::super::sync_coordinator::{SyncCoordinator, SyncOrigin};
use super::state::{OnboardingMode, OnboardingStage, OnboardingState, ReadySyncStatus};
use super::{
    OnboardingKeyCtx, OnboardingOutcome, OnboardingWorkflow, SeedReconcileModalCtx,
    SeedReconcileModalOutcome,
};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use lomus_core::{SeedReconcileSummary, SyncPhase};
use std::path::PathBuf;

impl OnboardingWorkflow {
    pub(crate) fn handle_key(
        &mut self,
        key: KeyEvent,
        ctx: OnboardingKeyCtx<'_>,
    ) -> OnboardingOutcome {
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
        self.state.sync_status = ReadySyncStatus::Idle;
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
            KeyCode::Char('q') if !is_repeat => request_quit_or_confirm_cancel(mode, sync),
            KeyCode::Esc if !is_repeat && in_flight => request_quit_or_confirm_cancel(mode, sync),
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

fn request_quit_or_confirm_cancel(
    mode: &mut InputMode,
    sync: &SyncCoordinator,
) -> OnboardingOutcome {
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

fn cancel_seed_reconcile(
    mode: &mut InputMode,
    sync: &mut SyncCoordinator,
    onboarding: Option<&mut OnboardingWorkflow>,
) -> SeedReconcileModalOutcome {
    *mode = InputMode::Browse;
    sync.clear_pending_reconcile_plan();
    if let Some(wf) = onboarding {
        wf.state.sync_status = ReadySyncStatus::Idle;
        SeedReconcileModalOutcome::None
    } else {
        SeedReconcileModalOutcome::CancelledInBackground
    }
}

pub(crate) fn handle_seed_reconcile_modal_key(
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
        KeyCode::Esc if !is_repeat => cancel_seed_reconcile(mode, sync, onboarding),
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
                return cancel_seed_reconcile(mode, sync, onboarding);
            }
            let Some(plan) = sync.take_pending_reconcile_plan() else {
                return SeedReconcileModalOutcome::None;
            };
            *mode = InputMode::Browse;
            let request_id = alloc_request_id(next_request_id);
            let origin = if let Some(wf) = onboarding {
                wf.state.sync_status = ReadySyncStatus::Idle;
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
pub(crate) fn handle_cancel_sync_modal_key(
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
