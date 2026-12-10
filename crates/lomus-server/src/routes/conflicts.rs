use crate::AppState;
use crate::auth::AuthenticatedDevice;
use crate::error::ServerError;
use crate::routes::catalog::{append_changelog, map_case_collision};
use axum::Json;
use axum::extract::{Path, State};
use chrono::{DateTime, Duration, Utc};
use lomus_core::{
    AppliedMutation, CONFLICT_PRUNE_DAYS, CatalogEntityType, ConflictKind, ConflictResolution,
    MutationOp, Playlist, PruneConflictsResponse, ResolveConflictRequest, ResolveConflictResponse,
    SyncConflict, Track, TrackTag, validate_track_tag_field,
};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

fn truncate_micros(dt: DateTime<Utc>) -> DateTime<Utc> {
    DateTime::from_timestamp_micros(dt.timestamp_micros()).unwrap_or(dt)
}

async fn prune_resolved_tx(
    tx: &mut Transaction<'_, Postgres>,
    now: DateTime<Utc>,
) -> Result<u64, ServerError> {
    let cutoff = now - Duration::days(CONFLICT_PRUNE_DAYS);
    let res = sqlx::query!(
        "DELETE FROM sync_conflicts
         WHERE resolved_at IS NOT NULL AND resolved_at < $1",
        cutoff,
    )
    .execute(&mut **tx)
    .await?;
    Ok(res.rows_affected())
}

/// `POST /conflicts/{id}/resolve` — resolves a `sync_conflicts` entry via `Accept Winner`
/// or `Revert to Overwritten Value` (publishing the losing value as a new LWW edit) and
/// prunes resolved conflicts older than 30 days.
pub async fn post_resolve_conflict(
    State(state): State<AppState>,
    device: AuthenticatedDevice,
    Path(conflict_id): Path<Uuid>,
    Json(req): Json<ResolveConflictRequest>,
) -> Result<Json<ResolveConflictResponse>, ServerError> {
    let server_now = truncate_micros(Utc::now());
    let mut tx = state.pool.begin().await?;

    let row = sqlx::query!(
        "SELECT conflict_id, conflict_kind, entity_type, entity_id, track_id, playlist_id,
                field_name, winning_value, winning_edited_at, winning_device_id,
                losing_value, losing_edited_at, losing_device_id,
                created_at, resolved_at, resolution, resolved_by
         FROM sync_conflicts
         WHERE conflict_id = $1
         FOR UPDATE",
        conflict_id,
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| ServerError::not_found("conflict_not_found", "sync conflict not found"))?;

    let conflict_kind = ConflictKind::parse(&row.conflict_kind).ok_or_else(|| {
        ServerError::bad_request("invalid_conflict", "unknown conflict_kind in database")
    })?;
    let entity_type = CatalogEntityType::parse(&row.entity_type).ok_or_else(|| {
        ServerError::bad_request("invalid_conflict", "unknown entity_type in database")
    })?;
    let existing_resolution = row
        .resolution
        .as_deref()
        .and_then(ConflictResolution::parse);

    if row.resolved_at.is_some() {
        if existing_resolution == Some(req.action) {
            let pruned_count = prune_resolved_tx(&mut tx, server_now).await?;
            tx.commit().await?;
            return Ok(Json(ResolveConflictResponse {
                conflict: SyncConflict {
                    conflict_id: row.conflict_id,
                    conflict_kind,
                    entity_type,
                    entity_id: row.entity_id,
                    track_id: row.track_id,
                    playlist_id: row.playlist_id,
                    field_name: row.field_name,
                    winning_value: row.winning_value,
                    winning_edited_at: row.winning_edited_at,
                    winning_device_id: row.winning_device_id,
                    losing_value: row.losing_value,
                    losing_edited_at: row.losing_edited_at,
                    losing_device_id: row.losing_device_id,
                    created_at: row.created_at,
                    resolved_at: row.resolved_at,
                    resolution: existing_resolution,
                    resolved_by: row.resolved_by,
                },
                applied_mutation: None,
                pruned_count,
            }));
        }
        return Err(ServerError::conflict(
            "conflict_already_resolved",
            "sync conflict has already been resolved with a different action",
        ));
    }

    let applied_mutation = match req.action {
        ConflictResolution::AcceptWinner => None,
        ConflictResolution::RevertToOverwritten => Some(
            publish_reverted_value(
                &mut tx,
                device.device_id,
                server_now,
                entity_type,
                &row.entity_id,
                row.track_id,
                row.playlist_id,
                &row.field_name,
                row.losing_value.as_deref(),
            )
            .await?,
        ),
    };

    let updated = sqlx::query!(
        "UPDATE sync_conflicts
         SET resolved_at = $2,
             resolution = $3,
             resolved_by = $4
         WHERE conflict_id = $1
         RETURNING conflict_id, conflict_kind, entity_type, entity_id, track_id, playlist_id,
                   field_name, winning_value, winning_edited_at, winning_device_id,
                   losing_value, losing_edited_at, losing_device_id,
                   created_at, resolved_at, resolution, resolved_by",
        conflict_id,
        server_now,
        req.action.as_str(),
        device.device_id,
    )
    .fetch_one(&mut *tx)
    .await?;

    let conflict = SyncConflict {
        conflict_id: updated.conflict_id,
        conflict_kind,
        entity_type,
        entity_id: updated.entity_id,
        track_id: updated.track_id,
        playlist_id: updated.playlist_id,
        field_name: updated.field_name,
        winning_value: updated.winning_value,
        winning_edited_at: updated.winning_edited_at,
        winning_device_id: updated.winning_device_id,
        losing_value: updated.losing_value,
        losing_edited_at: updated.losing_edited_at,
        losing_device_id: updated.losing_device_id,
        created_at: updated.created_at,
        resolved_at: updated.resolved_at,
        resolution: updated
            .resolution
            .as_deref()
            .and_then(ConflictResolution::parse),
        resolved_by: updated.resolved_by,
    };

    let conflict_payload = serde_json::to_value(&conflict)?;
    append_changelog(
        &mut tx,
        CatalogEntityType::SyncConflict,
        &conflict.conflict_id.to_string(),
        MutationOp::Upsert,
        &conflict_payload,
        device.device_id,
    )
    .await?;

    let pruned_count = prune_resolved_tx(&mut tx, server_now).await?;
    tx.commit().await?;

    Ok(Json(ResolveConflictResponse {
        conflict,
        applied_mutation,
        pruned_count,
    }))
}

