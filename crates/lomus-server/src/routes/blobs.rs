use crate::AppState;
use crate::auth::AuthenticatedDevice;
use crate::error::ServerError;
use crate::r2::{PresignKind, R2Client, blob_r2_key};
use axum::Json;
use axum::extract::State;
use chrono::Utc;
use lomus_core::{
    BlobDeliveryState, BlobKind, BlobsAckRequest, BlobsAckResponse, CoverArtGcResponse,
    PendingBlobSource, PendingBlobsResponse, PresignBlobRequest, PresignDownloadResponse,
    PresignUploadResponse, PresignUploadStatus, StageCompleteRequest, StageCompleteResponse,
    StagingNeededBlob,
};
use sqlx::{Postgres, Transaction};
use std::collections::BTreeMap;
use std::time::Duration;
use uuid::Uuid;

#[derive(Clone, Copy)]
struct BlobRef<'a> {
    kind: BlobKind,
    id: &'a str,
}

impl<'a> BlobRef<'a> {
    fn new(kind: BlobKind, id: &'a str) -> Result<Self, ServerError> {
        if id.trim().is_empty() {
            return Err(ServerError::bad_request(
                "invalid_blob_id",
                "blob_id must be non-empty",
            ));
        }
        if kind == BlobKind::Track && Uuid::parse_str(id).is_err() {
            return Err(ServerError::bad_request(
                "invalid_blob_id",
                "track blob_id must be a valid UUID",
            ));
        }
        Ok(Self { kind, id })
    }
}

enum CatalogBlobUpdate<'a> {
    TrackStaged,
    TrackPending,
    TrackDelivered,
    CoverArtKey(Option<&'a str>),
}

struct LiveBlobMeta {
    byte_size: i64,
    r2_key: String,
}

