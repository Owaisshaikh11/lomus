mod conflicts;
mod devices;
mod fs_align;
mod hygiene;
mod library;
mod progress;
mod pull;
mod push;
mod reconcile;
mod seed_reconcile;
mod session;

pub use devices::{InitOptions, PairOptions, build_pairing_uri};
pub(crate) use fs_align::materialize_track_tags_on_disk;
pub(crate) use progress::SyncReporter;
pub use progress::{SyncCancelToken, SyncObserver, SyncPhase, SyncProgressEvent};
pub use seed_reconcile::{SeedReconcileOutcome, SeedReconcilePlan, SeedReconcileSummary};
pub(crate) use session::SyncSessionInner;
pub use session::{SessionAdapters, SyncRunOptions, SyncSession};

use crate::blob_transfer::transfer_missing_blobs;
use crate::credentials::CredentialStore;
use crate::domain::{ScanSummary, SyncMode};
use crate::error::CoreError;
use crate::fs_ops::FsOps;
use crate::remote::CatalogRemote;
use crate::scanner::scan_library_internal_with_progress;
use crate::store::LocalStore;
use chrono::Utc;
use fs_align::{align_local_playlist_dir, align_local_track_filenames, drain_pending_fs_ops};
use pull::{
    materialize_pulled_deltas, materialize_pulled_deltas_filtering, pending_outbox_entity_sets,
    pull_deltas, tracks_with_unscanned_disk_edits,
};
use push::push_outbox_batches_with_progress;
use reconcile::reconcile_outbox_with_catalog;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;
use uuid::Uuid;

/// Bounded retry/backoff policy for R2 presigned `PUT`/`GET` transfers in Phase 5.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransferRetryPolicy {
    pub max_attempts: usize,
    pub initial_backoff: Duration,
    pub max_backoff: Duration,
}

impl Default for TransferRetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 3,
            initial_backoff: Duration::from_millis(250),
            max_backoff: Duration::from_secs(4),
        }
    }
}

impl TransferRetryPolicy {
    pub fn backoff_for_retry(&self, retry_index: usize) -> Duration {
        crate::remote::exponential_backoff(self.initial_backoff, self.max_backoff, retry_index)
    }
}

/// Outcome of [`SyncSession::sync_interactive`].
#[derive(Debug, Clone)]
pub enum SyncOutcome {
    /// Sync completed all phases (including standard sync or auto seed reconciliation).
    Completed(SyncSummary),
    /// Initial seed reconciliation is required and paused before mutating DB or disk.
    NeedsSeedReconcileConfirm(SeedReconcilePlan),
}

/// Summary returned by [`SyncSession::sync`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SyncSummary {
    pub sync_mode: SyncMode,
    pub scan: ScanSummary,
    pub pushed_mutations: usize,
    pub pulled_deltas: usize,
    /// Distinct Tracks added, updated, or removed during push/pull.
    pub tracks_synced: usize,
    /// Distinct Playlists added, updated, or removed during push/pull.
    pub playlists_synced: usize,
    /// Distinct Track Tag edits synced during push/pull.
    pub tag_edits_synced: usize,
    /// Distinct Playlist Membership changes synced during push/pull.
    pub memberships_synced: usize,
    pub last_pulled_seq: i64,
    pub drained_fs_ops: usize,
    pub deferred_fs_ops: usize,
    pub staged_blobs: usize,
    pub downloaded_tracks: usize,
    pub downloaded_cover_arts: usize,
    pub resumed_downloads: usize,
    pub acked_blobs: usize,
    pub seed_reconcile: Option<SeedReconcileOutcome>,
    pub warnings: Vec<String>,
}

impl SyncSummary {
    /// Total audio and Cover Art files staged or downloaded during this sync.
    pub fn transferred_blobs(&self) -> usize {
        self.staged_blobs + self.downloaded_tracks + self.downloaded_cover_arts
    }
}

#[derive(Debug, Default)]
pub(crate) struct SyncEntityCounts {
    tracks: HashSet<String>,
    playlists: HashSet<String>,
    tag_edits: HashSet<String>,
    memberships: HashSet<String>,
}

