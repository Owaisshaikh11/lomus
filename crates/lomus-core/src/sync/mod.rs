//! Five-phase Library sync orchestrator: pending op recovery, pull, scan, reconcile, push, and blob transfer.

mod conflicts;
mod fs_align;
mod pull;
mod push;
mod reconcile;

pub use conflicts::resolve_conflict;
pub(crate) use fs_align::materialize_track_tags_on_disk;
pub use push::{update_canonical_filename, update_track_tags};

use crate::blob_transfer::{BlobTransferContext, transfer_missing_blobs};
use crate::credentials::CredentialStore;
use crate::domain::{PendingFsOpPayload, ScanSummary, SyncMode};
use crate::error::CoreError;
use crate::fs_ops::{FsOps, RealFsOps};
use crate::p2p::{DeviceDiscovery, MdnsDeviceDiscovery, generate_tls_identity};
use crate::protocol::{ApiErrorBody, InitDeviceRequest, InitDeviceResponse};
use crate::scanner::scan_library_internal;
use crate::store::LocalStore;
use chrono::Utc;
use fs_align::{align_local_playlist_dir, align_local_track_filenames, drain_pending_fs_ops};
use pull::{
    materialize_pulled_deltas, materialize_pulled_deltas_filtering, pending_outbox_entity_sets,
    pull_deltas, tracks_with_unscanned_disk_edits,
};
use push::push_outbox_batches;
use reconcile::reconcile_outbox_with_catalog;
use reqwest::StatusCode;
use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;
use uuid::Uuid;

/// Arguments for initializing a **Device** via `POST /devices/init`.
pub struct InitOptions<'a> {
    pub server_url: &'a str,
    pub name: &'a str,
    pub platform: &'a str,
    pub bootstrap_secret: &'a str,
    pub library_root: &'a Path,
}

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
        let shift = retry_index.min(10) as u32;
        let scaled = self
            .initial_backoff
            .saturating_mul(1u32.checked_shl(shift).unwrap_or(u32::MAX));
        scaled.min(self.max_backoff)
    }
}

/// Optional OS/network edge adapters for [`sync_device_with_options`].
pub struct SyncOptions<'a> {
    pub fs_ops: &'a dyn FsOps,
    pub discovery: &'a dyn DeviceDiscovery,
    pub discovery_timeout: Duration,
    /// Optional per-run **Sync Mode** override; `None` uses the persisted value from SQLite `local_state`.
    pub sync_mode: Option<SyncMode>,
    pub retry_policy: TransferRetryPolicy,
}

impl Default for SyncOptions<'static> {
    fn default() -> Self {
        static DEFAULT_FS: RealFsOps = RealFsOps;
        static DEFAULT_MDNS: MdnsDeviceDiscovery = MdnsDeviceDiscovery;
        Self {
            fs_ops: &DEFAULT_FS,
            discovery: &DEFAULT_MDNS,
            discovery_timeout: Duration::from_millis(500),
            sync_mode: None,
            retry_policy: TransferRetryPolicy::default(),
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
    pub warnings: Vec<String>,
}

pub(crate) struct SyncDiskContext<'a> {
    pub store: &'a LocalStore,
    pub library_root: &'a Path,
    pub fs_ops: &'a dyn FsOps,
    pub deferred_count: usize,
    pub warnings: Vec<String>,
}

impl SyncDiskContext<'_> {
    pub(crate) fn defer_op(
        &mut self,
        payload: &PendingFsOpPayload,
        attempts: i64,
        error: &str,
        warning: String,
    ) -> Result<(), CoreError> {
        self.store.enqueue_pending_fs_op(payload, attempts, error)?;
        self.note_deferred(warning);
        Ok(())
    }

    pub(crate) fn record_retry_deferred(
        &mut self,
        op_id: i64,
        attempts: i64,
        error: &str,
        warning: String,
    ) -> Result<(), CoreError> {
        self.store
            .record_pending_fs_op_error(op_id, attempts, error)?;
        self.note_deferred(warning);
        Ok(())
    }

    pub(crate) fn note_deferred(&mut self, warning: String) {
        self.deferred_count += 1;
        self.warnings.push(warning);
    }
}

