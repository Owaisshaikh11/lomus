use crate::audio::{
    CoverArtData, EMBEDDED_TAG_FIELDS, EmbeddedTags, inspect_audio_file,
    write_tags_to_temp_and_verify_with_fs,
};
use crate::blob_transfer::{BlobTransferContext, transfer_missing_blobs};
use crate::credentials::CredentialStore;
use crate::domain::{
    CatalogEntityType, ConflictResolution, CoverArtBlob, DivergenceWinner, MutationOp, PendingFsOp,
    PendingFsOpPayload, Playlist, PlaylistMembership, ScanSummary, SyncConflict, SyncMode, Track,
    TrackTag, truncate_utc_micros, validate_track_tag_field,
};
use crate::error::CoreError;
use crate::fs_ops::{
    FsOps, RealFsOps, can_rename_target, rename_path_with_retry, retry_on_sharing_violation,
};
use crate::p2p::{DeviceDiscovery, MdnsDeviceDiscovery, generate_tls_identity};
use crate::protocol::{
    ApiErrorBody, CatalogDeltaEntry, CatalogDeltasResponse, CatalogMutationsRequest,
    CatalogMutationsResponse, CollisionErrorDetails, InitDeviceRequest, InitDeviceResponse,
    MutationItem, ResolveConflictRequest, ResolveConflictResponse,
};
use crate::sanitize::{
    disambiguate_canonical_filename, disambiguate_playlist_name, sanitize_canonical_filename,
};
use crate::scanner::{
    DivergenceCandidate, build_initial_divergence_conflict, coalesce_track_tag_outbox,
    enqueue_outbox, normalize_divergence_value, resolve_initial_divergence_winner,
    scan_library_internal, update_local_files_for_dir_rename,
};
use crate::store::{
    LocalStore, enqueue_pending_fs_op_tx, upsert_local_cover_art, upsert_local_sync_conflict,
};
use chrono::{DateTime, Utc};
use reqwest::StatusCode;
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};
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