/// `GET /blobs/pending` — lists pending Track and Cover Art blobs for the calling **Device**
/// along with active remote **Devices** holding a `delivered` copy and blobs needing R2 staging.
pub async fn get_pending_blobs(
    State(state): State<AppState>,
    device: AuthenticatedDevice,
) -> Result<Json<PendingBlobsResponse>, ServerError> {
    let rows = sqlx::query!(
        "SELECT me.blob_kind,
                me.blob_id,
                holder_dev.device_id AS \"holder_device_id?\",
                (staged.r2_key IS NOT NULL) AS \"staged_in_r2!\"
         FROM blob_deliveries me
         LEFT JOIN blob_deliveries holder
           ON holder.blob_kind = me.blob_kind
          AND holder.blob_id = me.blob_id
          AND holder.state = 'delivered'
          AND holder.device_id <> me.device_id
         LEFT JOIN devices holder_dev
           ON holder_dev.device_id = holder.device_id
          AND holder_dev.revoked_at IS NULL
         LEFT JOIN r2_staged_blobs staged
           ON staged.blob_kind = me.blob_kind
          AND staged.blob_id = me.blob_id
         WHERE me.device_id = $1
           AND me.state = 'pending'
         ORDER BY me.blob_kind ASC, me.blob_id ASC",
        device.device_id,
    )
    .fetch_all(&state.pool)
    .await?;

    let mut grouped: BTreeMap<(String, String), (bool, Vec<Uuid>)> = BTreeMap::new();
    for row in rows {
        let entry = grouped
            .entry((row.blob_kind, row.blob_id))
            .or_insert_with(|| (row.staged_in_r2, Vec::new()));
        entry.0 |= row.staged_in_r2;
        if let Some(holder_id) = row.holder_device_id
            && !entry.1.contains(&holder_id)
        {
            entry.1.push(holder_id);
        }
    }

    let mut pending = Vec::with_capacity(grouped.len());
    for ((kind_str, blob_id), (staged_in_r2, holder_device_ids)) in grouped {
        let blob_kind = BlobKind::parse(&kind_str).ok_or_else(|| {
            ServerError::bad_request(
                "invalid_blob_kind",
                format!("unknown blob_kind: {kind_str}"),
            )
        })?;
        pending.push(PendingBlobSource {
            blob_kind,
            blob_id,
            holder_device_ids,
            staged_in_r2,
        });
    }

    let r2_enabled = state.r2.is_some();
    let uploads_needed = if r2_enabled {
        let upload_rows = sqlx::query!(
            "SELECT me.blob_kind,
                    me.blob_id,
                    COALESCE(t.byte_size, c.byte_size) AS \"byte_size!\"
             FROM blob_deliveries me
             LEFT JOIN tracks t
               ON me.blob_kind = 'track'
              AND t.track_id::text = me.blob_id
              AND t.deleted_at IS NULL
             LEFT JOIN cover_art_blobs c
               ON me.blob_kind = 'cover_art'
              AND c.art_hash = me.blob_id
              AND (
                  EXISTS (
                      SELECT 1
                      FROM track_tags tt
                      JOIN tracks lt ON lt.track_id = tt.track_id
                      WHERE tt.field_name = 'cover_art_hash'
                        AND tt.field_value = c.art_hash
                        AND lt.deleted_at IS NULL
                  )
                  OR EXISTS (
                      SELECT 1
                      FROM sync_conflicts sc
                      WHERE sc.field_name = 'cover_art_hash'
                        AND sc.resolved_at IS NULL
                        AND (sc.winning_value = c.art_hash OR sc.losing_value = c.art_hash)
                  )
              )
             WHERE me.device_id = $1
               AND me.state = 'delivered'
               AND (t.track_id IS NOT NULL OR c.art_hash IS NOT NULL)
               AND EXISTS (
                   SELECT 1
                   FROM blob_deliveries rem
                   JOIN devices rd ON rd.device_id = rem.device_id
                   WHERE rem.blob_kind = me.blob_kind
                     AND rem.blob_id = me.blob_id
                     AND rem.device_id <> me.device_id
                     AND rem.state = 'pending'
                     AND rd.revoked_at IS NULL
               )
               AND NOT EXISTS (
                   SELECT 1
                   FROM r2_staged_blobs s
                   WHERE s.blob_kind = me.blob_kind
                     AND s.blob_id = me.blob_id
               )
             ORDER BY me.blob_kind ASC, me.blob_id ASC",
            device.device_id,
        )
        .fetch_all(&state.pool)
        .await?;

        let mut list = Vec::with_capacity(upload_rows.len());
        for row in upload_rows {
            let blob_kind = BlobKind::parse(&row.blob_kind).ok_or_else(|| {
                ServerError::bad_request(
                    "invalid_blob_kind",
                    format!("unknown blob_kind: {}", row.blob_kind),
                )
            })?;
            list.push(StagingNeededBlob {
                blob_kind,
                blob_id: row.blob_id,
                byte_size: row.byte_size,
            });
        }
        list
    } else {
        Vec::new()
    };

    Ok(Json(PendingBlobsResponse {
        pending,
        r2_enabled,
        uploads_needed,
    }))
}

/// `POST /blobs/presign-upload` — validates holder state, deduplicates staged blobs,
/// enforces per-**Device** rate limits, proactively evicts TTL/LRU headroom, and mints a short-lived presigned `PUT` URL.
pub async fn post_presign_upload(
    State(state): State<AppState>,
    device: AuthenticatedDevice,
    Json(req): Json<PresignBlobRequest>,
) -> Result<Json<PresignUploadResponse>, ServerError> {
    let r2 = require_r2(&state)?;
    let blob = BlobRef::new(req.blob_kind, &req.blob_id)?;
    enforce_rate_limit(&state, r2, device.device_id, PresignKind::Upload)?;

    let mut tx = state.pool.begin().await?;
    let meta = load_live_blob_meta(&mut tx, blob).await?;

    if !is_device_holding_blob(&mut tx, blob, device.device_id).await? {
        return Err(ServerError::conflict(
            "blob_not_held",
            "calling Device does not hold a delivered copy of this blob",
        ));
    }

    if meta.byte_size > r2.config().max_bucket_bytes {
        return Err(ServerError::bad_request(
            "blob_exceeds_staging_cap",
            "blob byte_size exceeds server R2 storage cap",
        ));
    }

    if !has_pending_active_device(&mut tx, blob).await? {
        tx.commit().await?;
        return Ok(Json(PresignUploadResponse {
            status: PresignUploadStatus::NotNeeded,
            upload_url: None,
            r2_key: None,
            expires_in_secs: None,
        }));
    }

    if let Some(existing_key) = sqlx::query_scalar!(
        "SELECT r2_key FROM r2_staged_blobs WHERE blob_kind = $1 AND blob_id = $2",
        blob.kind.as_str(),
        blob.id,
    )
    .fetch_optional(&mut *tx)
    .await?
    {
        tx.commit().await?;
        return Ok(Json(PresignUploadResponse {
            status: PresignUploadStatus::AlreadyStaged,
            upload_url: None,
            r2_key: Some(existing_key),
            expires_in_secs: None,
        }));
    }

    // Proactively maintain headroom before minting a PUT URL so bucket usage does not burst over cap.
    let target_headroom = (r2.config().max_bucket_bytes - meta.byte_size).max(0);
    let evicted_keys = evict_r2_headroom(
        &mut tx,
        Some(blob),
        target_headroom,
        r2.config().evict_ttl_secs,
    )
    .await?;

    tx.commit().await?;
    delete_r2_objects(r2, &evicted_keys).await;

    let presigned = r2.presign_put(&meta.r2_key, Utc::now())?;
    Ok(Json(PresignUploadResponse {
        status: PresignUploadStatus::UploadRequired,
        upload_url: Some(presigned.url),
        r2_key: Some(meta.r2_key),
        expires_in_secs: Some(presigned.expires_in_secs),
    }))
}