/// Registers a **Device** with `lomus-server` and persists credentials + registration locally.
pub async fn init_device(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
    opts: InitOptions<'_>,
) -> Result<InitDeviceResponse, CoreError> {
    let base_url = opts.server_url.trim_end_matches('/');
    let tls_identity = generate_tls_identity(opts.name)?;
    let client = reqwest::Client::new();
    let resp = client
        .post(format!("{base_url}/devices/init"))
        .json(&InitDeviceRequest {
            name: opts.name.to_string(),
            platform: opts.platform.to_string(),
            bootstrap_secret: opts.bootstrap_secret.to_string(),
            tls_fingerprint: Some(tls_identity.fingerprint.clone()),
        })
        .send()
        .await?;

    let status = resp.status();
    if !status.is_success() {
        return Err(parse_http_error(
            status,
            resp.text().await.unwrap_or_default(),
        ));
    }

    let body: InitDeviceResponse = resp.json().await?;
    credentials.save_token(body.device_id, &body.bearer_token)?;
    credentials.save_tls_identity(body.device_id, &tls_identity)?;
    store.set_device_registration(body.device_id, base_url, opts.library_root)?;

    Ok(body)
}

/// Pulls monotonic `catalog_seq` deltas, scans local audio files, pushes `sync_outbox`,
/// and executes Phase 5 resumable LAN P2P blob transfers.
pub async fn sync_device(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
) -> Result<SyncSummary, CoreError> {
    sync_device_with_options(store, credentials, SyncOptions::default()).await
}

/// Runs [`sync_device`] using a caller-supplied [`FsOps`] OS-edge adapter.
pub async fn sync_device_with_fs(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
    fs_ops: &dyn FsOps,
) -> Result<SyncSummary, CoreError> {
    let defaults = SyncOptions::default();
    sync_device_with_options(
        store,
        credentials,
        SyncOptions {
            fs_ops,
            discovery: defaults.discovery,
            discovery_timeout: defaults.discovery_timeout,
            sync_mode: defaults.sync_mode,
            retry_policy: defaults.retry_policy,
        },
    )
    .await
}