enum SingleFileTagOutcome {
    Applied,
    Deferred { attempts: i64, error: String },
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

/// Updates embedded tags and/or **Catalog**-only fields (`rating`, `notes`) for a **Track**.
///
/// Embedded tag changes are written atomically via `<Library Root>/.lomus/tmp/` with stream-hash
/// verification and sharing-violation deferral; `rating` and `notes` never mutate audio files.
pub fn update_track_tags(
    store: &LocalStore,
    track_id: Uuid,
    updates: &[(&str, Option<&str>)],
    cover_art: Option<&CoverArtData>,
    fs_ops: &dyn FsOps,
) -> Result<Vec<String>, CoreError> {
    let device_id = store.get_device_id()?.ok_or(CoreError::NotInitialized)?;
    let library_root = store.get_library_root()?.ok_or(CoreError::NotInitialized)?;

    for &(field, value) in updates {
        validate_track_tag_field(field, value).map_err(CoreError::InvalidTagField)?;
    }

    let now = truncate_utc_micros(Utc::now());
    let mut embedded_touched = cover_art.is_some();

    if let Some(art) = cover_art {
        store.cache_cover_art(&library_root, art)?;
    }

    store.with_tx(|conn| {
        if let Some(art) = cover_art {
            let exists: Option<String> = conn
                .query_row(
                    "SELECT art_hash FROM cover_art_blobs WHERE art_hash = ?1",
                    params![art.art_hash],
                    |row| row.get(0),
                )
                .optional()?;
            let blob = CoverArtBlob {
                art_hash: art.art_hash.clone(),
                mime_type: art.mime_type.clone(),
                byte_size: art.bytes.len() as i64,
                r2_key: None,
                created_at: now,
            };
            if exists.is_none() {
                upsert_local_cover_art(conn, &blob)?;
            }
            let pending_art: Option<i64> = conn
                .query_row(
                    "SELECT outbox_id FROM sync_outbox
                     WHERE entity_type = 'cover_art' AND entity_id = ?1",
                    params![art.art_hash],
                    |row| row.get(0),
                )
                .optional()?;
            if pending_art.is_none() {
                enqueue_outbox(
                    conn,
                    CatalogEntityType::CoverArt,
                    &art.art_hash,
                    MutationOp::Upsert,
                    0,
                    serde_json::to_value(&blob)?,
                    now,
                )?;
            }
        }

        for &(field_name, field_value) in updates {
            if EMBEDDED_TAG_FIELDS.contains(&field_name) {
                embedded_touched = true;
            }
            let normalized = field_value
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let existing_version: i64 = conn
                .query_row(
                    "SELECT version FROM track_tags WHERE track_id = ?1 AND field_name = ?2",
                    params![track_id.to_string(), field_name],
                    |row| row.get(0),
                )
                .optional()?
                .unwrap_or(0);

            let tag = TrackTag {
                track_id,
                field_name: field_name.to_string(),
                field_value: normalized.clone(),
                edited_at: now,
                edited_by: device_id,
                version: existing_version,
            };

            coalesce_track_tag_outbox(conn, &tag, existing_version, now)?;

            let track_in_catalog: bool = conn
                .query_row(
                    "SELECT 1 FROM tracks WHERE track_id = ?1",
                    params![track_id.to_string()],
                    |_| Ok(true),
                )
                .optional()?
                .unwrap_or(false);
            if track_in_catalog {
                conn.execute(
                    "INSERT INTO track_tags (
                        track_id, field_name, field_value, edited_at, edited_by, version
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                     ON CONFLICT(track_id, field_name) DO UPDATE SET
                        field_value = excluded.field_value,
                        edited_at = excluded.edited_at,
                        edited_by = excluded.edited_by",
                    params![
                        track_id.to_string(),
                        field_name,
                        normalized,
                        now.to_rfc3339(),
                        device_id.to_string(),
                        existing_version,
                    ],
                )?;
            }
        }

        Ok(())
    })?;

    let mut ctx = SyncDiskContext {
        store,
        library_root: &library_root,
        fs_ops,
        deferred_count: 0,
        warnings: Vec::new(),
    };
    if embedded_touched {
        materialize_track_tags_on_disk(&mut ctx, track_id)?;
    }
    Ok(ctx.warnings)
}

/// Updates a **Track**'s **Canonical Filename** (with cross-OS sanitization + LWW timestamp),
/// queues the mutation in `sync_outbox`, and atomically renames every local **Playlist** copy.
pub fn update_canonical_filename(
    store: &LocalStore,
    track_id: Uuid,
    new_filename: &str,
    fs_ops: &dyn FsOps,
) -> Result<String, CoreError> {
    let device_id = store.get_device_id()?.ok_or(CoreError::NotInitialized)?;
    let library_root = store.get_library_root()?.ok_or(CoreError::NotInitialized)?;

    if new_filename.trim().is_empty() {
        return Err(CoreError::InvalidTagField(
            "canonical filename cannot be empty".to_string(),
        ));
    }
    let sanitized = sanitize_canonical_filename(new_filename);
    let now = truncate_utc_micros(Utc::now());

    let final_filename = store.with_tx(|conn| {
        let mut active_names_ci: HashMap<String, Uuid> = HashMap::new();
        {
            let mut stmt = conn.prepare(
                "SELECT track_id, canonical_filename FROM tracks WHERE deleted_at IS NULL",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (tid_raw, fname) = row?;
                active_names_ci.insert(fname.to_lowercase(), Uuid::parse_str(&tid_raw)?);
            }
        }

        let mut track: Option<Track> = None;
        let outbox = crate::store::read_pending_outbox(conn)?;
        for item in &outbox {
            if item.entity_type == CatalogEntityType::Track
                && item.op == MutationOp::Upsert
                && let Ok(t) = serde_json::from_value::<Track>(item.payload.clone())
            {
                if t.deleted_at.is_none() {
                    active_names_ci.insert(t.canonical_filename.to_lowercase(), t.track_id);
                }
                if t.track_id == track_id {
                    track = Some(t);
                }
            }
        }

        let mut track = match track {
            Some(t) => t,
            None => {
                let Some(t) = load_track_from_conn(conn, track_id)? else {
                    return Err(CoreError::TrackNotFound(track_id));
                };
                t
            }
        };
        if track.deleted_at.is_some() {
            return Err(CoreError::TrackNotFound(track_id));
        }

        let final_name = if active_names_ci
            .get(&sanitized.to_lowercase())
            .is_some_and(|&owner| owner != track_id)
        {
            disambiguate_canonical_filename(&sanitized, |cand| {
                active_names_ci
                    .get(cand)
                    .is_some_and(|&owner| owner != track_id)
            })
        } else {
            sanitized
        };

        track.canonical_filename = final_name.clone();
        track.filename_edited_at = now;
        track.filename_edited_by = device_id;

        let entity_id = track_id.to_string();
        let payload_json = serde_json::to_string(&track)?;
        let updated = conn.execute(
            "UPDATE sync_outbox
             SET payload_json = ?2, created_at = ?3
             WHERE entity_type = 'track' AND entity_id = ?1",
            params![entity_id, payload_json, now.to_rfc3339()],
        )?;
        if updated == 0 {
            enqueue_outbox(
                conn,
                CatalogEntityType::Track,
                &entity_id,
                MutationOp::Upsert,
                track.version,
                serde_json::to_value(&track)?,
                now,
            )?;
        }

        conn.execute(
            "UPDATE tracks
             SET canonical_filename = ?2, filename_edited_at = ?3, filename_edited_by = ?4
             WHERE track_id = ?1",
            params![
                entity_id,
                final_name,
                now.to_rfc3339(),
                device_id.to_string(),
            ],
        )?;

        Ok(final_name)
    })?;

    let mut ctx = SyncDiskContext {
        store,
        library_root: &library_root,
        fs_ops,
        deferred_count: 0,
        warnings: Vec::new(),
    };
    align_local_track_filenames(&mut ctx, track_id)?;
    Ok(final_filename)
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

    // 3. Push pending sync_outbox batches, retiring only mutations confirmed in `applied`,
    //    and auto-disambiguating `409 case_collision` responses with ` (2)`.
    let mut pushed_mutations = 0usize;
    let mut collision_retries = 0usize;
    loop {
        let outbox = store.pending_outbox()?;
        if outbox.is_empty() {
            break;
        }

        let batch_idempotency_key = outbox[0].idempotency_key;
        let all_outbox_ids: Vec<i64> = outbox.iter().map(|item| item.outbox_id).collect();
        let mutations: Vec<MutationItem> = outbox
            .iter()
            .map(|item| MutationItem {
                entity_type: item.entity_type,
                entity_id: item.entity_id.clone(),
                op: item.op,
                base_version: item.base_version,
                payload: item.payload.clone(),
            })
            .collect();

        let push_resp = client
            .post(format!("{server_url}/catalog/mutations"))
            .bearer_auth(&token)
            .json(&CatalogMutationsRequest {
                idempotency_key: batch_idempotency_key,
                mutations,
            })
            .send()
            .await;

        match push_resp {
            Ok(resp) if resp.status().is_success() => {
                let committed: CatalogMutationsResponse = resp.json().await?;
                let applied_keys: HashSet<(CatalogEntityType, &str)> = committed
                    .applied
                    .iter()
                    .map(|a| (a.entity_type, a.entity_id.as_str()))
                    .collect();
                let committed_ids: Vec<i64> = outbox
                    .iter()
                    .filter(|item| {
                        applied_keys.contains(&(item.entity_type, item.entity_id.as_str()))
                    })
                    .map(|item| item.outbox_id)
                    .collect();

                if committed_ids.is_empty() {
                    break;
                }
                pushed_mutations += committed_ids.len();
                store.remove_outbox_items(&committed_ids)?;
            }
            Ok(resp) => {
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                if status == StatusCode::CONFLICT
                    && collision_retries < 5
                    && let Ok(parsed) = serde_json::from_str::<ApiErrorBody>(&body)
                    && parsed.code == "case_collision"
                {
                    collision_retries += 1;
                    let latest = pull_deltas(store, &client, &server_url, &token).await?;
                    pulled_deltas += latest.len();
                    materialize_pulled_deltas(&mut ctx, &latest)?;
                    resolve_case_collision_in_outbox(&mut ctx, parsed.collision.as_ref())?;
                    continue;
                }

                let err = parse_http_error(status, body);
                store.record_outbox_error(&all_outbox_ids, &err.to_string())?;
                return Err(err);
            }
            Err(err) => {
                let core_err = CoreError::from(err);
                store.record_outbox_error(&all_outbox_ids, &core_err.to_string())?;
                return Err(core_err);
            }
        }
    }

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

/// Resolves a **Sync Conflict** via `POST /conflicts/{id}/resolve`, updates local SQLite
/// with the resolved conflict and any published revert delta, and prunes old resolved rows.
pub async fn resolve_conflict(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
    conflict_id: Uuid,
    action: ConflictResolution,
) -> Result<ResolveConflictResponse, CoreError> {
    let device_id = store.get_device_id()?.ok_or(CoreError::NotInitialized)?;
    let server_url = store.get_server_url()?.ok_or(CoreError::NotInitialized)?;
    let library_root = store.get_library_root()?.ok_or(CoreError::NotInitialized)?;
    let token = credentials
        .load_token(device_id)?
        .ok_or(CoreError::NotInitialized)?;

    let client = reqwest::Client::new();
    let url = format!(
        "{}/conflicts/{}/resolve",
        server_url.trim_end_matches('/'),
        conflict_id
    );
    let resp = client
        .post(&url)
        .bearer_auth(&token)
        .json(&ResolveConflictRequest { action })
        .send()
        .await?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(CoreError::ServerError {
            status: status.as_u16(),
            body,
        });
    }
    let body: ResolveConflictResponse = resp.json().await?;
    store.record_sync_conflict(&body.conflict)?;
    let _ = store.prune_resolved_conflicts(Utc::now())?;
    let deltas = pull_deltas(store, &client, &server_url, &token).await?;
    let mut ctx = SyncDiskContext {
        store,
        library_root: &library_root,
        fs_ops: &RealFsOps,
        deferred_count: 0,
        warnings: Vec::new(),
    };
    materialize_pulled_deltas(&mut ctx, &deltas)?;
    let _ = store.prune_resolved_conflicts(Utc::now())?;
    let _ = store.gc_local_cover_art(&library_root)?;
    Ok(body)
}

async fn pull_deltas(
    store: &LocalStore,
    client: &reqwest::Client,
    server_url: &str,
    token: &str,
) -> Result<Vec<CatalogDeltaEntry>, CoreError> {
    let since_seq = store.get_last_pulled_seq()?;
    let resp = client
        .get(format!("{server_url}/catalog/deltas"))
        .query(&[("since_seq", since_seq)])
        .bearer_auth(token)
        .send()
        .await?;

    let status = resp.status();
    if !status.is_success() {
        return Err(parse_http_error(
            status,
            resp.text().await.unwrap_or_default(),
        ));
    }

    let body: CatalogDeltasResponse = resp.json().await?;
    store.apply_deltas_and_advance_seq(&body.deltas, body.current_seq)?;
    Ok(body.deltas)
}

fn drain_pending_fs_ops(ctx: &mut SyncDiskContext<'_>) -> Result<usize, CoreError> {
    let ops = ctx.store.list_pending_fs_ops()?;
    let mut drained = 0usize;

    for op in ops {
        match op.payload.clone() {
            PendingFsOpPayload::RenameDir { from_name, to_name } => {
                let from_path = ctx.library_root.join(&from_name);
                let to_path = ctx.library_root.join(&to_name);
                if !from_path.exists()
                    && to_path.exists()
                    && !crate::fs_ops::is_case_only_rename(&from_path, &to_path)
                {
                    ctx.store.remove_pending_fs_op(op.op_id)?;
                    drained += 1;
                    continue;
                }
                let (res, attempts) =
                    rename_path_with_retry(ctx.fs_ops, &from_path, &to_path, true);
                match res {
                    Ok(()) => {
                        ctx.store.with_tx(|conn| {
                            update_local_files_for_dir_rename(conn, &from_name, &to_name)
                        })?;
                        ctx.store.remove_pending_fs_op(op.op_id)?;
                        drained += 1;
                    }
                    Err(err) if ctx.fs_ops.is_sharing_violation(&err) => {
                        ctx.store.record_pending_fs_op_error(
                            op.op_id,
                            attempts as i64,
                            &err.to_string(),
                        )?;
                        ctx.deferred_count += 1;
                        ctx.warnings.push(format!(
                            "Deferred playlist rename '{}' -> '{}' still locked ({err})",
                            from_name, to_name
                        ));
                    }
                    Err(err) => return Err(err.into()),
                }
            }
            PendingFsOpPayload::RenameFile {
                from_relative_path,
                to_relative_path,
                track_id,
            } => {
                let from_path = ctx.library_root.join(&from_relative_path);
                let to_path = ctx.library_root.join(&to_relative_path);
                if !from_path.exists()
                    && to_path.exists()
                    && !crate::fs_ops::is_case_only_rename(&from_path, &to_path)
                {
                    ctx.store.remove_pending_fs_op(op.op_id)?;
                    drained += 1;
                    if let Some(tid) = track_id {
                        materialize_track_tags_on_disk(ctx, tid)?;
                    }
                    continue;
                }
                let (res, attempts) =
                    rename_path_with_retry(ctx.fs_ops, &from_path, &to_path, false);
                match res {
                    Ok(()) => {
                        let new_filename = to_path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or_default()
                            .to_string();
                        ctx.store.with_tx(|conn| {
                            conn.execute(
                                "UPDATE local_files
                                 SET relative_path = ?2, filename = ?3
                                 WHERE relative_path = ?1",
                                params![from_relative_path, to_relative_path, new_filename],
                            )?;
                            Ok(())
                        })?;
                        ctx.store.remove_pending_fs_op(op.op_id)?;
                        drained += 1;
                        if let Some(tid) = track_id {
                            materialize_track_tags_on_disk(ctx, tid)?;
                        }
                    }
                    Err(err) if ctx.fs_ops.is_sharing_violation(&err) => {
                        ctx.store.record_pending_fs_op_error(
                            op.op_id,
                            attempts as i64,
                            &err.to_string(),
                        )?;
                        ctx.deferred_count += 1;
                        ctx.warnings.push(format!(
                            "Deferred file rename '{}' -> '{}' still locked ({err})",
                            from_relative_path, to_relative_path
                        ));
                    }
                    Err(err) => return Err(err.into()),
                }
            }
            PendingFsOpPayload::WriteTags {
                relative_path,
                track_id,
            } => {
                if drain_write_tags_op(ctx, &op, &relative_path, track_id)? {
                    drained += 1;
                }
            }
        }
    }

    Ok(drained)
}

fn drain_write_tags_op(
    ctx: &mut SyncDiskContext<'_>,
    op: &PendingFsOp,
    rel_path: &str,
    track_id: Uuid,
) -> Result<bool, CoreError> {
    let target_path = ctx.library_root.join(rel_path);
    if !target_path.exists() {
        ctx.store.remove_pending_fs_op(op.op_id)?;
        return Ok(true);
    }

    let Some(track) = ctx
        .store
        .list_tracks()?
        .into_iter()
        .find(|t| t.track_id == track_id)
    else {
        ctx.store.remove_pending_fs_op(op.op_id)?;
        return Ok(true);
    };

    match apply_track_tags_to_single_file(ctx, rel_path, &track)? {
        SingleFileTagOutcome::Applied => {
            ctx.store.remove_pending_fs_op(op.op_id)?;
            Ok(true)
        }
        SingleFileTagOutcome::Deferred { attempts, error } => {
            ctx.store
                .record_pending_fs_op_error(op.op_id, attempts, &error)?;
            ctx.deferred_count += 1;
            ctx.warnings.push(format!(
                "Deferred tag write for '{}' still locked ({error})",
                rel_path
            ));
            Ok(false)
        }
    }
}

fn apply_track_tags_to_single_file(
    ctx: &SyncDiskContext<'_>,
    rel_path: &str,
    track: &Track,
) -> Result<SingleFileTagOutcome, CoreError> {
    let target_path = ctx.library_root.join(rel_path);
    let desired_tags = build_desired_embedded_tags(ctx.store, track.track_id, &target_path)?;
    let desired_digest = desired_tags.digest();

    let tmp_path = match write_tags_to_temp_and_verify_with_fs(
        ctx.library_root,
        &target_path,
        &track.codec,
        &track.stream_hash,
        &desired_tags,
        ctx.fs_ops,
    ) {
        Ok(p) => p,
        Err(CoreError::Io(err)) if ctx.fs_ops.is_sharing_violation(&err) => {
            return Ok(SingleFileTagOutcome::Deferred {
                attempts: (ctx.fs_ops.retry_delays().len() + 1) as i64,
                error: err.to_string(),
            });
        }
        Err(err) => return Err(err),
    };

    let (res, attempts) = retry_on_sharing_violation(ctx.fs_ops, || {
        ctx.fs_ops.rename_file(&tmp_path, &target_path)
    });
    match res {
        Ok(()) => {
            update_local_file_stat_and_digest(ctx.store, rel_path, &target_path, &desired_digest)?;
            Ok(SingleFileTagOutcome::Applied)
        }
        Err(err) if ctx.fs_ops.is_sharing_violation(&err) => {
            let _ = fs::remove_file(&tmp_path);
            Ok(SingleFileTagOutcome::Deferred {
                attempts: attempts as i64,
                error: err.to_string(),
            })
        }
        Err(err) => {
            let _ = fs::remove_file(&tmp_path);
            Err(err.into())
        }
    }
}

fn find_track_in_catalog_or_outbox(
    store: &LocalStore,
    track_id: Uuid,
) -> Result<Option<Track>, CoreError> {
    if let Some(t) = store
        .list_tracks()?
        .into_iter()
        .find(|t| t.track_id == track_id)
    {
        return Ok(Some(t));
    }
    for item in store.pending_outbox()? {
        if item.entity_type == CatalogEntityType::Track
            && item.op == MutationOp::Upsert
            && let Ok(t) = serde_json::from_value::<Track>(item.payload)
            && t.track_id == track_id
        {
            return Ok(Some(t));
        }
    }
    Ok(None)
}

fn load_track_from_conn(conn: &Connection, track_id: Uuid) -> Result<Option<Track>, CoreError> {
    conn.query_row(
        "SELECT track_id, codec, stream_hash, byte_size, duration_ms, sample_rate_hz,
                channels, bit_depth, canonical_filename, filename_edited_at, filename_edited_by,
                blob_state, date_added, version, deleted_at, deleted_by
         FROM tracks WHERE track_id = ?1",
        params![track_id.to_string()],
        |row| {
            let parse_dt = |raw: String| -> DateTime<Utc> {
                DateTime::parse_from_rfc3339(&raw)
                    .map(|dt| dt.with_timezone(&Utc))
                    .unwrap_or_else(|_| Utc::now())
            };
            let tid_raw: String = row.get(0)?;
            let edited_at_raw: String = row.get(9)?;
            let edited_by_raw: String = row.get(10)?;
            let date_added_raw: String = row.get(12)?;
            let deleted_at_raw: Option<String> = row.get(14)?;
            let deleted_by_raw: Option<String> = row.get(15)?;
            Ok(Track {
                track_id: Uuid::parse_str(&tid_raw).unwrap_or(track_id),
                codec: row.get(1)?,
                stream_hash: row.get(2)?,
                byte_size: row.get(3)?,
                duration_ms: row.get(4)?,
                sample_rate_hz: row.get(5)?,
                channels: row.get(6)?,
                bit_depth: row.get(7)?,
                canonical_filename: row.get(8)?,
                filename_edited_at: parse_dt(edited_at_raw),
                filename_edited_by: Uuid::parse_str(&edited_by_raw).unwrap_or_else(|_| Uuid::nil()),
                blob_state: row.get(11)?,
                date_added: parse_dt(date_added_raw),
                version: row.get(13)?,
                deleted_at: deleted_at_raw.map(parse_dt),
                deleted_by: deleted_by_raw.and_then(|s| Uuid::parse_str(&s).ok()),
            })
        },
    )
    .optional()
    .map_err(CoreError::from)
}

fn tracks_with_unscanned_disk_edits(
    store: &LocalStore,
    library_root: &Path,
) -> Result<HashSet<Uuid>, CoreError> {
    let mut modified = HashSet::new();
    for lf in store.list_local_files()? {
        let Some(track_id) = lf.track_id else {
            continue;
        };
        let path = library_root.join(&lf.relative_path);
        if let Ok(meta) = fs::metadata(&path) {
            let file_size = meta.len() as i64;
            let mtime_ns = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_nanos() as i64)
                .unwrap_or(0);
            if file_size != lf.file_size || mtime_ns != lf.mtime_ns {
                modified.insert(track_id);
            }
        }
    }
    Ok(modified)
}

