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

pub use conflicts::resolve_conflict;
pub use devices::{
    InitOptions, PairOptions, build_pairing_uri, init_device, list_devices, mint_pairing_code,
    pair_device, revoke_device, rotate_tls_identity,
};
pub(crate) use fs_align::materialize_track_tags_on_disk;
pub use hygiene::{
    consolidate_duplicates, ignore_duplicate_pair, remove_duplicate_ignore, restore_trashed_track,
};
pub use library::{batch_update_tracks, create_playlist, rename_playlist, tombstone_playlist};
pub(crate) use progress::SyncReporter;
pub use progress::{SyncCancelToken, SyncObserver, SyncPhase, SyncProgressEvent};
pub use push::{update_canonical_filename, update_track_tags};
pub use seed_reconcile::{
    SeedReconcileOutcome, SeedReconcilePlan, SeedReconcileSummary, apply_seed_reconciliation,
    plan_seed_reconciliation, reconcile_seed_library,
};
pub use session::{SessionAdapters, SyncRunOptions, SyncSession};

use crate::blob_transfer::{BlobTransferContext, transfer_missing_blobs};
use crate::credentials::CredentialStore;
use crate::domain::{ScanSummary, SyncMode};
use crate::error::CoreError;
use crate::fs_ops::{FsOps, RealFsOps};
use crate::p2p::{DeviceDiscovery, MdnsDeviceDiscovery};
use crate::remote::{CatalogRemote, HttpCatalogRemote};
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
use std::sync::Arc;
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

/// Optional OS/network edge adapters and per-run options for [`sync_device_with_options`].
pub struct SyncOptions<'a> {
    pub remote: Option<&'a dyn CatalogRemote>,
    pub fs_ops: &'a dyn FsOps,
    pub discovery: &'a dyn DeviceDiscovery,
    pub discovery_timeout: Duration,
    /// Optional per-run **Sync Mode** override; `None` uses the persisted value from SQLite `local_state`.
    pub sync_mode: Option<SyncMode>,
    pub retry_policy: TransferRetryPolicy,
    pub reconcile_confirm: Option<&'a (dyn Fn(&SeedReconcileSummary) -> bool + Send + Sync)>,
}

impl Default for SyncOptions<'static> {
    fn default() -> Self {
        static DEFAULT_FS: RealFsOps = RealFsOps;
        static DEFAULT_MDNS: MdnsDeviceDiscovery = MdnsDeviceDiscovery;
        Self {
            remote: None,
            fs_ops: &DEFAULT_FS,
            discovery: &DEFAULT_MDNS,
            discovery_timeout: Duration::from_millis(500),
            sync_mode: None,
            retry_policy: TransferRetryPolicy::default(),
            reconcile_confirm: None,
        }
    }
}

/// Summary returned by [`sync_device`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SyncSummary {
    pub sync_mode: SyncMode,
    pub scan: ScanSummary,
    pub pushed_mutations: usize,
    pub pulled_deltas: usize,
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

pub(crate) struct SyncDiskContext<'a> {
    pub store: &'a LocalStore,
    pub library_root: &'a Path,
    pub fs_ops: &'a dyn FsOps,
    pub deferred_count: usize,
    pub warnings: Vec<String>,
}

pub(crate) struct SyncContext<'a> {
    pub store: &'a LocalStore,
    pub credentials: &'a dyn CredentialStore,
    pub device_id: Uuid,
    pub library_root: &'a Path,
    pub remote: &'a dyn CatalogRemote,
    pub r2_http: &'a reqwest::Client,
    pub fs_ops: &'a dyn FsOps,
    pub fs_ops_arc: Option<Arc<dyn FsOps>>,
    pub discovery: &'a dyn DeviceDiscovery,
    pub discovery_arc: Option<Arc<dyn DeviceDiscovery>>,
    pub discovery_timeout: Duration,
    pub retry_policy: TransferRetryPolicy,
}

impl<'a> SyncContext<'a> {
    pub(crate) fn from_loaded(
        store: &'a LocalStore,
        credentials: &'a dyn CredentialStore,
        loaded: &'a LoadedSyncRemote,
        fs_ops: &'a dyn FsOps,
    ) -> Self {
        static DEFAULT_MDNS: MdnsDeviceDiscovery = MdnsDeviceDiscovery;
        Self {
            store,
            credentials,
            device_id: loaded.device_id,
            library_root: &loaded.library_root,
            remote: &loaded.remote,
            r2_http: loaded.remote.http_client(),
            fs_ops,
            fs_ops_arc: None,
            discovery: &DEFAULT_MDNS,
            discovery_arc: None,
            discovery_timeout: Duration::from_millis(500),
            retry_policy: TransferRetryPolicy::default(),
        }
    }

    pub(crate) fn disk_context(&self) -> SyncDiskContext<'a> {
        SyncDiskContext {
            store: self.store,
            library_root: self.library_root,
            fs_ops: self.fs_ops,
            deferred_count: 0,
            warnings: Vec::new(),
        }
    }
}

