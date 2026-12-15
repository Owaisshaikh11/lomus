use crate::error::CoreError;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// High-level phase inside a **Sync Session** or Seed Reconciliation run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SyncPhase {
    PlanningSeed,
    ApplyingSeed,
    PullingCatalog,
    ScanningLibrary,
    ReconcilingCatalog,
    PushingCatalog,
    DiscoveringDevices,
    StagingBlobs,
    DownloadingCoverArt,
    DownloadingTracks,
    CleaningUp,
}

impl SyncPhase {
    /// Human-readable phase label suitable for status cards.
    pub fn label(self) -> &'static str {
        match self {
            Self::PlanningSeed => "Inspecting Catalog & Library Root",
            Self::ApplyingSeed => "Applying Seed Reconciliation",
            Self::PullingCatalog => "Pulling Catalog deltas",
            Self::ScanningLibrary => "Scanning & hashing Library Root",
            Self::ReconcilingCatalog => "Reconciling offline edits",
            Self::PushingCatalog => "Pushing Catalog mutations",
            Self::DiscoveringDevices => "Discovering LAN Devices",
            Self::StagingBlobs => "Staging blobs to cloud",
            Self::DownloadingCoverArt => "Downloading Cover Art",
            Self::DownloadingTracks => "Downloading Tracks",
            Self::CleaningUp => "Finalizing & cleaning up",
        }
    }

    /// Compact phase label for narrow headers and top status pills.
    pub fn short_label(self) -> &'static str {
        match self {
            Self::PlanningSeed => "Inspecting",
            Self::ApplyingSeed => "Reconciling",
            Self::PullingCatalog => "Pulling",
            Self::ScanningLibrary => "Hashing",
            Self::ReconcilingCatalog => "Reconciling",
            Self::PushingCatalog => "Pushing",
            Self::DiscoveringDevices => "Discovering",
            Self::StagingBlobs => "Staging",
            Self::DownloadingCoverArt => "Cover Art",
            Self::DownloadingTracks => "Tracks",
            Self::CleaningUp => "Finalizing",
        }
    }
}

/// Structured live progress event emitted by [`super::SyncSession`] during sync or seed reconciliation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncProgressEvent {
    pub phase: SyncPhase,
    pub items_done: usize,
    pub items_total: Option<usize>,
    pub bytes_done: u64,
    pub bytes_total: Option<u64>,
    pub current_item: Option<String>,
    pub phase_completed: bool,
}

/// Callback invoked synchronously as sync phases, files, and transfers advance.
pub type SyncObserver = Arc<dyn Fn(SyncProgressEvent) + Send + Sync>;

/// Cooperative cancellation token checked between phases, files, and transfer chunks.
#[derive(Debug, Clone, Default)]
pub struct SyncCancelToken {
    cancelled: Arc<AtomicBool>,
}

impl SyncCancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    pub fn check(&self) -> Result<(), CoreError> {
        if self.is_cancelled() {
            Err(CoreError::SyncCancelled)
        } else {
            Ok(())
        }
    }
}

/// Internal progress and cancellation coordinator threaded through sync pipelines.
#[derive(Clone, Default)]
pub(crate) struct SyncReporter {
    observer: Option<SyncObserver>,
    cancel: SyncCancelToken,
}

impl SyncReporter {
    pub fn new(observer: Option<SyncObserver>, cancel: Option<SyncCancelToken>) -> Self {
        Self {
            observer,
            cancel: cancel.unwrap_or_default(),
        }
    }

    pub fn check_cancelled(&self) -> Result<(), CoreError> {
        self.cancel.check()
    }

    pub fn emit(&self, event: SyncProgressEvent) {
        if let Some(obs) = &self.observer {
            obs(event);
        }
    }

    pub fn phase_start(
        &self,
        phase: SyncPhase,
        items_total: Option<usize>,
        bytes_total: Option<u64>,
        detail: Option<String>,
    ) {
        self.emit(SyncProgressEvent {
            phase,
            items_done: 0,
            items_total,
            bytes_done: 0,
            bytes_total,
            current_item: detail,
            phase_completed: false,
        });
    }

    pub fn phase_progress(
        &self,
        phase: SyncPhase,
        items_done: usize,
        items_total: Option<usize>,
        bytes_done: u64,
        bytes_total: Option<u64>,
        current_item: Option<String>,
    ) {
        self.emit(SyncProgressEvent {
            phase,
            items_done,
            items_total,
            bytes_done,
            bytes_total,
            current_item,
            phase_completed: false,
        });
    }

    pub fn phase_done(
        &self,
        phase: SyncPhase,
        items_done: usize,
        items_total: Option<usize>,
        bytes_done: u64,
        bytes_total: Option<u64>,
    ) {
        self.emit(SyncProgressEvent {
            phase,
            items_done,
            items_total,
            bytes_done,
            bytes_total,
            current_item: None,
            phase_completed: true,
        });
    }
}