fn pending_outbox_entity_sets(
    store: &LocalStore,
) -> Result<(HashSet<Uuid>, HashSet<Uuid>), CoreError> {
    let mut track_ids = HashSet::new();
    let mut playlist_ids = HashSet::new();
    for item in store.pending_outbox()? {
        match item.entity_type {
            CatalogEntityType::Track => {
                if let Ok(t) = serde_json::from_value::<Track>(item.payload) {
                    track_ids.insert(t.track_id);
                }
            }
            CatalogEntityType::TrackTag => {
                if let Ok(tag) = serde_json::from_value::<TrackTag>(item.payload) {
                    track_ids.insert(tag.track_id);
                }
            }
            CatalogEntityType::Playlist => {
                if let Ok(p) = serde_json::from_value::<Playlist>(item.payload) {
                    playlist_ids.insert(p.playlist_id);
                }
            }
            CatalogEntityType::PlaylistMembership
            | CatalogEntityType::CoverArt
            | CatalogEntityType::SyncConflict => {}
        }
    }
    Ok((track_ids, playlist_ids))
}

fn reconcile_outbox_with_catalog(ctx: &mut SyncDiskContext<'_>) -> Result<Vec<Uuid>, CoreError> {
    let device_id = ctx.store.get_device_id()?.unwrap_or_else(Uuid::nil);
    let now = truncate_utc_micros(Utc::now());

    ctx.store.with_tx(|conn| {
        let outbox = crate::store::read_pending_outbox(conn)?;
        if outbox.is_empty() {
            return Ok(Vec::new());
        }

        // Load Catalog tracks indexed by (codec, stream_hash).
        let mut catalog_tracks_by_stream: HashMap<(String, String), Track> = HashMap::new();
        {
            let mut stmt = conn.prepare("SELECT track_id FROM tracks")?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
            for row in rows {
                if let Ok(tid) = Uuid::parse_str(&row?)
                    && let Some(track) = load_track_from_conn(conn, tid)?
                {
                    catalog_tracks_by_stream
                        .insert((track.codec.clone(), track.stream_hash.clone()), track);
                }
            }
        }

        let mut track_remap: HashMap<Uuid, Track> = HashMap::new();
        let mut outbox_ids_to_delete: Vec<i64> = Vec::new();
        let mut reconciled_track_ids: Vec<Uuid> = Vec::new();

        for item in &outbox {
            if item.entity_type == CatalogEntityType::Track
                && item.op == MutationOp::Upsert
                && item.base_version == 0
                && let Ok(pending_track) = serde_json::from_value::<Track>(item.payload.clone())
                && let Some(cat_track) = catalog_tracks_by_stream
                    .get(&(pending_track.codec.clone(), pending_track.stream_hash.clone()))
                && cat_track.track_id != pending_track.track_id
            {
                track_remap.insert(pending_track.track_id, cat_track.clone());
                outbox_ids_to_delete.push(item.outbox_id);
                if !reconciled_track_ids.contains(&cat_track.track_id) {
                    reconciled_track_ids.push(cat_track.track_id);
                }
            }
        }

        if track_remap.is_empty() {
            return Ok(Vec::new());
        }

        // Load Catalog track_tags for all remapped target tracks.
        let mut catalog_tags: HashMap<(Uuid, String), TrackTag> = HashMap::new();
        for cat_track in track_remap.values() {
            let mut stmt = conn.prepare(
                "SELECT field_name, field_value, edited_at, edited_by, version
                 FROM track_tags WHERE track_id = ?1",
            )?;
            let rows = stmt.query_map(params![cat_track.track_id.to_string()], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, i64>(4)?,
                ))
            })?;
            for row in rows {
                let (field_name, field_value, edited_at_raw, edited_by_raw, version) = row?;
                let edited_at = chrono::DateTime::parse_from_rfc3339(&edited_at_raw)
                    .map(|dt| dt.with_timezone(&Utc))
                    .unwrap_or(now);
                catalog_tags.insert(
                    (cat_track.track_id, field_name.clone()),
                    TrackTag {
                        track_id: cat_track.track_id,
                        field_name,
                        field_value,
                        edited_at,
                        edited_by: Uuid::parse_str(&edited_by_raw).unwrap_or_else(|_| Uuid::nil()),
                        version,
                    },
                );
            }
        }

        // Track active/existing memberships to skip or preserve base_version.
        let mut catalog_memberships: HashMap<(Uuid, Uuid), (i64, bool)> = HashMap::new();
        {
            let mut stmt = conn.prepare(
                "SELECT playlist_id, track_id, version, deleted_at IS NULL FROM playlist_memberships",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, bool>(3)?,
                ))
            })?;
            for row in rows {
                let (pid, tid, ver, active) = row?;
                if let (Ok(p), Ok(t)) = (Uuid::parse_str(&pid), Uuid::parse_str(&tid)) {
                    catalog_memberships.insert((p, t), (ver, active));
                }
            }
        }

        let mut handled_fields_by_new_tid: HashMap<Uuid, HashSet<String>> = HashMap::new();

        for item in &outbox {
            match item.entity_type {
                CatalogEntityType::TrackTag => {
                    let Ok(mut tag) = serde_json::from_value::<TrackTag>(item.payload.clone()) else {
                        continue;
                    };
                    let Some(cat_track) = track_remap.get(&tag.track_id) else {
                        continue;
                    };
                    let new_tid = cat_track.track_id;
                    handled_fields_by_new_tid
                        .entry(new_tid)
                        .or_default()
                        .insert(tag.field_name.clone());

                    let local_val =
                        normalize_divergence_value(tag.field_value.as_deref()).map(str::to_string);
                    let cat_tag = catalog_tags.get(&(new_tid, tag.field_name.clone()));
                    let cat_val = cat_tag
                        .and_then(|ct| normalize_divergence_value(ct.field_value.as_deref()))
                        .map(str::to_string);

                    if local_val == cat_val {
                        outbox_ids_to_delete.push(item.outbox_id);
                        continue;
                    }

                    let local_ts_ns = tag
                        .edited_at
                        .timestamp_nanos_opt()
                        .unwrap_or_else(|| tag.edited_at.timestamp_micros().saturating_mul(1_000));
                    let local_cand = DivergenceCandidate {
                        value: local_val.as_deref(),
                        timestamp_ns: local_ts_ns,
                        edited_at: tag.edited_at,
                        device_id: tag.edited_by,
                    };
                    let cat_edited_at = cat_tag.map(|ct| ct.edited_at).unwrap_or(cat_track.date_added);
                    let cat_edited_by = cat_tag.map(|ct| ct.edited_by).unwrap_or(cat_track.filename_edited_by);
                    let cat_ts_ns = cat_edited_at
                        .timestamp_nanos_opt()
                        .unwrap_or_else(|| cat_edited_at.timestamp_micros().saturating_mul(1_000));
                    let cat_cand = DivergenceCandidate {
                        value: cat_val.as_deref(),
                        timestamp_ns: cat_ts_ns,
                        edited_at: cat_edited_at,
                        device_id: cat_edited_by,
                    };

                    let winner = resolve_initial_divergence_winner(&cat_cand, &local_cand);
                    let conflict = match winner {
                        DivergenceWinner::Incoming => build_initial_divergence_conflict(
                            new_tid,
                            &tag.field_name,
                            &local_cand,
                            &cat_cand,
                            now,
                        ),
                        DivergenceWinner::Existing => build_initial_divergence_conflict(
                            new_tid,
                            &tag.field_name,
                            &cat_cand,
                            &local_cand,
                            now,
                        ),
                    };
                    upsert_local_sync_conflict(conn, &conflict)?;
                    enqueue_outbox(
                        conn,
                        CatalogEntityType::SyncConflict,
                        &conflict.conflict_id.to_string(),
                        MutationOp::Upsert,
                        0,
                        serde_json::to_value(&conflict)?,
                        now,
                    )?;

                    if winner == DivergenceWinner::Incoming {
                        let base_version = cat_tag.map(|ct| ct.version).unwrap_or(0);
                        tag.track_id = new_tid;
                        tag.version = base_version;
                        let new_entity_id = format!("{new_tid}:{}", tag.field_name);
                        conn.execute(
                            "UPDATE sync_outbox
                             SET entity_id = ?2, base_version = ?3, payload_json = ?4
                             WHERE outbox_id = ?1",
                            params![
                                item.outbox_id,
                                new_entity_id,
                                base_version,
                                serde_json::to_string(&tag)?,
                            ],
                        )?;
                    } else {
                        outbox_ids_to_delete.push(item.outbox_id);
                    }
                }
                CatalogEntityType::PlaylistMembership => {
                    let Ok(mut m) =
                        serde_json::from_value::<PlaylistMembership>(item.payload.clone())
                    else {
                        continue;
                    };
                    let Some(cat_track) = track_remap.get(&m.track_id) else {
                        continue;
                    };
                    let new_tid = cat_track.track_id;
                    if let Some(&(ver, true)) = catalog_memberships.get(&(m.playlist_id, new_tid)) {
                        let _ = ver;
                        outbox_ids_to_delete.push(item.outbox_id);
                    } else {
                        let base_ver = catalog_memberships
                            .get(&(m.playlist_id, new_tid))
                            .map(|&(v, _)| v)
                            .unwrap_or(0);
                        m.track_id = new_tid;
                        m.version = base_ver;
                        let new_entity_id = format!("{}:{new_tid}", m.playlist_id);
                        conn.execute(
                            "UPDATE sync_outbox
                             SET entity_id = ?2, base_version = ?3, payload_json = ?4
                             WHERE outbox_id = ?1",
                            params![
                                item.outbox_id,
                                new_entity_id,
                                base_ver,
                                serde_json::to_string(&m)?,
                            ],
                        )?;
                    }
                }
                CatalogEntityType::SyncConflict => {
                    let Ok(mut sc) = serde_json::from_value::<SyncConflict>(item.payload.clone())
                    else {
                        continue;
                    };
                    if let Some(old_tid) = sc.track_id
                        && let Some(cat_track) = track_remap.get(&old_tid)
                    {
                        let new_tid = cat_track.track_id;
                        sc.track_id = Some(new_tid);
                        sc.entity_id = format!("{new_tid}:{}", sc.field_name);
                        conn.execute(
                            "UPDATE sync_outbox SET payload_json = ?2 WHERE outbox_id = ?1",
                            params![item.outbox_id, serde_json::to_string(&sc)?],
                        )?;
                        upsert_local_sync_conflict(conn, &sc)?;
                    }
                }
                CatalogEntityType::Playlist
                | CatalogEntityType::Track
                | CatalogEntityType::CoverArt => {}
            }
        }

        // For any Catalog embedded tag on the target track that was completely missing (`None`) on
        // the offline copy, log an `initial_divergence` audit record too.
        for (&(new_tid, ref field_name), cat_tag) in &catalog_tags {
            if !EMBEDDED_TAG_FIELDS.contains(&field_name.as_str()) {
                continue;
            }
            if handled_fields_by_new_tid
                .get(&new_tid)
                .is_some_and(|set| set.contains(field_name))
            {
                continue;
            }
            let Some(cat_val) = normalize_divergence_value(cat_tag.field_value.as_deref()) else {
                continue;
            };
            let winner = DivergenceCandidate {
                value: Some(cat_val),
                timestamp_ns: cat_tag
                    .edited_at
                    .timestamp_nanos_opt()
                    .unwrap_or_else(|| cat_tag.edited_at.timestamp_micros().saturating_mul(1_000)),
                edited_at: cat_tag.edited_at,
                device_id: cat_tag.edited_by,
            };
            let loser = DivergenceCandidate {
                value: None,
                timestamp_ns: 0,
                edited_at: now,
                device_id,
            };
            let conflict =
                build_initial_divergence_conflict(new_tid, field_name, &winner, &loser, now);
            upsert_local_sync_conflict(conn, &conflict)?;
            enqueue_outbox(
                conn,
                CatalogEntityType::SyncConflict,
                &conflict.conflict_id.to_string(),
                MutationOp::Upsert,
                0,
                serde_json::to_value(&conflict)?,
                now,
            )?;
        }

        for id in outbox_ids_to_delete {
            conn.execute("DELETE FROM sync_outbox WHERE outbox_id = ?1", params![id])?;
        }

        for cat_track in track_remap.values() {
            conn.execute(
                "UPDATE local_files
                 SET track_id = ?1
                 WHERE codec = ?2 AND stream_hash = ?3",
                params![
                    cat_track.track_id.to_string(),
                    cat_track.codec,
                    cat_track.stream_hash
                ],
            )?;
        }

        // Reassign idempotency key on the surviving first outbox row after mutating payloads.
        let first_outbox_id: Option<i64> = conn
            .query_row(
                "SELECT outbox_id FROM sync_outbox ORDER BY outbox_id ASC LIMIT 1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(first_id) = first_outbox_id {
            conn.execute(
                "UPDATE sync_outbox SET idempotency_key = ?2 WHERE outbox_id = ?1",
                params![first_id, Uuid::new_v4().to_string()],
            )?;
        }

        Ok(reconciled_track_ids)
    })
}