impl SyncEntityCounts {
    pub(crate) fn record(
        &mut self,
        entity_type: crate::domain::CatalogEntityType,
        entity_id: &str,
    ) {
        use crate::domain::CatalogEntityType;
        match entity_type {
            CatalogEntityType::Track => {
                self.tracks.insert(entity_id.to_owned());
            }
            CatalogEntityType::Playlist => {
                self.playlists.insert(entity_id.to_owned());
            }
            CatalogEntityType::TrackTag => {
                self.tag_edits.insert(entity_id.to_owned());
            }
            CatalogEntityType::PlaylistMembership => {
                self.memberships.insert(entity_id.to_owned());
            }
            CatalogEntityType::CoverArt
            | CatalogEntityType::SyncConflict
            | CatalogEntityType::DuplicateIgnore => {}
        }
    }

    pub(crate) fn record_deltas(&mut self, deltas: &[crate::CatalogDeltaEntry]) {
        for delta in deltas {
            self.record(delta.entity_type, &delta.entity_id);
        }
    }
}

pub(crate) struct SyncDiskContext<'a> {
    pub store: &'a LocalStore,
    pub library_root: &'a Path,
    pub fs_ops: &'a dyn FsOps,
    pub deferred_count: usize,
    pub warnings: Vec<String>,
}

async fn run_scan_step(
    session: &SyncSessionInner,
    reporter: &SyncReporter,
) -> Result<(ScanSummary, Vec<Uuid>, Vec<Uuid>), CoreError> {
    let store = session.store.clone();
    let root = session.library_root.clone();
    let fs_ops = session.fs_ops.clone();
    let rep = reporter.clone();
    tokio::task::spawn_blocking(move || {
        scan_library_internal_with_progress(&store, &root, fs_ops.as_ref(), Some(&rep))
    })
    .await
    .map_err(|e| CoreError::Io(std::io::Error::other(e.to_string())))?
}

fn resolve_sync_mode(
    session: &SyncSessionInner,
    override_mode: Option<SyncMode>,
) -> Result<SyncMode, CoreError> {
    match override_mode {
        Some(mode) => Ok(mode),
        None => session.store.get_sync_mode(),
    }
}

pub(super) async fn run_sync(
    session: &SyncSessionInner,
    opts: SyncRunOptions,
) -> Result<SyncSummary, CoreError> {
    let reporter = SyncReporter::new(opts.progress, opts.cancel);
    reporter.check_cancelled()?;
    let sync_mode = resolve_sync_mode(session, opts.sync_mode)?;

    match run_sync_interactive_with_reporter(session, sync_mode, &reporter).await? {
        SyncOutcome::Completed(summary) => Ok(summary),
        SyncOutcome::NeedsSeedReconcileConfirm(plan) => {
            let mut disk_ctx = session.disk_context();
            apply_seed_reconciliation_and_sync_with_reporter(
                session,
                sync_mode,
                plan,
                0,
                &mut disk_ctx,
                &reporter,
            )
            .await
        }
    }
}

pub(super) async fn run_sync_interactive(
    session: &SyncSessionInner,
    opts: SyncRunOptions,
) -> Result<SyncOutcome, CoreError> {
    let reporter = SyncReporter::new(opts.progress, opts.cancel);
    reporter.check_cancelled()?;
    let sync_mode = resolve_sync_mode(session, opts.sync_mode)?;
    run_sync_interactive_with_reporter(session, sync_mode, &reporter).await
}

pub(super) async fn apply_seed_reconciliation_and_sync(
    session: &SyncSessionInner,
    plan: SeedReconcilePlan,
    opts: SyncRunOptions,
) -> Result<SyncSummary, CoreError> {
    let reporter = SyncReporter::new(opts.progress, opts.cancel);
    reporter.check_cancelled()?;
    let sync_mode = resolve_sync_mode(session, opts.sync_mode)?;
    let mut disk_ctx = session.disk_context();
    let drained_fs_ops = drain_pending_fs_ops(&mut disk_ctx)?;
    apply_seed_reconciliation_and_sync_with_reporter(
        session,
        sync_mode,
        plan,
        drained_fs_ops,
        &mut disk_ctx,
        &reporter,
    )
    .await
}