/// `POST /blobs/stage-complete` — verifies object existence/size in R2 via `HEAD`, records staging,
/// and enforces TTL/LRU headroom below the configured storage cap.
pub async fn post_stage_complete(
    State(state): State<AppState>,
    device: AuthenticatedDevice,
    Json(req): Json<StageCompleteRequest>,
) -> Result<Json<StageCompleteResponse>, ServerError> {
    let r2 = require_r2(&state)?;
    let blob = BlobRef::new(req.blob_kind, &req.blob_id)?;

    let mut tx = state.pool.begin().await?;
    let meta = load_live_blob_meta(&mut tx, blob).await?;
    if req.r2_key != meta.r2_key {
        return Err(ServerError::bad_request(
            "invalid_r2_key",
            "r2_key does not match canonical staging key for blob",
        ));
    }
    if !is_device_holding_blob(&mut tx, blob, device.device_id).await? {
        return Err(ServerError::conflict(
            "blob_not_held",
            "calling Device does not hold a delivered copy of this blob",
        ));
    }
    tx.commit().await?;

    let head = r2.head_object(&meta.r2_key).await?.ok_or_else(|| {
        ServerError::bad_request("staged_object_missing", "staged object not found in R2")
    })?;
    let size_valid = match blob.kind {
        BlobKind::CoverArt => head.content_length == meta.byte_size,
        BlobKind::Track => {
            head.content_length > 0 && head.content_length <= r2.config().max_bucket_bytes
        }
    };
    if !size_valid {
        let _ = r2.delete_object(&meta.r2_key).await;
        return Err(ServerError::bad_request(
            "staged_size_mismatch",
            format!(
                "R2 object byte size {} is invalid for Catalog byte_size {}",
                head.content_length, meta.byte_size
            ),
        ));
    }
    let staged_byte_size = head.content_length;

    let mut tx = state.pool.begin().await?;
    let still_pending = has_pending_active_device(&mut tx, blob).await?;

    if !still_pending {
        if blob.kind == BlobKind::Track {
            sync_catalog_blob_state(&mut tx, blob, CatalogBlobUpdate::TrackDelivered).await?;
        }
        tx.commit().await?;
        delete_r2_objects(r2, std::slice::from_ref(&meta.r2_key)).await;
        return Ok(Json(StageCompleteResponse {
            staged: false,
            r2_key: meta.r2_key,
            byte_size: staged_byte_size,
            evicted_count: 0,
        }));
    }

    sqlx::query!(
        "INSERT INTO r2_staged_blobs (blob_kind, blob_id, r2_key, byte_size, staged_by)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (blob_kind, blob_id) DO UPDATE SET
            r2_key = excluded.r2_key,
            byte_size = excluded.byte_size,
            staged_by = excluded.staged_by,
            last_accessed_at = now()",
        blob.kind.as_str(),
        blob.id,
        meta.r2_key,
        staged_byte_size,
        device.device_id,
    )
    .execute(&mut *tx)
    .await?;

    let update = match blob.kind {
        BlobKind::Track => CatalogBlobUpdate::TrackStaged,
        BlobKind::CoverArt => CatalogBlobUpdate::CoverArtKey(Some(&meta.r2_key)),
    };
    sync_catalog_blob_state(&mut tx, blob, update).await?;

    let evicted_keys = evict_r2_headroom(
        &mut tx,
        Some(blob),
        r2.config().max_bucket_bytes,
        r2.config().evict_ttl_secs,
    )
    .await?;
    let evicted_count = evicted_keys.len();

    tx.commit().await?;
    delete_r2_objects(r2, &evicted_keys).await;

    Ok(Json(StageCompleteResponse {
        staged: true,
        r2_key: meta.r2_key,
        byte_size: staged_byte_size,
        evicted_count,
    }))
}

