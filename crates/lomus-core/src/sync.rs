use crate::audio::{
    CoverArtData, EMBEDDED_TAG_FIELDS, EmbeddedTags, inspect_audio_file,
    write_tags_to_temp_and_verify_with_fs,
};
use crate::blob_transfer::{BlobTransferContext, transfer_missing_blobs};
use crate::credentials::CredentialStore;
use crate::domain::{
    CatalogEntityType, ConflictResolution, CoverArtBlob, MutationOp, PendingFsOp,
    PendingFsOpPayload, Playlist, ScanSummary, SyncMode, Track, TrackTag, validate_track_tag_field,
};
use crate::error::CoreError;
use crate::fs_ops::{FsOps, RealFsOps, retry_on_sharing_violation};
use crate::p2p::{DeviceDiscovery, MdnsDeviceDiscovery, generate_tls_identity};
use crate::protocol::{
    ApiErrorBody, CatalogDeltaEntry, CatalogDeltasResponse, CatalogMutationsRequest,
    CatalogMutationsResponse, CollisionErrorDetails, InitDeviceRequest, InitDeviceResponse,
    MutationItem, ResolveConflictRequest, ResolveConflictResponse,
};
use crate::sanitize::{disambiguate_canonical_filename, disambiguate_playlist_name};
use crate::scanner::{enqueue_outbox, scan_library_internal, update_local_files_for_dir_rename};
use crate::store::{LocalStore, enqueue_pending_fs_op_tx, upsert_local_cover_art};
use chrono::Utc;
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

    let now = Utc::now();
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

            let entity_id = format!("{track_id}:{field_name}");
            let tag = TrackTag {
                track_id,
                field_name: field_name.to_string(),
                field_value: normalized.clone(),
                edited_at: now,
                edited_by: device_id,
                version: existing_version,
            };
            let payload_json = serde_json::to_string(&tag)?;

            // Coalesce consecutive offline edits to the same tag field before syncing.
            let updated_existing = conn.execute(
                "UPDATE sync_outbox
                 SET payload_json = ?2, created_at = ?3
                 WHERE entity_type = 'track_tag' AND entity_id = ?1",
                params![entity_id, payload_json, now.to_rfc3339()],
            )?;
            if updated_existing == 0 {
                enqueue_outbox(
                    conn,
                    CatalogEntityType::TrackTag,
                    &entity_id,
                    MutationOp::Upsert,
                    existing_version,
                    serde_json::to_value(&tag)?,
                    now,
                )?;
            }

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

    let client = reqwest::Client::new();

    // 1. Pull Catalog deltas before scanning so local files match existing Catalog identities.
    let initial_deltas = pull_deltas(store, &client, &server_url, &token).await?;
    let mut pulled_deltas = initial_deltas.len();
    materialize_pulled_deltas(&mut ctx, &initial_deltas)?;

    // 2. Scan <Library Root>/<Playlist>/<Track> and enqueue pending mutations.
    let (scan, tracks_needing_catalog_tags) =
        scan_library_internal(store, &library_root, opts.fs_ops)?;
    ctx.deferred_count += scan.deferred_fs_ops;
    ctx.warnings.extend(scan.warnings.clone());

    for track_id in tracks_needing_catalog_tags {
        materialize_track_tags_on_disk(&mut ctx, track_id)?;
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
                if !from_path.exists() && to_path.exists() {
                    ctx.store.remove_pending_fs_op(op.op_id)?;
                    drained += 1;
                    continue;
                }
                let (res, attempts) = retry_on_sharing_violation(ctx.fs_ops, || {
                    ctx.fs_ops.rename_dir(&from_path, &to_path)
                });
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
                if !from_path.exists() && to_path.exists() {
                    ctx.store.remove_pending_fs_op(op.op_id)?;
                    drained += 1;
                    if let Some(tid) = track_id {
                        materialize_track_tags_on_disk(ctx, tid)?;
                    }
                    continue;
                }
                let (res, attempts) = retry_on_sharing_violation(ctx.fs_ops, || {
                    ctx.fs_ops.rename_file(&from_path, &to_path)
                });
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

fn materialize_pulled_deltas(
    ctx: &mut SyncDiskContext<'_>,
    deltas: &[CatalogDeltaEntry],
) -> Result<(), CoreError> {
    if deltas.is_empty() {
        return Ok(());
    }

    let mut renamed_tracks = HashSet::new();
    let mut tagged_tracks = HashSet::new();

    for delta in deltas {
        match delta.entity_type {
            CatalogEntityType::Track => {
                if let Ok(t) = serde_json::from_value::<Track>(delta.payload.clone()) {
                    renamed_tracks.insert(t.track_id);
                }
            }
            CatalogEntityType::TrackTag => {
                if let Ok(tag) = serde_json::from_value::<TrackTag>(delta.payload.clone())
                    && EMBEDDED_TAG_FIELDS.contains(&tag.field_name.as_str())
                {
                    tagged_tracks.insert(tag.track_id);
                }
            }
            CatalogEntityType::Playlist => {
                if let Ok(playlist) = serde_json::from_value::<Playlist>(delta.payload.clone()) {
                    align_local_playlist_dir(ctx, &playlist)?;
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

    Ok(())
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
        if !from_path.exists() || to_path.exists() {
            continue;
        }
        let (res, attempts) =
            retry_on_sharing_violation(ctx.fs_ops, || ctx.fs_ops.rename_dir(&from_path, &to_path));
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
    let Some(track) = ctx
        .store
        .list_tracks()?
        .into_iter()
        .find(|t| t.track_id == track_id)
    else {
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

    for lf in matching_files {
        let from_path = ctx.library_root.join(&lf.relative_path);
        let to_rel = format!("{}/{}", lf.playlist_name, track.canonical_filename);
        let to_path = ctx.library_root.join(&to_rel);
        if !from_path.exists() || to_path.exists() {
            continue;
        }
        let (res, attempts) =
            retry_on_sharing_violation(ctx.fs_ops, || ctx.fs_ops.rename_file(&from_path, &to_path));
        match res {
            Ok(()) => {
                ctx.store.with_tx(|conn| {
                    conn.execute(
                        "UPDATE local_files
                         SET relative_path = ?2, filename = ?3, track_id = ?4
                         WHERE relative_path = ?1",
                        params![
                            lf.relative_path,
                            to_rel,
                            track.canonical_filename,
                            track_id.to_string()
                        ],
                    )?;
                    Ok(())
                })?;
            }
            Err(err) if ctx.fs_ops.is_sharing_violation(&err) => {
                ctx.store.enqueue_pending_fs_op(
                    &PendingFsOpPayload::RenameFile {
                        from_relative_path: lf.relative_path.clone(),
                        to_relative_path: to_rel.clone(),
                        track_id: Some(track_id),
                    },
                    attempts as i64,
                    &err.to_string(),
                )?;
                ctx.deferred_count += 1;
                ctx.warnings.push(format!(
                    "Deferred filename sync '{}' -> '{}' ({err})",
                    lf.relative_path, to_rel
                ));
            }
            Err(err) => return Err(err.into()),
        }
    }
    Ok(())
}

pub(crate) fn materialize_track_tags_on_disk(
    ctx: &mut SyncDiskContext<'_>,
    track_id: Uuid,
) -> Result<(), CoreError> {
    let Some(track) = ctx
        .store
        .list_tracks()?
        .into_iter()
        .find(|t| t.track_id == track_id)
    else {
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
        if !from_path.exists() || to_path.exists() {
            continue;
        }
        let (res, attempts) =
            retry_on_sharing_violation(fs_ops, || fs_ops.rename_file(&from_path, &to_path));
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