async fn run_sync_interactive_with_reporter(
    session: &SyncSessionInner,
    sync_mode: SyncMode,
    reporter: &SyncReporter,
) -> Result<SyncOutcome, CoreError> {
    let mut disk_ctx = session.disk_context();

    // 0. Drain deferred sharing-violation operations before scanning new diffs.
    let drained_fs_ops = drain_pending_fs_ops(&mut disk_ctx)?;

    // Adopt any external edits to already-indexed disk files BEFORE pulling Catalog deltas so
    // disjoint remote fields cannot look like local tag deletions during scan comparison.
    let mut pre_pull_tracks_needing_tags = Vec::new();
    let mut pre_scan_summary = None;
    if !tracks_with_unscanned_disk_edits(&session.store, &session.library_root)?.is_empty() {
        let (pre_scan, pre_tracks, _) = run_scan_step(session, reporter).await?;
        disk_ctx.deferred_count += pre_scan.deferred_fs_ops;
        disk_ctx.warnings.extend(pre_scan.warnings.clone());
        pre_pull_tracks_needing_tags = pre_tracks;
        pre_scan_summary = Some(pre_scan);
    }

    reporter.check_cancelled()?;
    if let Some(plan) =
        plan_auto_seed_reconcile_if_needed(&disk_ctx, session.remote.as_ref(), reporter).await?
    {
        return Ok(SyncOutcome::NeedsSeedReconcileConfirm(plan));
    }

    let (scan, pushed_mutations, pulled_deltas, entity_counts) = run_standard_sync_phases(
        session,
        &mut disk_ctx,
        pre_scan_summary,
        pre_pull_tracks_needing_tags,
        reporter,
    )
    .await?;

    let summary = finish_sync_phases(
        session,
        &mut disk_ctx,
        sync_mode,
        SyncPhaseStats {
            scan,
            pushed_mutations,
            pulled_deltas,
            entity_counts,
            drained_fs_ops,
            seed_reconcile: None,
        },
        reporter,
    )
    .await?;
    Ok(SyncOutcome::Completed(summary))
}

async fn apply_seed_reconciliation_and_sync_with_reporter(
    session: &SyncSessionInner,
    sync_mode: SyncMode,
    plan: SeedReconcilePlan,
    drained_fs_ops: usize,
    disk_ctx: &mut SyncDiskContext<'_>,
    reporter: &SyncReporter,
) -> Result<SyncSummary, CoreError> {
    reporter.check_cancelled()?;
    let outcome = seed_reconcile::apply_seed_reconciliation_with_progress(
        disk_ctx.store,
        disk_ctx.library_root,
        disk_ctx.fs_ops,
        session.remote.as_ref(),
        plan,
        reporter,
    )
    .await?;
    disk_ctx.deferred_count += outcome.deferred_fs_ops;
    disk_ctx.warnings.extend(outcome.warnings.clone());
    let pulled_deltas = outcome.pulled_entries;

    finish_sync_phases(
        session,
        disk_ctx,
        sync_mode,
        SyncPhaseStats {
            scan: ScanSummary::default(),
            pushed_mutations: 0,
            pulled_deltas,
            entity_counts: SyncEntityCounts::default(),
            drained_fs_ops,
            seed_reconcile: Some(outcome),
        },
        reporter,
    )
    .await
}

struct SyncPhaseStats {
    scan: ScanSummary,
    pushed_mutations: usize,
    pulled_deltas: usize,
    entity_counts: SyncEntityCounts,
    drained_fs_ops: usize,
    seed_reconcile: Option<SeedReconcileOutcome>,
}

