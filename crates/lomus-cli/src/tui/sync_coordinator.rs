use super::sync_progress::SyncLiveState;
pub use super::sync_progress::SyncOrigin;
use lomus_core::{
    CoreError, SeedReconcilePlan, SeedReconcileSummary, SyncCancelToken, SyncPhase,
    SyncProgressEvent,
};
use std::time::{Duration, Instant};

/// Metadata for the single active sync or seed-reconciliation run owned by [`SyncCoordinator`].
#[derive(Debug, Clone)]
pub struct ActiveSync {
    pub request_id: u64,
    pub origin: SyncOrigin,
    pub cancel: SyncCancelToken,
}

/// Action required after `sync_interactive` pauses on [`lomus_core::SyncOutcome::NeedsSeedReconcileConfirm`].
#[derive(Debug)]
pub enum SeedReconcileDispatch {
    PromptUser {
        origin: SyncOrigin,
        summary: SeedReconcileSummary,
    },
    Cancelled {
        origin: SyncOrigin,
        should_quit: bool,
    },
}

/// Terminal outcome produced by [`SyncCoordinator::finish_sync`].
#[derive(Debug)]
pub enum SyncCompletion {
    Succeeded {
        origin: SyncOrigin,
        summary: String,
        should_quit: bool,
    },
    Cancelled {
        origin: SyncOrigin,
        should_quit: bool,
    },
    Failed {
        origin: SyncOrigin,
        error: String,
        should_quit: bool,
    },
}

impl SyncCompletion {
    pub fn origin(&self) -> SyncOrigin {
        match self {
            Self::Succeeded { origin, .. }
            | Self::Cancelled { origin, .. }
            | Self::Failed { origin, .. } => *origin,
        }
    }

    pub fn should_quit(&self) -> bool {
        match self {
            Self::Succeeded { should_quit, .. }
            | Self::Cancelled { should_quit, .. }
            | Self::Failed { should_quit, .. } => *should_quit,
        }
    }
}

/// Single owner of TUI sync tracking across Onboarding Stage 4 and Background Views 1–4.
#[derive(Debug, Default)]
pub struct SyncCoordinator {
    active: Option<ActiveSync>,
    progress: Option<SyncLiveState>,
    pending_reconcile_plan: Option<SeedReconcilePlan>,
    quit_after_cancel: bool,
    live_refresh_in_flight: bool,
    live_refresh_queued: bool,
    last_live_refresh_at: Option<Instant>,
}

impl SyncCoordinator {
    pub fn is_in_flight(&self) -> bool {
        self.active.is_some()
    }

    pub fn active_request_id(&self) -> Option<u64> {
        self.active.as_ref().map(|a| a.request_id)
    }

    pub fn active_origin(&self) -> Option<SyncOrigin> {
        self.active.as_ref().map(|a| a.origin)
    }

    pub fn active_cancel_token(&self) -> Option<&SyncCancelToken> {
        self.active.as_ref().map(|a| &a.cancel)
    }

    pub fn progress(&self) -> Option<&SyncLiveState> {
        self.progress.as_ref()
    }

    pub fn has_pending_reconcile_plan(&self) -> bool {
        self.pending_reconcile_plan.is_some()
    }

    pub fn take_pending_reconcile_plan(&mut self) -> Option<SeedReconcilePlan> {
        self.pending_reconcile_plan.take()
    }

    pub fn is_cancelling(&self) -> bool {
        self.progress.as_ref().is_some_and(|p| p.cancelling)
    }

    pub fn tick(&mut self, now: Instant) {
        if let Some(progress) = &mut self.progress {
            progress.tick(now);
        }
    }

    pub fn tick_interval(&self) -> Option<Duration> {
        self.progress
            .as_ref()
            .filter(|p| p.is_active())
            .map(|p| Duration::from_millis(if p.reduced_motion { 250 } else { 120 }))
    }

    /// Starts a new interactive sync run and returns its cooperative cancellation token.
    pub fn start_interactive(
        &mut self,
        request_id: u64,
        origin: SyncOrigin,
        initial_phase: SyncPhase,
        reduced_motion: bool,
    ) -> SyncCancelToken {
        self.start_run(request_id, origin, initial_phase, reduced_motion, true)
    }

    /// Starts applying a confirmed [`SeedReconcilePlan`] and returns its cancellation token.
    pub fn start_apply_reconcile(
        &mut self,
        request_id: u64,
        origin: SyncOrigin,
        reduced_motion: bool,
    ) -> SyncCancelToken {
        self.start_run(
            request_id,
            origin,
            SyncPhase::ApplyingSeed,
            reduced_motion,
            false,
        )
    }