fn materialize_pulled_deltas(
    ctx: &mut SyncDiskContext<'_>,
    deltas: &[CatalogDeltaEntry],
) -> Result<(), CoreError> {
    let empty = HashSet::new();
    let _ = materialize_pulled_deltas_filtering(ctx, deltas, &empty, &empty)?;
    Ok(())
}

fn materialize_pulled_deltas_filtering(
    ctx: &mut SyncDiskContext<'_>,
    deltas: &[CatalogDeltaEntry],
    skip_tracks: &HashSet<Uuid>,
    skip_playlists: &HashSet<Uuid>,
) -> Result<(Vec<Uuid>, Vec<Uuid>), CoreError> {
    if deltas.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }

    let mut renamed_tracks = HashSet::new();
    let mut tagged_tracks = HashSet::new();
    let mut deferred_tracks = Vec::new();
    let mut deferred_playlists = Vec::new();

    for delta in deltas {
        match delta.entity_type {
            CatalogEntityType::Track => {
                if let Ok(t) = serde_json::from_value::<Track>(delta.payload.clone()) {
                    if skip_tracks.contains(&t.track_id) {
                        if !deferred_tracks.contains(&t.track_id) {
                            deferred_tracks.push(t.track_id);
                        }
                    } else {
                        renamed_tracks.insert(t.track_id);
                    }
                }
            }
            CatalogEntityType::TrackTag => {
                if let Ok(tag) = serde_json::from_value::<TrackTag>(delta.payload.clone())
                    && EMBEDDED_TAG_FIELDS.contains(&tag.field_name.as_str())
                {
                    if skip_tracks.contains(&tag.track_id) {
                        if !deferred_tracks.contains(&tag.track_id) {
                            deferred_tracks.push(tag.track_id);
                        }
                    } else {
                        tagged_tracks.insert(tag.track_id);
                    }
                }
            }
            CatalogEntityType::Playlist => {
                if let Ok(playlist) = serde_json::from_value::<Playlist>(delta.payload.clone()) {
                    if skip_playlists.contains(&playlist.playlist_id) {
                        if !deferred_playlists.contains(&playlist.playlist_id) {
                            deferred_playlists.push(playlist.playlist_id);
                        }
                    } else {
                        align_local_playlist_dir(ctx, &playlist)?;
                    }
                }
            }
            CatalogEntityType::PlaylistMembership
            | CatalogEntityType::CoverArt
            | CatalogEntityType::SyncConflict => {}
        }
    }

    for track_id in renamed_tracks {
        align_local_track_filenames(ctx, track_id)?;
    }

    for track_id in tagged_tracks {
        materialize_track_tags_on_disk(ctx, track_id)?;
    }

    Ok((deferred_tracks, deferred_playlists))
}