async fn finish_sync_phases(
    session: &SyncSessionInner,
    disk_ctx: &mut SyncDiskContext<'_>,
    sync_mode: SyncMode,
    stats: SyncPhaseStats,
    reporter: &SyncReporter,
) -> Result<SyncSummary, CoreError> {
    reporter.check_cancelled()?;
    // 5. Stage pending blobs to R2 (when enabled), download missing audio and Cover Art blobs
    //    via LAN P2P or R2 presigned fallback, verify hashes, place into Playlists, and ack.
    let phase5 = transfer_missing_blobs(disk_ctx, session, sync_mode, reporter).await?;

    reporter.phase_start(SyncPhase::CleaningUp, None, None, None);
    let _ = session.store.prune_resolved_conflicts(Utc::now())?;
    let _ = session.store.gc_local_cover_art(&session.library_root)?;
    let _ = session.store.purge_local_trash(
        &session.library_root,
        session.fs_ops.as_ref(),
        Utc::now(),
    )?;
    reporter.phase_done(SyncPhase::CleaningUp, 1, Some(1), 0, None);

    let last_pulled_seq = session.store.get_last_pulled_seq()?;
    Ok(SyncSummary {
        sync_mode,
        scan: stats.scan,
        pushed_mutations: stats.pushed_mutations,
        pulled_deltas: stats.pulled_deltas,
        tracks_synced: stats.entity_counts.tracks.len(),
        playlists_synced: stats.entity_counts.playlists.len(),
        tag_edits_synced: stats.entity_counts.tag_edits.len(),
        memberships_synced: stats.entity_counts.memberships.len(),
        last_pulled_seq,
        drained_fs_ops: stats.drained_fs_ops,
        deferred_fs_ops: disk_ctx.deferred_count,
        staged_blobs: phase5.staged_blobs,
        downloaded_tracks: phase5.downloaded_tracks,
        downloaded_cover_arts: phase5.downloaded_cover_arts,
        resumed_downloads: phase5.resumed_downloads,
        acked_blobs: phase5.acked_blobs,
        seed_reconcile: stats.seed_reconcile,
        warnings: std::mem::take(&mut disk_ctx.warnings),
    })
}

async fn plan_auto_seed_reconcile_if_needed(
    ctx: &SyncDiskContext<'_>,
    remote: &dyn CatalogRemote,
    reporter: &SyncReporter,
) -> Result<Option<SeedReconcilePlan>, CoreError> {
    let should_check = ctx.store.get_last_pulled_seq()? == 0
        && ctx.store.pending_outbox()?.is_empty()
        && ctx.store.list_local_files()?.is_empty()
        && seed_reconcile::library_has_audio_files(ctx.library_root)?;
    if !should_check {
        return Ok(None);
    }

    reporter.check_cancelled()?;
    reporter.phase_start(
        SyncPhase::PlanningSeed,
        None,
        None,
        Some("Fetching Catalog snapshot…".to_string()),
    );
    let snapshot = remote.fetch_catalog_snapshot().await?;
    if snapshot.current_seq <= 0 {
        reporter.phase_done(SyncPhase::PlanningSeed, 0, Some(0), 0, None);
        return Ok(None);
    }

    let root = ctx.library_root.to_path_buf();
    let rep = reporter.clone();
    let plan = tokio::task::spawn_blocking(move || {
        seed_reconcile::build_plan_from_snapshot_with_progress(&root, snapshot, Some(&rep))
    })
    .await
    .map_err(|e| CoreError::Io(std::io::Error::other(e.to_string())))??;
    if plan.summary.matched_tracks == 0 && plan.summary.tombstoned_files == 0 {
        return Ok(None);
    }
    Ok(Some(plan))
}