    fn start_run(
        &mut self,
        request_id: u64,
        origin: SyncOrigin,
        initial_phase: SyncPhase,
        reduced_motion: bool,
        clear_plan: bool,
    ) -> SyncCancelToken {
        let cancel = SyncCancelToken::new();
        self.active = Some(ActiveSync {
            request_id,
            origin,
            cancel: cancel.clone(),
        });
        if clear_plan {
            self.pending_reconcile_plan = None;
        }
        self.quit_after_cancel = false;
        self.progress = Some(SyncLiveState::new(origin, initial_phase, reduced_motion));
        cancel
    }

    pub fn clear_pending_reconcile_plan(&mut self) {
        self.pending_reconcile_plan = None;
    }

    /// Stores a standalone Seed Reconciliation plan (e.g. triggered from View `4`) for confirmation.
    pub fn set_pending_reconcile_plan(&mut self, plan: SeedReconcilePlan) -> SeedReconcileSummary {
        let summary = plan.summary.clone();
        self.pending_reconcile_plan = Some(plan);
        summary
    }

    /// Switches an in-flight `Onboarding` sync to `Background` in place without copying IDs or plans.
    pub fn handoff_to_background(&mut self) -> bool {
        let in_flight = self
            .active
            .as_ref()
            .is_some_and(|a| a.origin == SyncOrigin::Onboarding);
        if let Some(active) = self.active.as_mut() {
            active.origin = SyncOrigin::Background;
        }
        if in_flight {
            if let Some(progress) = self.progress.as_mut() {
                progress.origin = SyncOrigin::Background;
            }
        } else {
            self.progress = None;
        }
        in_flight
    }

    /// Signals cooperative cancellation on the active sync run (if any).
    pub fn cancel_active(&mut self, quit_after: bool) {
        if let Some(active) = &self.active {
            active.cancel.cancel();
        }
        if let Some(progress) = &mut self.progress {
            progress.cancelling = true;
        }
        if quit_after {
            self.quit_after_cancel = true;
        }
    }

    /// Applies an incoming [`SyncProgressEvent`] if `request_id` matches the active sync.
    /// Returns `true` when a background snapshot refresh (`LoadSnapshot`) should be dispatched.
    pub fn handle_progress(
        &mut self,
        request_id: u64,
        event: &SyncProgressEvent,
        reduced_motion: bool,
        now: Instant,
    ) -> bool {
        let Some(origin) = self
            .active
            .as_ref()
            .filter(|a| a.request_id == request_id)
            .map(|a| a.origin)
        else {
            return false;
        };
        if let Some(progress) = self.progress.as_mut() {
            progress.apply_event(event.clone(), now);
        } else {
            let mut live = SyncLiveState::new_at(origin, event.phase, reduced_motion, now);
            live.apply_event(event.clone(), now);
            self.progress = Some(live);
        }
        if origin == SyncOrigin::Background {
            self.should_dispatch_live_refresh(event, now)
        } else {
            false
        }
    }