/// `POST /conflicts/prune` — prunes resolved `sync_conflicts` older than 30 days.
pub async fn post_prune_conflicts(
    State(state): State<AppState>,
    _device: AuthenticatedDevice,
) -> Result<Json<PruneConflictsResponse>, ServerError> {
    let server_now = truncate_micros(Utc::now());
    let mut tx = state.pool.begin().await?;
    let pruned_count = prune_resolved_tx(&mut tx, server_now).await?;
    tx.commit().await?;
    Ok(Json(PruneConflictsResponse { pruned_count }))
}

#[allow(clippy::too_many_arguments)]
async fn publish_reverted_value(
    tx: &mut Transaction<'_, Postgres>,
    device_id: Uuid,
    server_now: DateTime<Utc>,
    entity_type: CatalogEntityType,
    entity_id: &str,
    track_id: Option<Uuid>,
    playlist_id: Option<Uuid>,
    field_name: &str,
    losing_value: Option<&str>,
) -> Result<AppliedMutation, ServerError> {
    match entity_type {
        CatalogEntityType::TrackTag => {
            let tid = track_id.ok_or_else(|| {
                ServerError::bad_request("invalid_conflict", "track_tag conflict missing track_id")
            })?;
            if let Err(msg) = validate_track_tag_field(field_name, losing_value) {
                return Err(ServerError::bad_request("invalid_tag_field", msg));
            }
            let row = sqlx::query!(
                "INSERT INTO track_tags (track_id, field_name, field_value, edited_at, edited_by, version)
                 VALUES ($1, $2, $3, $4, $5, 1)
                 ON CONFLICT (track_id, field_name) DO UPDATE SET
                    field_value = EXCLUDED.field_value,
                    edited_at = EXCLUDED.edited_at,
                    edited_by = EXCLUDED.edited_by,
                    version = track_tags.version + 1
                 RETURNING track_id, field_name, field_value, edited_at, edited_by, version",
                tid,
                field_name,
                losing_value,
                server_now,
                device_id,
            )
            .fetch_one(&mut **tx)
            .await?;

            if field_name == "cover_art_hash"
                && let Some(art_hash) = losing_value
            {
                sqlx::query!(
                    "INSERT INTO blob_deliveries (blob_kind, blob_id, device_id, state, updated_at)
                     SELECT 'cover_art', $1, d.device_id, 'pending', now()
                     FROM devices d
                     WHERE d.revoked_at IS NULL
                     ON CONFLICT (blob_kind, blob_id, device_id) DO UPDATE SET
                        state = CASE
                            WHEN blob_deliveries.state = 'delivered' THEN 'delivered'
                            ELSE 'pending'
                        END,
                        updated_at = now()",
                    art_hash,
                )
                .execute(&mut **tx)
                .await?;
            }

            let out = TrackTag {
                track_id: row.track_id,
                field_name: row.field_name,
                field_value: row.field_value,
                edited_at: row.edited_at,
                edited_by: row.edited_by,
                version: row.version,
            };
            let payload = serde_json::to_value(&out)?;
            let seq = append_changelog(
                tx,
                CatalogEntityType::TrackTag,
                entity_id,
                MutationOp::Upsert,
                &payload,
                device_id,
            )
            .await?;
            Ok(AppliedMutation {
                entity_type: CatalogEntityType::TrackTag,
                entity_id: entity_id.to_string(),
                seq,
                new_version: out.version,
            })
        }
        CatalogEntityType::Track => {
            let tid = track_id.ok_or_else(|| {
                ServerError::bad_request("invalid_conflict", "track conflict missing track_id")
            })?;
            let filename = losing_value.ok_or_else(|| {
                ServerError::bad_request(
                    "invalid_conflict",
                    "cannot revert canonical_filename to NULL",
                )
            })?;
            let row = sqlx::query!(
                "UPDATE tracks
                 SET canonical_filename = $2,
                     filename_edited_at = $3,
                     filename_edited_by = $4,
                     version = version + 1
                 WHERE track_id = $1
                 RETURNING track_id, codec, stream_hash, byte_size, duration_ms, sample_rate_hz,
                           channels, bit_depth, canonical_filename, filename_edited_at, filename_edited_by,
                           blob_state, date_added, version, deleted_at, deleted_by",
                tid,
                filename,
                server_now,
                device_id,
            )
            .fetch_optional(&mut **tx)
            .await
            .map_err(|err| map_case_collision(err, CatalogEntityType::Track, entity_id, filename))?
            .ok_or_else(|| ServerError::not_found("track_not_found", "track not found"))?;

            let out = Track {
                track_id: row.track_id,
                codec: row.codec,
                stream_hash: row.stream_hash,
                byte_size: row.byte_size,
                duration_ms: row.duration_ms,
                sample_rate_hz: row.sample_rate_hz,
                channels: row.channels,
                bit_depth: row.bit_depth,
                canonical_filename: row.canonical_filename,
                filename_edited_at: row.filename_edited_at,
                filename_edited_by: row.filename_edited_by,
                blob_state: row.blob_state,
                date_added: row.date_added,
                version: row.version,
                deleted_at: row.deleted_at,
                deleted_by: row.deleted_by,
            };
            let payload = serde_json::to_value(&out)?;
            let seq = append_changelog(
                tx,
                CatalogEntityType::Track,
                entity_id,
                MutationOp::Upsert,
                &payload,
                device_id,
            )
            .await?;
            Ok(AppliedMutation {
                entity_type: CatalogEntityType::Track,
                entity_id: entity_id.to_string(),
                seq,
                new_version: out.version,
            })
        }
        CatalogEntityType::Playlist => {
            let pid = playlist_id.ok_or_else(|| {
                ServerError::bad_request(
                    "invalid_conflict",
                    "playlist conflict missing playlist_id",
                )
            })?;
            let name = losing_value.ok_or_else(|| {
                ServerError::bad_request("invalid_conflict", "cannot revert playlist name to NULL")
            })?;
            let row = sqlx::query!(
                "UPDATE playlists
                 SET name = $2,
                     name_edited_at = $3,
                     name_edited_by = $4,
                     version = version + 1
                 WHERE playlist_id = $1
                 RETURNING playlist_id, name, name_edited_at, name_edited_by, version, deleted_at, deleted_by",
                pid,
                name,
                server_now,
                device_id,
            )
            .fetch_optional(&mut **tx)
            .await
            .map_err(|err| map_case_collision(err, CatalogEntityType::Playlist, entity_id, name))?
            .ok_or_else(|| ServerError::not_found("playlist_not_found", "playlist not found"))?;

            let out = Playlist {
                playlist_id: row.playlist_id,
                name: row.name,
                name_edited_at: row.name_edited_at,
                name_edited_by: row.name_edited_by,
                version: row.version,
                deleted_at: row.deleted_at,
                deleted_by: row.deleted_by,
            };
            let payload = serde_json::to_value(&out)?;
            let seq = append_changelog(
                tx,
                CatalogEntityType::Playlist,
                entity_id,
                MutationOp::Upsert,
                &payload,
                device_id,
            )
            .await?;
            Ok(AppliedMutation {
                entity_type: CatalogEntityType::Playlist,
                entity_id: entity_id.to_string(),
                seq,
                new_version: out.version,
            })
        }
        _ => Err(ServerError::bad_request(
            "unsupported_conflict_entity",
            "cannot revert unsupported entity_type",
        )),
    }
}