/// `POST /blobs/presign-download` — validates pending delivery + live **Track** / `Cover Art` +
/// staged R2 object, sweeps TTL-expired staging, refreshes LRU timestamp, and mints a presigned `GET` URL.
pub async fn post_presign_download(
    State(state): State<AppState>,
    device: AuthenticatedDevice,
    Json(req): Json<PresignBlobRequest>,
) -> Result<Json<PresignDownloadResponse>, ServerError> {
    let r2 = require_r2(&state)?;
    let blob = BlobRef::new(req.blob_kind, &req.blob_id)?;
    enforce_rate_limit(&state, r2, device.device_id, PresignKind::Download)?;

    let mut tx = state.pool.begin().await?;
    let meta = load_live_blob_meta(&mut tx, blob).await?;

    let delivery_state = sqlx::query_scalar!(
        "SELECT state
         FROM blob_deliveries
         WHERE blob_kind = $1 AND blob_id = $2 AND device_id = $3",
        blob.kind.as_str(),
        blob.id,
        device.device_id,
    )
    .fetch_optional(&mut *tx)
    .await?;

    if delivery_state.as_deref() != Some("pending") {
        return Err(ServerError::conflict(
            "blob_not_pending",
            "blob is not pending delivery for calling Device",
        ));
    }

    let expired_keys = evict_ttl_expired(&mut tx, None, r2.config().evict_ttl_secs).await?;

    let staged = sqlx::query!(
        "UPDATE r2_staged_blobs
         SET last_accessed_at = now()
         WHERE blob_kind = $1 AND blob_id = $2
         RETURNING r2_key, byte_size",
        blob.kind.as_str(),
        blob.id,
    )
    .fetch_optional(&mut *tx)
    .await?;

    tx.commit().await?;
    delete_r2_objects(r2, &expired_keys).await;

    let staged = staged.ok_or_else(|| {
        ServerError::not_found("blob_not_staged", "blob is not currently staged in R2")
    })?;

    let presigned = r2.presign_get(&staged.r2_key, Utc::now())?;
    Ok(Json(PresignDownloadResponse {
        download_url: presigned.url,
        r2_key: staged.r2_key,
        byte_size: staged.byte_size.max(meta.byte_size),
        expires_in_secs: presigned.expires_in_secs,
    }))
}