/// Runs [`sync_device`] with custom [`SyncOptions`] (filesystem and device-discovery adapters).
pub async fn sync_device_with_options(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
    opts: SyncOptions<'_>,
) -> Result<SyncSummary, CoreError> {
    let device_id = store.get_device_id()?.ok_or(CoreError::NotInitialized)?;
    let server_url = store.get_server_url()?.ok_or(CoreError::NotInitialized)?;
    let library_root = store.get_library_root()?.ok_or(CoreError::NotInitialized)?;
    let token = credentials
        .load_token(device_id)?
        .ok_or(CoreError::NotInitialized)?;
    let sync_mode = match opts.sync_mode {
        Some(mode) => mode,
        None => store.get_sync_mode()?,
    };

    let mut ctx = SyncDiskContext {
        store,
        library_root: &library_root,
        fs_ops: opts.fs_ops,
        deferred_count: 0,
        warnings: Vec::new(),
    };

    // 0. Drain deferred sharing-violation operations before scanning new diffs.
    let drained_fs_ops = drain_pending_fs_ops(&mut ctx)?;

    // Adopt any external edits to already-indexed disk files BEFORE pulling Catalog deltas so
    // disjoint remote fields cannot look like local tag deletions during scan comparison.
    let mut pre_pull_tracks_needing_tags = Vec::new();
    let mut pre_scan_summary = None;
    if !tracks_with_unscanned_disk_edits(store, &library_root)?.is_empty() {
        let (pre_scan, pre_tracks, _) = scan_library_internal(store, &library_root, opts.fs_ops)?;
        ctx.deferred_count += pre_scan.deferred_fs_ops;
        ctx.warnings.extend(pre_scan.warnings.clone());
        pre_pull_tracks_needing_tags = pre_tracks;
        pre_scan_summary = Some(pre_scan);
    }

    let client = reqwest::Client::new();

    // 1. Pull Catalog deltas before scanning newly added files so they match Catalog identities,
    //    deferring disk writes for entities with pending local outbox edits until after push.
    let initial_deltas = pull_deltas(store, &client, &server_url, &token).await?;
    let mut pulled_deltas = initial_deltas.len();
    let (pending_tracks, pending_playlists) = pending_outbox_entity_sets(store)?;
    let (deferred_tracks, deferred_playlists) = materialize_pulled_deltas_filtering(
        &mut ctx,
        &initial_deltas,
        &pending_tracks,
        &pending_playlists,
    )?;

    // 2. Scan <Library Root>/<Playlist>/<Track> and enqueue pending mutations.
    let (mut scan, mut tracks_needing_catalog_tags, _) =
        scan_library_internal(store, &library_root, opts.fs_ops)?;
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
    let reconciled_tracks = reconcile_outbox_with_catalog(&mut ctx)?;

    let (pending_tracks_after_merge, _) = pending_outbox_entity_sets(store)?;
    for track_id in &tracks_needing_catalog_tags {
        if !pending_tracks_after_merge.contains(track_id) {
            materialize_track_tags_on_disk(&mut ctx, *track_id)?;
        }
    }

    // 4. Push pending sync_outbox batches, retiring only mutations confirmed in `applied`,
    //    and auto-disambiguating `409 case_collision` responses with ` (2)`.
    let (pushed_mutations, collision_pulled_deltas) =
        push_outbox_batches(&mut ctx, &client, &server_url, &token).await?;
    pulled_deltas += collision_pulled_deltas;

    if pushed_mutations > 0 {
        let post_push = pull_deltas(store, &client, &server_url, &token).await?;
        pulled_deltas += post_push.len();
        materialize_pulled_deltas(&mut ctx, &post_push)?;
    }

    // Converge tracks/playlists deferred across initial pull/push or remapped during Phase 3 merge.
    if !deferred_playlists.is_empty() {
        let playlists = store.list_playlists()?;
        for playlist_id in deferred_playlists {
            if let Some(p) = playlists.iter().find(|p| p.playlist_id == playlist_id) {
                align_local_playlist_dir(&mut ctx, p)?;
            }
        }
    }
    let mut final_tracks: HashSet<Uuid> = deferred_tracks.into_iter().collect();
    final_tracks.extend(reconciled_tracks);
    final_tracks.extend(tracks_needing_catalog_tags);
    for track_id in final_tracks {
        align_local_track_filenames(&mut ctx, track_id)?;
        materialize_track_tags_on_disk(&mut ctx, track_id)?;
    }

    // 5. Stage pending blobs to R2 (when enabled), download missing audio and Cover Art blobs
    //    via LAN P2P or R2 presigned fallback, verify hashes, place into Playlists, and ack.
    let phase5 = transfer_missing_blobs(
        &mut ctx,
        &BlobTransferContext {
            client: &client,
            credentials,
            device_id,
            server_url: &server_url,
            token: &token,
            discovery: opts.discovery,
            discovery_timeout: opts.discovery_timeout,
            sync_mode,
            retry_policy: opts.retry_policy,
        },
    )
    .await?;

    let _ = store.prune_resolved_conflicts(Utc::now())?;
    let _ = store.gc_local_cover_art(&library_root)?;
    let _ = store.purge_local_trash(&library_root, opts.fs_ops, Utc::now())?;

    let last_pulled_seq = store.get_last_pulled_seq()?;
    Ok(SyncSummary {
        sync_mode,
        scan,
        pushed_mutations,
        pulled_deltas,
        last_pulled_seq,
        drained_fs_ops,
        deferred_fs_ops: ctx.deferred_count,
        staged_blobs: phase5.staged_blobs,
        downloaded_tracks: phase5.downloaded_tracks,
        downloaded_cover_arts: phase5.downloaded_cover_arts,
        resumed_downloads: phase5.resumed_downloads,
        acked_blobs: phase5.acked_blobs,
        warnings: ctx.warnings,
    })
}

pub(crate) fn parse_http_error(status: StatusCode, body: String) -> CoreError {
    if status == StatusCode::CONFLICT {
        if let Ok(parsed) = serde_json::from_str::<ApiErrorBody>(&body) {
            return CoreError::Conflict(format!("{}: {}", parsed.code, parsed.message));
        }
        return CoreError::Conflict(body);
    }
    CoreError::ServerError {
        status: status.as_u16(),
        body,
    }
}