fn align_local_playlist_dir(
    ctx: &mut SyncDiskContext<'_>,
    playlist: &Playlist,
) -> Result<(), CoreError> {
    let pending_outbox_collides = ctx.store.pending_outbox()?.into_iter().any(|item| {
        item.entity_type == CatalogEntityType::Playlist
            && serde_json::from_value::<Playlist>(item.payload)
                .ok()
                .is_some_and(|p| {
                    p.playlist_id != playlist.playlist_id
                        && p.name.eq_ignore_ascii_case(&playlist.name)
                })
    });
    if pending_outbox_collides {
        return Ok(());
    }

    let member_track_ids: HashSet<Uuid> = ctx
        .store
        .list_playlist_memberships()?
        .into_iter()
        .filter(|m| m.playlist_id == playlist.playlist_id && m.deleted_at.is_none())
        .map(|m| m.track_id)
        .collect();

    let old_names: HashSet<String> = ctx
        .store
        .list_local_files()?
        .into_iter()
        .filter(|lf| {
            lf.playlist_name.eq_ignore_ascii_case(&playlist.name)
                && lf.playlist_name != playlist.name
                && lf
                    .track_id
                    .is_some_and(|tid| member_track_ids.contains(&tid))
        })
        .map(|lf| lf.playlist_name)
        .collect();

    for old_name in old_names {
        let from_path = ctx.library_root.join(&old_name);
        let to_path = ctx.library_root.join(&playlist.name);
        if !can_rename_target(&from_path, &to_path) {
            continue;
        }
        let (res, attempts) = rename_path_with_retry(ctx.fs_ops, &from_path, &to_path, true);
        match res {
            Ok(()) => {
                ctx.store.with_tx(|conn| {
                    update_local_files_for_dir_rename(conn, &old_name, &playlist.name)
                })?;
            }
            Err(err) if ctx.fs_ops.is_sharing_violation(&err) => {
                ctx.store.enqueue_pending_fs_op(
                    &PendingFsOpPayload::RenameDir {
                        from_name: old_name.clone(),
                        to_name: playlist.name.clone(),
                    },
                    attempts as i64,
                    &err.to_string(),
                )?;
                ctx.deferred_count += 1;
                ctx.warnings.push(format!(
                    "Deferred playlist rename '{}' -> '{}' ({err})",
                    old_name, playlist.name
                ));
            }
            Err(err) => return Err(err.into()),
        }
    }
    Ok(())
}