/// `POST /blobs/ack` — records per-**Device** blob delivery receipts (`delivered` | `not_needed`)
/// and immediately deletes staged R2 objects once all active **Devices** have resolved them.
pub async fn post_blobs_ack(
    State(state): State<AppState>,
    device: AuthenticatedDevice,
    Json(req): Json<BlobsAckRequest>,
) -> Result<Json<BlobsAckResponse>, ServerError> {
    for item in &req.acks {
        BlobRef::new(item.blob_kind, &item.blob_id)?;
        if item.state == BlobDeliveryState::Pending {
            return Err(ServerError::bad_request(
                "invalid_ack_state",
                "POST /blobs/ack only accepts 'delivered' or 'not_needed'",
            ));
        }
    }

    let mut tx = state.pool.begin().await?;
    let mut updated = 0usize;
    let mut r2_keys_to_delete: Vec<String> = Vec::new();

    for item in &req.acks {
        let blob = BlobRef::new(item.blob_kind, &item.blob_id)?;
        let res = sqlx::query!(
            "INSERT INTO blob_deliveries (blob_kind, blob_id, device_id, state, updated_at)
             VALUES ($1, $2, $3, $4, now())
             ON CONFLICT (blob_kind, blob_id, device_id) DO UPDATE SET
                state = excluded.state,
                updated_at = now()",
            blob.kind.as_str(),
            blob.id,
            device.device_id,
            item.state.as_str(),
        )
        .execute(&mut *tx)
        .await?;
        updated += res.rows_affected() as usize;

        if !has_pending_active_device(&mut tx, blob).await? {
            let update = match blob.kind {
                BlobKind::Track => CatalogBlobUpdate::TrackDelivered,
                BlobKind::CoverArt => CatalogBlobUpdate::CoverArtKey(None),
            };
            sync_catalog_blob_state(&mut tx, blob, update).await?;

            if let Some(deleted_key) = sqlx::query_scalar!(
                "DELETE FROM r2_staged_blobs
                 WHERE blob_kind = $1 AND blob_id = $2
                 RETURNING r2_key",
                blob.kind.as_str(),
                blob.id,
            )
            .fetch_optional(&mut *tx)
            .await?
            {
                r2_keys_to_delete.push(deleted_key);
            }
        }
    }

    tx.commit().await?;

    if let Some(r2) = &state.r2 {
        delete_r2_objects(r2, &r2_keys_to_delete).await;
    }

    Ok(Json(BlobsAckResponse { updated }))
}

/// `POST /blobs/gc-cover-art` — deletes unreferenced **Cover Art** metadata, staged R2
/// tracking rows, and R2/RustFS objects while protecting any `cover_art_hash` referenced by
/// live `track_tags` or any unresolved `sync_conflicts` row.
pub async fn post_gc_cover_art(
    State(state): State<AppState>,
    _device: AuthenticatedDevice,
) -> Result<Json<CoverArtGcResponse>, ServerError> {
    let mut tx = state.pool.begin().await?;

    let unreferenced = sqlx::query!(
        "SELECT c.art_hash, c.r2_key
         FROM cover_art_blobs c
         WHERE NOT EXISTS (
             SELECT 1
             FROM track_tags tt
             JOIN tracks t ON t.track_id = tt.track_id
             WHERE tt.field_name = 'cover_art_hash'
               AND tt.field_value = c.art_hash
               AND t.deleted_at IS NULL
         )
         AND NOT EXISTS (
             SELECT 1
             FROM sync_conflicts sc
             WHERE sc.field_name = 'cover_art_hash'
               AND sc.resolved_at IS NULL
               AND (sc.winning_value = c.art_hash OR sc.losing_value = c.art_hash)
         )
         ORDER BY c.art_hash ASC
         FOR UPDATE",
    )
    .fetch_all(&mut *tx)
    .await?;

    let mut deleted_art_hashes = Vec::with_capacity(unreferenced.len());
    let mut r2_keys_to_delete = Vec::new();

    for row in unreferenced {
        if let Some(staged_key) = sqlx::query_scalar!(
            "DELETE FROM r2_staged_blobs
             WHERE blob_kind = 'cover_art' AND blob_id = $1
             RETURNING r2_key",
            row.art_hash,
        )
        .fetch_optional(&mut *tx)
        .await?
        {
            r2_keys_to_delete.push(staged_key);
        } else if let Some(r2_key) = row.r2_key {
            r2_keys_to_delete.push(r2_key);
        }

        sqlx::query!(
            "DELETE FROM blob_deliveries
             WHERE blob_kind = 'cover_art' AND blob_id = $1",
            row.art_hash,
        )
        .execute(&mut *tx)
        .await?;

        sqlx::query!(
            "DELETE FROM cover_art_blobs WHERE art_hash = $1",
            row.art_hash,
        )
        .execute(&mut *tx)
        .await?;

        deleted_art_hashes.push(row.art_hash);
    }

    tx.commit().await?;

    if let Some(r2) = &state.r2 {
        delete_r2_objects(r2, &r2_keys_to_delete).await;
    }

    Ok(Json(CoverArtGcResponse {
        deleted_art_hashes,
        deleted_r2_keys: r2_keys_to_delete,
    }))
}