/// Pulls monotonic `catalog_seq` deltas, scans local audio files, pushes `sync_outbox`,
/// and executes Phase 5 resumable LAN P2P blob transfers.
pub async fn sync_device(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
) -> Result<SyncSummary, CoreError> {
    sync_device_with_options(store, credentials, SyncOptions::default()).await
}

/// Runs [`sync_device`] with custom [`SyncOptions`] (adapters, sync mode, and seed-reconciliation hook).
pub async fn sync_device_with_options(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
    opts: SyncOptions<'_>,
) -> Result<SyncSummary, CoreError> {
    let run_opts = SyncRunOptions {
        sync_mode: opts.sync_mode,
        reconcile_confirm: opts.reconcile_confirm,
        progress: None,
        cancel: None,
    };

    if let Some(custom_remote) = opts.remote {
        let identity = load_sync_identity(store, credentials)?;
        let fallback_http = reqwest::Client::new();
        let ctx = SyncContext {
            store,
            credentials,
            device_id: identity.device_id,
            library_root: &identity.library_root,
            remote: custom_remote,
            r2_http: &fallback_http,
            fs_ops: opts.fs_ops,
            fs_ops_arc: None,
            discovery: opts.discovery,
            discovery_arc: None,
            discovery_timeout: opts.discovery_timeout,
            retry_policy: opts.retry_policy,
        };
        return run_sync_with_context(&ctx, run_opts).await;
    }

    let loaded = load_sync_remote(store, credentials)?;
    let ctx = SyncContext {
        store,
        credentials,
        device_id: loaded.device_id,
        library_root: &loaded.library_root,
        remote: &loaded.remote,
        r2_http: loaded.remote.http_client(),
        fs_ops: opts.fs_ops,
        fs_ops_arc: None,
        discovery: opts.discovery,
        discovery_arc: None,
        discovery_timeout: opts.discovery_timeout,
        retry_policy: opts.retry_policy,
    };
    run_sync_with_context(&ctx, run_opts).await
}

async fn run_scan_step(
    ctx: &SyncContext<'_>,
    reporter: &SyncReporter,
) -> Result<(ScanSummary, Vec<Uuid>, Vec<Uuid>), CoreError> {
    if let Some(fs_ops_arc) = ctx.fs_ops_arc.clone() {
        let store = ctx.store.clone();
        let root = ctx.library_root.to_path_buf();
        let rep = reporter.clone();
        return tokio::task::spawn_blocking(move || {
            scan_library_internal_with_progress(&store, &root, fs_ops_arc.as_ref(), Some(&rep))
        })
        .await
        .map_err(|e| CoreError::Io(std::io::Error::other(e.to_string())))?;
    }
    scan_library_internal_with_progress(ctx.store, ctx.library_root, ctx.fs_ops, Some(reporter))
}

pub(super) async fn run_sync_with_context(
    ctx: &SyncContext<'_>,
    opts: SyncRunOptions<'_>,
) -> Result<SyncSummary, CoreError> {
    let reporter = SyncReporter::new(opts.progress, opts.cancel);
    reporter.check_cancelled()?;

    let sync_mode = match opts.sync_mode {
        Some(mode) => mode,
        None => ctx.store.get_sync_mode()?,
    };

    let mut disk_ctx = ctx.disk_context();

    // 0. Drain deferred sharing-violation operations before scanning new diffs.
    let drained_fs_ops = drain_pending_fs_ops(&mut disk_ctx)?;

    // Adopt any external edits to already-indexed disk files BEFORE pulling Catalog deltas so
    // disjoint remote fields cannot look like local tag deletions during scan comparison.
    let mut pre_pull_tracks_needing_tags = Vec::new();
    let mut pre_scan_summary = None;
    if !tracks_with_unscanned_disk_edits(ctx.store, ctx.library_root)?.is_empty() {
        let (pre_scan, pre_tracks, _) = run_scan_step(ctx, &reporter).await?;
        disk_ctx.deferred_count += pre_scan.deferred_fs_ops;
        disk_ctx.warnings.extend(pre_scan.warnings.clone());
        pre_pull_tracks_needing_tags = pre_tracks;
        pre_scan_summary = Some(pre_scan);
    }

    reporter.check_cancelled()?;
    let (scan, pushed_mutations, pulled_deltas, seed_reconcile) = if let Some(outcome) =
        maybe_auto_seed_reconcile(&mut disk_ctx, ctx.remote, opts.reconcile_confirm, &reporter)
            .await?
    {
        let pulled = outcome.pulled_entries;
        (ScanSummary::default(), 0, pulled, Some(outcome))
    } else {
        let (scan, pushed, pulled) = run_standard_sync_phases(
            ctx,
            &mut disk_ctx,
            ctx.remote,
            pre_scan_summary,
            pre_pull_tracks_needing_tags,
            &reporter,
        )
        .await?;
        (scan, pushed, pulled, None)
    };

    reporter.check_cancelled()?;
    // 5. Stage pending blobs to R2 (when enabled), download missing audio and Cover Art blobs
    //    via LAN P2P or R2 presigned fallback, verify hashes, place into Playlists, and ack.
    let phase5 = transfer_missing_blobs(
        &mut disk_ctx,
        &BlobTransferContext {
            remote: ctx.remote,
            r2_http: ctx.r2_http,
            credentials: ctx.credentials,
            device_id: ctx.device_id,
            discovery: ctx.discovery,
            discovery_arc: ctx.discovery_arc.clone(),
            discovery_timeout: ctx.discovery_timeout,
            sync_mode,
            retry_policy: ctx.retry_policy,
            progress: &reporter,
        },
    )
    .await?;

    reporter.phase_start(SyncPhase::CleaningUp, None, None, None);
    let _ = ctx.store.prune_resolved_conflicts(Utc::now())?;
    let _ = ctx.store.gc_local_cover_art(ctx.library_root)?;
    let _ = ctx
        .store
        .purge_local_trash(ctx.library_root, ctx.fs_ops, Utc::now())?;
    reporter.phase_done(SyncPhase::CleaningUp, 1, Some(1), 0, None);

    let last_pulled_seq = ctx.store.get_last_pulled_seq()?;
    Ok(SyncSummary {
        sync_mode,
        scan,
        pushed_mutations,
        pulled_deltas,
        last_pulled_seq,
        drained_fs_ops,
        deferred_fs_ops: disk_ctx.deferred_count,
        staged_blobs: phase5.staged_blobs,
        downloaded_tracks: phase5.downloaded_tracks,
        downloaded_cover_arts: phase5.downloaded_cover_arts,
        resumed_downloads: phase5.resumed_downloads,
        acked_blobs: phase5.acked_blobs,
        seed_reconcile,
        warnings: disk_ctx.warnings,
    })
}