fn align_local_track_filenames(
    ctx: &mut SyncDiskContext<'_>,
    track_id: Uuid,
) -> Result<(), CoreError> {
    let Some(track) = find_track_in_catalog_or_outbox(ctx.store, track_id)? else {
        return Ok(());
    };

    let matching_files: Vec<_> = ctx
        .store
        .list_local_files()?
        .into_iter()
        .filter(|lf| {
            lf.codec == track.codec
                && lf.stream_hash == track.stream_hash
                && lf.filename != track.canonical_filename
        })
        .collect();

    if matching_files.is_empty() {
        return Ok(());
    }

    struct CompletedRename {
        from_rel: String,
        to_rel: String,
        from_path: std::path::PathBuf,
        to_path: std::path::PathBuf,
    }
    struct DeferredRename {
        from_rel: String,
        to_rel: String,
        attempts: i64,
        error: String,
    }

    let mut completed = Vec::new();
    let mut deferred = Vec::new();

    for lf in matching_files {
        let from_path = ctx.library_root.join(&lf.relative_path);
        let to_rel = format!("{}/{}", lf.playlist_name, track.canonical_filename);
        let to_path = ctx.library_root.join(&to_rel);
        if !can_rename_target(&from_path, &to_path) {
            continue;
        }
        let (res, attempts) = rename_path_with_retry(ctx.fs_ops, &from_path, &to_path, false);
        match res {
            Ok(()) => completed.push(CompletedRename {
                from_rel: lf.relative_path,
                to_rel,
                from_path,
                to_path,
            }),
            Err(err) if ctx.fs_ops.is_sharing_violation(&err) => deferred.push(DeferredRename {
                from_rel: lf.relative_path,
                to_rel,
                attempts: attempts as i64,
                error: err.to_string(),
            }),
            Err(err) => {
                // Roll back already-renamed Playlist copies on unexpected hard I/O error.
                for item in completed.into_iter().rev() {
                    let _ =
                        rename_path_with_retry(ctx.fs_ops, &item.to_path, &item.from_path, false);
                }
                return Err(err.into());
            }
        }
    }

    if !completed.is_empty() || !deferred.is_empty() {
        ctx.store.with_tx(|conn| {
            let track_in_catalog: bool = conn
                .query_row(
                    "SELECT 1 FROM tracks WHERE track_id = ?1",
                    params![track_id.to_string()],
                    |_| Ok(true),
                )
                .optional()?
                .unwrap_or(false);
            for item in &completed {
                if track_in_catalog {
                    conn.execute(
                        "UPDATE local_files
                         SET relative_path = ?2, filename = ?3, track_id = ?4
                         WHERE relative_path = ?1",
                        params![
                            item.from_rel,
                            item.to_rel,
                            track.canonical_filename,
                            track_id.to_string()
                        ],
                    )?;
                } else {
                    conn.execute(
                        "UPDATE local_files
                         SET relative_path = ?2, filename = ?3
                         WHERE relative_path = ?1",
                        params![item.from_rel, item.to_rel, track.canonical_filename],
                    )?;
                }
            }
            for item in &deferred {
                enqueue_pending_fs_op_tx(
                    conn,
                    &PendingFsOpPayload::RenameFile {
                        from_relative_path: item.from_rel.clone(),
                        to_relative_path: item.to_rel.clone(),
                        track_id: Some(track_id),
                    },
                    item.attempts,
                    &item.error,
                    &Utc::now().to_rfc3339(),
                )?;
            }
            Ok(())
        })?;
        for item in deferred {
            ctx.deferred_count += 1;
            ctx.warnings.push(format!(
                "Deferred filename sync '{}' -> '{}' ({})",
                item.from_rel, item.to_rel, item.error
            ));
        }
    }
    Ok(())
}