fn require_r2(state: &AppState) -> Result<&R2Client, ServerError> {
    state.r2.as_ref().ok_or_else(|| {
        ServerError::service_unavailable(
            "r2_not_configured",
            "Cloudflare R2 staging is not configured on this server",
        )
    })
}

fn enforce_rate_limit(
    state: &AppState,
    r2: &R2Client,
    device_id: Uuid,
    kind: PresignKind,
) -> Result<(), ServerError> {
    let cfg = r2.config();
    state.presign_limiter.check_and_record(
        device_id,
        kind,
        cfg.presign_rate_limit,
        Duration::from_secs(cfg.presign_rate_window_secs),
    )
}

async fn load_live_blob_meta(
    tx: &mut Transaction<'_, Postgres>,
    blob: BlobRef<'_>,
) -> Result<LiveBlobMeta, ServerError> {
    match blob.kind {
        BlobKind::Track => {
            let track_id = Uuid::parse_str(blob.id).map_err(|_| {
                ServerError::bad_request("invalid_blob_id", "track blob_id must be a valid UUID")
            })?;
            let row = sqlx::query!(
                "SELECT byte_size, deleted_at FROM tracks WHERE track_id = $1",
                track_id,
            )
            .fetch_optional(&mut **tx)
            .await?
            .ok_or_else(|| ServerError::not_found("blob_not_found", "track not found"))?;
            if row.deleted_at.is_some() {
                return Err(ServerError::conflict(
                    "track_tombstoned",
                    "track has been tombstoned",
                ));
            }
            Ok(LiveBlobMeta {
                byte_size: row.byte_size,
                r2_key: blob_r2_key(BlobKind::Track, blob.id),
            })
        }
        BlobKind::CoverArt => {
            let row = sqlx::query!(
                "SELECT c.byte_size,
                        (
                            EXISTS (
                                SELECT 1
                                FROM track_tags tt
                                JOIN tracks t ON t.track_id = tt.track_id
                                WHERE tt.field_name = 'cover_art_hash'
                                  AND tt.field_value = c.art_hash
                                  AND t.deleted_at IS NULL
                            )
                            OR EXISTS (
                                SELECT 1
                                FROM sync_conflicts sc
                                WHERE sc.field_name = 'cover_art_hash'
                                  AND sc.resolved_at IS NULL
                                  AND (sc.winning_value = c.art_hash OR sc.losing_value = c.art_hash)
                            )
                        ) AS \"live_ref!\"
                 FROM cover_art_blobs c
                 WHERE c.art_hash = $1",
                blob.id,
            )
            .fetch_optional(&mut **tx)
            .await?
            .ok_or_else(|| ServerError::not_found("blob_not_found", "cover art not found"))?;
            if !row.live_ref {
                return Err(ServerError::conflict(
                    "cover_art_unreferenced",
                    "cover art is not referenced by any live Track or unresolved Sync Conflict",
                ));
            }
            Ok(LiveBlobMeta {
                byte_size: row.byte_size,
                r2_key: blob_r2_key(BlobKind::CoverArt, blob.id),
            })
        }
    }
}

async fn is_device_holding_blob(
    tx: &mut Transaction<'_, Postgres>,
    blob: BlobRef<'_>,
    device_id: Uuid,
) -> Result<bool, ServerError> {
    let held = sqlx::query_scalar!(
        "SELECT EXISTS (
            SELECT 1
            FROM blob_deliveries
            WHERE blob_kind = $1
              AND blob_id = $2
              AND device_id = $3
              AND state = 'delivered'
        ) AS \"held!\"",
        blob.kind.as_str(),
        blob.id,
        device_id,
    )
    .fetch_one(&mut **tx)
    .await?;
    Ok(held)
}