async fn run_standard_sync_phases(
    session: &SyncSessionInner,
    ctx: &mut SyncDiskContext<'_>,
    pre_scan_summary: Option<ScanSummary>,
    pre_pull_tracks_needing_tags: Vec<Uuid>,
    reporter: &SyncReporter,
) -> Result<(ScanSummary, usize, usize, SyncEntityCounts), CoreError> {
    let remote = session.remote.as_ref();
    let mut entity_counts = SyncEntityCounts::default();
    // 1. Pull Catalog deltas before scanning newly added files so they match Catalog identities,
    //    deferring disk writes for entities with pending local outbox edits until after push.
    reporter.check_cancelled()?;
    reporter.phase_start(
        SyncPhase::PullingCatalog,
        None,
        None,
        Some("Fetching Catalog deltas…".to_string()),
    );
    let initial_deltas = pull_deltas(ctx.store, remote).await?;
    let mut pulled_deltas = initial_deltas.len();
    entity_counts.record_deltas(&initial_deltas);
    let (pending_tracks, pending_playlists) = pending_outbox_entity_sets(ctx.store)?;
    let (deferred_tracks, deferred_playlists) = materialize_pulled_deltas_filtering(
        ctx,
        &initial_deltas,
        &pending_tracks,
        &pending_playlists,
    )?;
    reporter.phase_done(
        SyncPhase::PullingCatalog,
        initial_deltas.len(),
        Some(initial_deltas.len()),
        0,
        None,
    );

    // 2. Scan <Library Root>/<Playlist>/<Track> and enqueue pending mutations.
    reporter.check_cancelled()?;
    let (mut scan, mut tracks_needing_catalog_tags, _) = run_scan_step(session, reporter).await?;
    if let Some(pre) = pre_scan_summary {
        scan.hashed_files += pre.hashed_files;
        scan.enqueued_mutations += pre.enqueued_mutations;
        scan.adopted_tag_edits += pre.adopted_tag_edits;
        scan.sanitized_renames += pre.sanitized_renames;
    }
    tracks_needing_catalog_tags.extend(pre_pull_tracks_needing_tags);
    ctx.deferred_count += scan.deferred_fs_ops;
    ctx.warnings.extend(scan.warnings.clone());

    // 3. Reconcile offline-scanned outbox Tracks against pulled Catalog identities.
    reporter.check_cancelled()?;
    let pending_before_reconcile = ctx.store.pending_outbox()?.len();
    reporter.phase_start(
        SyncPhase::ReconcilingCatalog,
        Some(pending_before_reconcile),
        None,
        None,
    );
    let reconciled_tracks = reconcile_outbox_with_catalog(ctx)?;

    let (pending_tracks_after_merge, _) = pending_outbox_entity_sets(ctx.store)?;
    for track_id in &tracks_needing_catalog_tags {
        if !pending_tracks_after_merge.contains(track_id) {
            materialize_track_tags_on_disk(ctx, *track_id)?;
        }
    }
    reporter.phase_done(
        SyncPhase::ReconcilingCatalog,
        reconciled_tracks.len(),
        Some(pending_before_reconcile),
        0,
        None,
    );

    // 4. Push pending sync_outbox batches, retiring only mutations confirmed in `applied`,
    //    and auto-disambiguating `409 case_collision` responses with ` (2)`.
    reporter.check_cancelled()?;
    let (pushed_mutations, collision_pulled_deltas) =
        push_outbox_batches_with_progress(ctx, remote, reporter, &mut entity_counts).await?;
    pulled_deltas += collision_pulled_deltas;

    if pushed_mutations > 0 {
        let post_push = pull_deltas(ctx.store, remote).await?;
        pulled_deltas += post_push.len();
        entity_counts.record_deltas(&post_push);
        materialize_pulled_deltas(ctx, &post_push)?;
    }

    // Converge tracks/playlists deferred across initial pull/push or remapped during Phase 3 merge.
    if !deferred_playlists.is_empty() {
        let playlists = ctx.store.list_playlists()?;
        for playlist_id in deferred_playlists {
            if let Some(p) = playlists.iter().find(|p| p.playlist_id == playlist_id) {
                align_local_playlist_dir(ctx, p)?;
            }
        }
    }
    let mut final_tracks: HashSet<Uuid> = deferred_tracks.into_iter().collect();
    final_tracks.extend(reconciled_tracks);
    final_tracks.extend(tracks_needing_catalog_tags);
    for track_id in final_tracks {
        align_local_track_filenames(ctx, track_id)?;
        materialize_track_tags_on_disk(ctx, track_id)?;
    }

    Ok((scan, pushed_mutations, pulled_deltas, entity_counts))
}

pub(crate) struct LoadedSyncIdentity {
    pub device_id: Uuid,
    pub server_url: String,
    pub library_root: PathBuf,
    pub token: String,
}

pub(crate) fn load_sync_identity(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
) -> Result<LoadedSyncIdentity, CoreError> {
    let device_id = store.get_device_id()?.ok_or(CoreError::NotInitialized)?;
    let raw_server_url = store.get_server_url()?.ok_or(CoreError::NotInitialized)?;
    let server_url = raw_server_url.trim_end_matches('/').to_string();
    if server_url.is_empty() {
        return Err(CoreError::NotInitialized);
    }
    let library_root = store.get_library_root()?.ok_or(CoreError::NotInitialized)?;
    if library_root.as_os_str().is_empty() {
        return Err(CoreError::NotInitialized);
    }
    let token = credentials
        .load_token(device_id)?
        .ok_or(CoreError::NotInitialized)?;
    Ok(LoadedSyncIdentity {
        device_id,
        server_url,
        library_root,
        token,
    })
}