    fn should_dispatch_live_refresh(&mut self, event: &SyncProgressEvent, now: Instant) -> bool {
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
            return false;
        }
        if self.live_refresh_in_flight {
            self.live_refresh_queued = true;
            return false;
        }
        self.live_refresh_in_flight = true;
        self.last_live_refresh_at = Some(now);
        true
    }

    /// Marks the in-flight live `LoadSnapshot` finished and reports whether a coalesced refresh should run.
    pub fn on_snapshot_loaded(&mut self, now: Instant) -> bool {
        self.live_refresh_in_flight = false;
        if self.live_refresh_queued && self.is_in_flight() {
            self.live_refresh_queued = false;
            self.live_refresh_in_flight = true;
            self.last_live_refresh_at = Some(now);
            true
        } else {
            self.live_refresh_queued = false;
            false
        }
    }

    /// Records a `NeedsSeedReconcileConfirm` pause, honoring any concurrent cancel request.
    pub fn handle_needs_seed_reconcile(
        &mut self,
        request_id: u64,
        plan: SeedReconcilePlan,
    ) -> Option<SeedReconcileDispatch> {
        if self
            .active
            .as_ref()
            .is_none_or(|a| a.request_id != request_id)
        {
            return None;
        }
        let active = self.active.take()?;
        self.live_refresh_queued = false;
        if self.quit_after_cancel || active.cancel.is_cancelled() {
            self.progress = None;
            return Some(SeedReconcileDispatch::Cancelled {
                origin: active.origin,
                should_quit: self.quit_after_cancel,
            });
        }
        let summary = plan.summary.clone();
        self.pending_reconcile_plan = Some(plan);
        self.progress = None;
        Some(SeedReconcileDispatch::PromptUser {
            origin: active.origin,
            summary,
        })
    }

    /// Completes an active sync run, discarding stale `request_id` responses.
    pub fn finish_sync(
        &mut self,
        request_id: u64,
        result: Result<String, String>,
    ) -> Option<SyncCompletion> {
        if self
            .active
            .as_ref()
            .is_none_or(|a| a.request_id != request_id)
        {
            return None;
        }
        let active = self.active.take()?;
        self.live_refresh_queued = false;
        let should_quit = self.quit_after_cancel;
        match result {
            Ok(summary) => {
                if let Some(progress) = self.progress.as_mut() {
                    progress.mark_finished(summary.clone());
                }
                Some(SyncCompletion::Succeeded {
                    origin: active.origin,
                    summary,
                    should_quit,
                })
            }
            Err(err) if err == CoreError::SyncCancelled.to_string() => {
                self.progress = None;
                Some(SyncCompletion::Cancelled {
                    origin: active.origin,
                    should_quit,
                })
            }
            Err(error) => {
                if let Some(progress) = self.progress.as_mut() {
                    progress.mark_failed(error.clone());
                }
                Some(SyncCompletion::Failed {
                    origin: active.origin,
                    error,
                    should_quit,
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn progress_event(phase: SyncPhase, phase_completed: bool) -> SyncProgressEvent {
        SyncProgressEvent {
            phase,
            items_done: 1,
            items_total: Some(2),
            bytes_done: 0,
            bytes_total: None,
            current_item: None,
            phase_completed,
        }
    }

    #[test]
    fn handoff_switches_origin_without_copying_ids_and_coalesces_live_refresh() {
        let mut coord = SyncCoordinator::default();
        let token =
            coord.start_interactive(42, SyncOrigin::Onboarding, SyncPhase::PlanningSeed, true);
        assert!(coord.is_in_flight());
        assert_eq!(coord.active_request_id(), Some(42));
        assert_eq!(coord.active_origin(), Some(SyncOrigin::Onboarding));
        assert!(!token.is_cancelled());

        let t0 = Instant::now();
        // Onboarding progress never dispatches background Library snapshot refreshes.
        assert!(!coord.handle_progress(
            42,
            &progress_event(SyncPhase::ScanningLibrary, false),
            true,
            t0
        ));

        // Handoff switches origin to Background in place.
        assert!(coord.handoff_to_background());
        assert_eq!(coord.active_request_id(), Some(42));
        assert_eq!(coord.active_origin(), Some(SyncOrigin::Background));
        assert_eq!(
            coord.progress().map(|p| p.origin),
            Some(SyncOrigin::Background)
        );

        // Background progress triggers one refresh and coalesces subsequent phase boundaries.
        assert!(coord.handle_progress(
            42,
            &progress_event(SyncPhase::DownloadingTracks, false),
            true,
            t0 + Duration::from_secs(2)
        ));
        assert!(!coord.handle_progress(
            42,
            &progress_event(SyncPhase::PullingCatalog, true),
            true,
            t0 + Duration::from_secs(2)
        ));
        assert!(coord.on_snapshot_loaded(t0 + Duration::from_secs(3)));
        assert!(!coord.on_snapshot_loaded(t0 + Duration::from_secs(4)));

        // Stale request_id completion is ignored; matching request_id succeeds.
        assert!(coord.finish_sync(999, Ok("stale".into())).is_none());
        let done = coord
            .finish_sync(42, Ok("Synced ok".into()))
            .expect("matching completion");
        assert!(matches!(
            done,
            SyncCompletion::Succeeded {
                origin: SyncOrigin::Background,
                should_quit: false,
                ..
            }
        ));
        assert!(!coord.is_in_flight());
        assert!(coord.progress().is_some());
    }

    #[test]
    fn cancel_sets_token_and_clears_progress_on_sync_cancelled() {
        let mut coord = SyncCoordinator::default();
        let token =
            coord.start_interactive(7, SyncOrigin::Background, SyncPhase::PullingCatalog, true);
        coord.cancel_active(true);
        assert!(token.is_cancelled());
        assert!(coord.is_cancelling());

        let outcome = coord
            .finish_sync(7, Err(CoreError::SyncCancelled.to_string()))
            .expect("cancel completion");
        assert!(matches!(
            outcome,
            SyncCompletion::Cancelled {
                origin: SyncOrigin::Background,
                should_quit: true,
            }
        ));
        assert!(coord.progress().is_none());
        assert!(!coord.is_in_flight());
    }
}