pub(crate) fn materialize_track_tags_on_disk(
    ctx: &mut SyncDiskContext<'_>,
    track_id: Uuid,
) -> Result<(), CoreError> {
    let Some(track) = find_track_in_catalog_or_outbox(ctx.store, track_id)? else {
        return Ok(());
    };

    let locked_paths: HashSet<String> = ctx
        .store
        .list_pending_fs_ops()?
        .into_iter()
        .filter_map(|op| match op.payload {
            PendingFsOpPayload::WriteTags { relative_path, .. } => Some(relative_path),
            PendingFsOpPayload::RenameFile {
                from_relative_path, ..
            } => Some(from_relative_path),
            PendingFsOpPayload::RenameDir { .. } => None,
        })
        .collect();

    let local_copies: Vec<_> = ctx
        .store
        .list_local_files()?
        .into_iter()
        .filter(|lf| lf.codec == track.codec && lf.stream_hash == track.stream_hash)
        .collect();

    for lf in local_copies {
        if locked_paths.contains(&lf.relative_path) {
            continue;
        }
        let target_path = ctx.library_root.join(&lf.relative_path);
        if !target_path.exists() {
            continue;
        }

        let desired_tags = build_desired_embedded_tags(ctx.store, track_id, &target_path)?;
        if lf.last_tags_digest == desired_tags.digest() {
            continue;
        }

        if let SingleFileTagOutcome::Deferred { attempts, error } =
            apply_track_tags_to_single_file(ctx, &lf.relative_path, &track)?
        {
            ctx.store.enqueue_pending_fs_op(
                &PendingFsOpPayload::WriteTags {
                    relative_path: lf.relative_path.clone(),
                    track_id,
                },
                attempts,
                &error,
            )?;
            ctx.deferred_count += 1;
            ctx.warnings.push(format!(
                "Deferred tag write for locked file '{}' ({error})",
                lf.relative_path
            ));
        }
    }

    Ok(())
}

fn build_desired_embedded_tags(
    store: &LocalStore,
    track_id: Uuid,
    existing_file_path: &Path,
) -> Result<EmbeddedTags, CoreError> {
    let tags = store.list_track_tags(track_id)?;
    let mut map: BTreeMap<String, Option<String>> = BTreeMap::new();
    for t in tags {
        if EMBEDDED_TAG_FIELDS.contains(&t.field_name.as_str()) {
            map.insert(t.field_name, t.field_value);
        }
    }
    for item in store.pending_outbox()? {
        if item.entity_type == CatalogEntityType::TrackTag
            && item.op == MutationOp::Upsert
            && let Ok(tag) = serde_json::from_value::<TrackTag>(item.payload)
            && tag.track_id == track_id
            && EMBEDDED_TAG_FIELDS.contains(&tag.field_name.as_str())
        {
            map.insert(tag.field_name, tag.field_value);
        }
    }

    let cover_art = match map.get("cover_art_hash").and_then(|v| v.as_deref()) {
        Some(art_hash) => {
            if let Some(cached) = store.load_cached_cover_art(art_hash)? {
                Some(cached)
            } else {
                // Preserve any existing embedded cover art on disk until Phase 5 downloads the new art bytes.
                inspect_audio_file(existing_file_path)
                    .ok()
                    .and_then(|insp| insp.tags.cover_art)
            }
        }
        None => None,
    };

    Ok(EmbeddedTags::from_field_map(&map, cover_art))
}

fn update_local_file_stat_and_digest(
    store: &LocalStore,
    relative_path: &str,
    path: &Path,
    tags_digest: &str,
) -> Result<(), CoreError> {
    let meta = fs::metadata(path)?;
    let file_size = meta.len() as i64;
    let mtime_ns = meta
        .modified()?
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0);
    store.with_tx(|conn| {
        conn.execute(
            "UPDATE local_files
             SET file_size = ?2, mtime_ns = ?3, last_tags_digest = ?4
             WHERE relative_path = ?1",
            params![relative_path, file_size, mtime_ns, tags_digest],
        )?;
        Ok(())
    })
}