async fn has_pending_active_device(
    tx: &mut Transaction<'_, Postgres>,
    blob: BlobRef<'_>,
) -> Result<bool, ServerError> {
    if blob.kind == BlobKind::Track {
        let Ok(track_id) = Uuid::parse_str(blob.id) else {
            return Ok(false);
        };
        let is_live = sqlx::query_scalar!(
            "SELECT deleted_at IS NULL FROM tracks WHERE track_id = $1 FOR UPDATE",
            track_id,
        )
        .fetch_optional(&mut **tx)
        .await?
        .flatten()
        .unwrap_or(false);
        if !is_live {
            return Ok(false);
        }
    }

    let still_pending = sqlx::query_scalar!(
        "SELECT EXISTS (
            SELECT 1
            FROM devices d
            LEFT JOIN blob_deliveries bd
              ON bd.blob_kind = $1
             AND bd.blob_id = $2
             AND bd.device_id = d.device_id
            WHERE d.revoked_at IS NULL
              AND COALESCE(bd.state, 'pending') = 'pending'
        ) AS \"still_pending!\"",
        blob.kind.as_str(),
        blob.id,
    )
    .fetch_one(&mut **tx)
    .await?;
    Ok(still_pending)
}

async fn evict_ttl_expired(
    tx: &mut Transaction<'_, Postgres>,
    keep: Option<BlobRef<'_>>,
    evict_ttl_secs: i64,
) -> Result<Vec<String>, ServerError> {
    let keep_kind = keep.map(|b| b.kind.as_str()).unwrap_or("");
    let keep_id = keep.map(|b| b.id).unwrap_or("");
    let expired = sqlx::query!(
        "SELECT blob_kind, blob_id, r2_key
         FROM r2_staged_blobs
         WHERE staged_at < now() - ($1 * interval '1 second')
           AND NOT (blob_kind = $2 AND blob_id = $3)",
        evict_ttl_secs as f64,
        keep_kind,
        keep_id,
    )
    .fetch_all(&mut **tx)
    .await?;

    let mut evicted_keys = Vec::with_capacity(expired.len());
    for row in expired {
        let kind = BlobKind::parse(&row.blob_kind).ok_or_else(|| {
            ServerError::bad_request(
                "invalid_blob_kind",
                format!("unknown blob_kind in r2_staged_blobs: {}", row.blob_kind),
            )
        })?;
        evict_single_staged_row(
            tx,
            BlobRef {
                kind,
                id: &row.blob_id,
            },
        )
        .await?;
        evicted_keys.push(row.r2_key);
    }
    Ok(evicted_keys)
}

async fn evict_r2_headroom(
    tx: &mut Transaction<'_, Postgres>,
    keep: Option<BlobRef<'_>>,
    target_max_bytes: i64,
    evict_ttl_secs: i64,
) -> Result<Vec<String>, ServerError> {
    let mut evicted_keys = evict_ttl_expired(tx, keep, evict_ttl_secs).await?;

    let mut total_bytes = sqlx::query_scalar!(
        "SELECT COALESCE(SUM(byte_size), 0)::BIGINT AS \"total!\" FROM r2_staged_blobs"
    )
    .fetch_one(&mut **tx)
    .await?;

    if total_bytes > target_max_bytes {
        let keep_kind = keep.map(|b| b.kind.as_str()).unwrap_or("");
        let keep_id = keep.map(|b| b.id).unwrap_or("");
        let candidates = sqlx::query!(
            "SELECT blob_kind, blob_id, r2_key, byte_size
             FROM r2_staged_blobs
             WHERE NOT (blob_kind = $1 AND blob_id = $2)
             ORDER BY last_accessed_at ASC, staged_at ASC",
            keep_kind,
            keep_id,
        )
        .fetch_all(&mut **tx)
        .await?;

        for row in candidates {
            if total_bytes <= target_max_bytes {
                break;
            }
            let kind = BlobKind::parse(&row.blob_kind).ok_or_else(|| {
                ServerError::bad_request(
                    "invalid_blob_kind",
                    format!("unknown blob_kind in r2_staged_blobs: {}", row.blob_kind),
                )
            })?;
            evict_single_staged_row(
                tx,
                BlobRef {
                    kind,
                    id: &row.blob_id,
                },
            )
            .await?;
            total_bytes -= row.byte_size;
            evicted_keys.push(row.r2_key);
        }
    }

    Ok(evicted_keys)
}