async fn maybe_auto_seed_reconcile(
    ctx: &mut SyncDiskContext<'_>,
    remote: &dyn CatalogRemote,
    reconcile_confirm: Option<&(dyn Fn(&SeedReconcileSummary) -> bool + Send + Sync)>,
    reporter: &SyncReporter,
) -> Result<Option<SeedReconcileOutcome>, CoreError> {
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
    let confirmed = reconcile_confirm.is_none_or(|cb| cb(&plan.summary));
    if !confirmed {
        return Err(CoreError::ReconcileAborted);
    }

    let outcome = seed_reconcile::apply_seed_reconciliation_with_progress(
        ctx.store,
        ctx.library_root,
        ctx.fs_ops,
        remote,
        plan,
        reporter,
    )
    .await?;
    ctx.deferred_count += outcome.deferred_fs_ops;
    ctx.warnings.extend(outcome.warnings.clone());
    Ok(Some(outcome))
}

async fn run_standard_sync_phases(
    sync_ctx: &SyncContext<'_>,
    ctx: &mut SyncDiskContext<'_>,
    remote: &dyn CatalogRemote,
    pre_scan_summary: Option<ScanSummary>,
    pre_pull_tracks_needing_tags: Vec<Uuid>,
    reporter: &SyncReporter,
) -> Result<(ScanSummary, usize, usize), CoreError> {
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
    let (mut scan, mut tracks_needing_catalog_tags, _) = run_scan_step(sync_ctx, reporter).await?;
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
        push_outbox_batches_with_progress(ctx, remote, reporter).await?;
    pulled_deltas += collision_pulled_deltas;

    if pushed_mutations > 0 {
        let post_push = pull_deltas(ctx.store, remote).await?;
        pulled_deltas += post_push.len();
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

    Ok((scan, pushed_mutations, pulled_deltas))
}

pub(crate) struct LoadedSyncIdentity {
    pub device_id: Uuid,
    pub server_url: String,
    pub library_root: PathBuf,
    pub token: String,
}

pub(crate) struct LoadedSyncRemote {
    pub device_id: Uuid,
    pub library_root: PathBuf,
    pub remote: HttpCatalogRemote,
}

pub(crate) fn load_auth_remote(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
) -> Result<(Uuid, HttpCatalogRemote), CoreError> {
    let device_id = store.get_device_id()?.ok_or(CoreError::NotInitialized)?;
    let server_url = store.get_server_url()?.ok_or(CoreError::NotInitialized)?;
    let token = credentials
        .load_token(device_id)?
        .ok_or(CoreError::NotInitialized)?;
    Ok((device_id, HttpCatalogRemote::new(server_url, token)))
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

pub(crate) fn load_sync_remote(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
) -> Result<LoadedSyncRemote, CoreError> {
    let identity = load_sync_identity(store, credentials)?;
    Ok(LoadedSyncRemote {
        device_id: identity.device_id,
        library_root: identity.library_root,
        remote: HttpCatalogRemote::new(identity.server_url, identity.token),
    })
}