fn resolve_case_collision_in_outbox(
    ctx: &mut SyncDiskContext<'_>,
    collision: Option<&CollisionErrorDetails>,
) -> Result<(), CoreError> {
    let SyncDiskContext {
        store,
        library_root,
        fs_ops,
        deferred_count,
        warnings,
    } = ctx;

    store.with_tx(|conn| {
        let mut active_playlists_ci: HashMap<String, Uuid> = HashMap::new();
        {
            let mut stmt =
                conn.prepare("SELECT playlist_id, name FROM playlists WHERE deleted_at IS NULL")?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (id, name) = row?;
                active_playlists_ci.insert(name.to_lowercase(), Uuid::parse_str(&id)?);
            }
        }

        let mut active_tracks_ci: HashMap<String, Uuid> = HashMap::new();
        {
            let mut stmt = conn.prepare(
                "SELECT track_id, canonical_filename FROM tracks WHERE deleted_at IS NULL",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (id, name) = row?;
                active_tracks_ci.insert(name.to_lowercase(), Uuid::parse_str(&id)?);
            }
        }

        let outbox = crate::store::read_pending_outbox(conn)?;

        for item in &outbox {
            match item.entity_type {
                CatalogEntityType::Playlist => {
                    let mut playlist: Playlist = serde_json::from_value(item.payload.clone())?;
                    let is_targeted = collision.is_some_and(|c| {
                        c.entity_type == CatalogEntityType::Playlist
                            && c.entity_id == item.entity_id
                    });
                    let collides_in_catalog = active_playlists_ci
                        .get(&playlist.name.to_lowercase())
                        .is_some_and(|&id| id != playlist.playlist_id);
                    if !is_targeted && !collides_in_catalog {
                        continue;
                    }

                    let old_name = playlist.name.clone();
                    let disambig = disambiguate_playlist_name(&old_name, |cand| {
                        active_playlists_ci
                            .get(cand)
                            .is_some_and(|&id| id != playlist.playlist_id)
                    });
                    if disambig == old_name {
                        continue;
                    }

                    let from_dir = library_root.join(&old_name);
                    let to_dir = library_root.join(&disambig);
                    if from_dir.exists() && !to_dir.exists() {
                        let (res, attempts) = retry_on_sharing_violation(*fs_ops, || {
                            fs_ops.rename_dir(&from_dir, &to_dir)
                        });
                        match res {
                            Ok(()) => {
                                update_local_files_for_dir_rename(conn, &old_name, &disambig)?;
                            }
                            Err(err) if fs_ops.is_sharing_violation(&err) => {
                                enqueue_pending_fs_op_tx(
                                    conn,
                                    &PendingFsOpPayload::RenameDir {
                                        from_name: old_name.clone(),
                                        to_name: disambig.clone(),
                                    },
                                    attempts as i64,
                                    &err.to_string(),
                                    &Utc::now().to_rfc3339(),
                                )?;
                                *deferred_count += 1;
                            }
                            Err(err) => return Err(err.into()),
                        }
                    }

                    active_playlists_ci.insert(disambig.to_lowercase(), playlist.playlist_id);
                    playlist.name = disambig.clone();
                    conn.execute(
                        "UPDATE sync_outbox SET payload_json = ?2 WHERE outbox_id = ?1",
                        params![item.outbox_id, serde_json::to_string(&playlist)?],
                    )?;
                    warnings.push(format!(
                        "Disambiguated colliding Playlist '{}' -> '{}'",
                        old_name, disambig
                    ));
                }
                CatalogEntityType::Track => {
                    let mut track: Track = serde_json::from_value(item.payload.clone())?;
                    let is_targeted = collision.is_some_and(|c| {
                        c.entity_type == CatalogEntityType::Track && c.entity_id == item.entity_id
                    });
                    let collides_in_catalog = active_tracks_ci
                        .get(&track.canonical_filename.to_lowercase())
                        .is_some_and(|&id| id != track.track_id);
                    if !is_targeted && !collides_in_catalog {
                        continue;
                    }

                    let old_name = track.canonical_filename.clone();
                    let disambig = disambiguate_canonical_filename(&old_name, |cand| {
                        active_tracks_ci
                            .get(cand)
                            .is_some_and(|&id| id != track.track_id)
                    });
                    if disambig == old_name {
                        continue;
                    }

                    rename_local_files_for_track_collision(
                        conn,
                        library_root,
                        &track,
                        &disambig,
                        *fs_ops,
                        deferred_count,
                    )?;

                    active_tracks_ci.insert(disambig.to_lowercase(), track.track_id);
                    track.canonical_filename = disambig.clone();
                    conn.execute(
                        "UPDATE sync_outbox SET payload_json = ?2 WHERE outbox_id = ?1",
                        params![item.outbox_id, serde_json::to_string(&track)?],
                    )?;
                    conn.execute(
                        "UPDATE tracks SET canonical_filename = ?2 WHERE track_id = ?1",
                        params![track.track_id.to_string(), disambig],
                    )?;
                    warnings.push(format!(
                        "Disambiguated colliding Canonical Filename '{}' -> '{}'",
                        old_name, disambig
                    ));
                }
                _ => {}
            }
        }

        if let Some(first) = outbox.first() {
            conn.execute(
                "UPDATE sync_outbox SET idempotency_key = ?2 WHERE outbox_id = ?1",
                params![first.outbox_id, Uuid::new_v4().to_string()],
            )?;
        }

        Ok(())
    })
}

fn rename_local_files_for_track_collision(
    conn: &Connection,
    library_root: &Path,
    track: &Track,
    new_filename: &str,
    fs_ops: &dyn FsOps,
    deferred_count: &mut usize,
) -> Result<(), CoreError> {
    let mut stmt = conn.prepare(
        "SELECT relative_path, playlist_name
         FROM local_files
         WHERE codec = ?1 AND stream_hash = ?2",
    )?;
    let rows = stmt.query_map(params![track.codec, track.stream_hash], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut matches = Vec::new();
    for row in rows {
        matches.push(row?);
    }
    drop(stmt);

    for (old_rel, playlist_name) in matches {
        let from_path = library_root.join(&old_rel);
        let to_rel = format!("{playlist_name}/{new_filename}");
        let to_path = library_root.join(&to_rel);
        if !can_rename_target(&from_path, &to_path) {
            continue;
        }
        let (res, attempts) = rename_path_with_retry(fs_ops, &from_path, &to_path, false);
        match res {
            Ok(()) => {
                conn.execute(
                    "UPDATE local_files
                     SET relative_path = ?2, filename = ?3
                     WHERE relative_path = ?1",
                    params![old_rel, to_rel, new_filename],
                )?;
            }
            Err(err) if fs_ops.is_sharing_violation(&err) => {
                enqueue_pending_fs_op_tx(
                    conn,
                    &PendingFsOpPayload::RenameFile {
                        from_relative_path: old_rel,
                        to_relative_path: to_rel,
                        track_id: Some(track.track_id),
                    },
                    attempts as i64,
                    &err.to_string(),
                    &Utc::now().to_rfc3339(),
                )?;
                *deferred_count += 1;
            }
            Err(err) => return Err(err.into()),
        }
    }
    Ok(())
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