async fn evict_single_staged_row(
    tx: &mut Transaction<'_, Postgres>,
    blob: BlobRef<'_>,
) -> Result<(), ServerError> {
    sqlx::query!(
        "DELETE FROM r2_staged_blobs WHERE blob_kind = $1 AND blob_id = $2",
        blob.kind.as_str(),
        blob.id,
    )
    .execute(&mut **tx)
    .await?;

    let update = match blob.kind {
        BlobKind::Track => CatalogBlobUpdate::TrackPending,
        BlobKind::CoverArt => CatalogBlobUpdate::CoverArtKey(None),
    };
    sync_catalog_blob_state(tx, blob, update).await
}

async fn sync_catalog_blob_state(
    tx: &mut Transaction<'_, Postgres>,
    blob: BlobRef<'_>,
    update: CatalogBlobUpdate<'_>,
) -> Result<(), ServerError> {
    match (blob.kind, update) {
        (BlobKind::Track, CatalogBlobUpdate::TrackStaged) => {
            if let Ok(track_id) = Uuid::parse_str(blob.id) {
                sqlx::query!(
                    "UPDATE tracks
                     SET blob_state = CASE WHEN blob_state = 'pending' THEN 'staged_r2' ELSE blob_state END
                     WHERE track_id = $1",
                    track_id,
                )
                .execute(&mut **tx)
                .await?;
            }
        }
        (BlobKind::Track, CatalogBlobUpdate::TrackPending) => {
            if let Ok(track_id) = Uuid::parse_str(blob.id) {
                sqlx::query!(
                    "UPDATE tracks
                     SET blob_state = CASE WHEN blob_state = 'staged_r2' THEN 'pending' ELSE blob_state END
                     WHERE track_id = $1",
                    track_id,
                )
                .execute(&mut **tx)
                .await?;
            }
        }
        (BlobKind::Track, CatalogBlobUpdate::TrackDelivered) => {
            if let Ok(track_id) = Uuid::parse_str(blob.id) {
                sqlx::query!(
                    "UPDATE tracks
                     SET blob_state = 'delivered'
                     WHERE track_id = $1 AND blob_state <> 'delivered'",
                    track_id,
                )
                .execute(&mut **tx)
                .await?;
            }
        }
        (BlobKind::CoverArt, CatalogBlobUpdate::CoverArtKey(r2_key)) => {
            sqlx::query!(
                "UPDATE cover_art_blobs SET r2_key = $2 WHERE art_hash = $1",
                blob.id,
                r2_key,
            )
            .execute(&mut **tx)
            .await?;
        }
        _ => {}
    }
    Ok(())
}

pub(crate) async fn cleanup_unneeded_staged_blobs(
    tx: &mut Transaction<'_, Postgres>,
) -> Result<Vec<String>, ServerError> {
    let staged = sqlx::query!("SELECT blob_kind, blob_id, r2_key FROM r2_staged_blobs")
        .fetch_all(&mut **tx)
        .await?;

    let mut r2_keys_to_delete = Vec::new();
    for row in staged {
        let Some(kind) = BlobKind::parse(&row.blob_kind) else {
            continue;
        };
        let blob = BlobRef {
            kind,
            id: &row.blob_id,
        };
        if !has_pending_active_device(tx, blob).await? {
            let update = match blob.kind {
                BlobKind::Track => CatalogBlobUpdate::TrackDelivered,
                BlobKind::CoverArt => CatalogBlobUpdate::CoverArtKey(None),
            };
            sync_catalog_blob_state(tx, blob, update).await?;
            if let Some(deleted_key) = sqlx::query_scalar!(
                "DELETE FROM r2_staged_blobs
                 WHERE blob_kind = $1 AND blob_id = $2
                 RETURNING r2_key",
                blob.kind.as_str(),
                blob.id,
            )
            .fetch_optional(&mut **tx)
            .await?
            {
                r2_keys_to_delete.push(deleted_key);
            }
        }
    }
    Ok(r2_keys_to_delete)
}

pub(crate) async fn delete_r2_objects(r2: &R2Client, keys: &[String]) {
    for key in keys {
        if let Err(err) = r2.delete_object(key).await {
            tracing::warn!(r2_key = %key, error = %err, "failed deleting staged R2 object");
        }
    }
}
