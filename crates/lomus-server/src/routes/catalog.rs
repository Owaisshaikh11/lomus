use crate::AppState;
use crate::auth::AuthenticatedDevice;
use crate::error::ServerError;
use axum::Json;
use axum::extract::{Query, State};
use chrono::{DateTime, Duration, Utc};
use lomus_core::{
    AppliedMutation, BlobKind, CONFLICT_PRUNE_DAYS, CatalogDeltaEntry, CatalogDeltasResponse,
    CatalogEntityType, CatalogMutationsRequest, CatalogMutationsResponse, ConflictKind,
    ConflictResolution, CoverArtBlob, DEFAULT_MAX_CLOCK_SKEW_SECS, MutationOp, Playlist,
    PlaylistMembership, SyncConflict, Track, TrackTag, truncate_utc_micros,
    validate_track_tag_field,
};
use serde::{Deserialize, Serialize};
use sqlx::{Postgres, Transaction};
use std::cmp::Ordering;
use uuid::Uuid;

enum LwwOutcome<T> {
    Applied {
        payload: T,
        new_version: i64,
        conflict: Option<SyncConflict>,
    },
    KeptExisting {
        existing_version: i64,
        conflict: Option<SyncConflict>,
    },
}

impl<T: Serialize> LwwOutcome<T> {
    fn into_json(self) -> Result<LwwOutcome<serde_json::Value>, ServerError> {
        match self {
            Self::Applied {
                payload,
                new_version,
                conflict,
            } => Ok(LwwOutcome::Applied {
                payload: serde_json::to_value(&payload)?,
                new_version,
                conflict,
            }),
            Self::KeptExisting {
                existing_version,
                conflict,
            } => Ok(LwwOutcome::KeptExisting {
                existing_version,
                conflict,
            }),
        }
    }
}

fn clamp_edited_at(incoming: DateTime<Utc>, server_now: DateTime<Utc>) -> DateTime<Utc> {
    let min_ts = server_now - Duration::days(CONFLICT_PRUNE_DAYS);
    let max_ts = server_now + Duration::seconds(DEFAULT_MAX_CLOCK_SKEW_SECS);
    // Postgres TIMESTAMPTZ has microsecond precision; truncate before comparing so
    // equal-timestamp tie-breaking is never skewed by sub-microsecond nanoseconds.
    truncate_utc_micros(incoming.clamp(min_ts, max_ts))
}

fn lww_incoming_wins(
    incoming_ts: DateTime<Utc>,
    incoming_device: Uuid,
    existing_ts: DateTime<Utc>,
    existing_device: Uuid,
) -> bool {
    match incoming_ts.cmp(&existing_ts) {
        Ordering::Greater => true,
        Ordering::Less => false,
        Ordering::Equal => incoming_device.to_string() > existing_device.to_string(),
    }
}

struct LwwConflictSide {
    value: Option<String>,
    edited_at: DateTime<Utc>,
    device_id: Uuid,
}

struct LwwConflictTarget<'a> {
    entity_type: CatalogEntityType,
    entity_id: String,
    track_id: Option<Uuid>,
    playlist_id: Option<Uuid>,
    field_name: &'a str,
}

fn make_lww_conflict(
    target: LwwConflictTarget<'_>,
    winner: LwwConflictSide,
    loser: LwwConflictSide,
    created_at: DateTime<Utc>,
) -> SyncConflict {
    SyncConflict {
        conflict_id: Uuid::new_v4(),
        conflict_kind: ConflictKind::LwwCollision,
        entity_type: target.entity_type,
        entity_id: target.entity_id,
        track_id: target.track_id,
        playlist_id: target.playlist_id,
        field_name: target.field_name.to_string(),
        winning_value: winner.value,
        winning_edited_at: Some(winner.edited_at),
        winning_device_id: Some(winner.device_id),
        losing_value: loser.value,
        losing_edited_at: Some(loser.edited_at),
        losing_device_id: Some(loser.device_id),
        created_at,
        resolved_at: None,
        resolution: None,
        resolved_by: None,
    }
}

pub(crate) struct SyncConflictRow {
    pub conflict_id: Uuid,
    pub conflict_kind: String,
    pub entity_type: String,
    pub entity_id: String,
    pub track_id: Option<Uuid>,
    pub playlist_id: Option<Uuid>,
    pub field_name: String,
    pub winning_value: Option<String>,
    pub winning_edited_at: Option<DateTime<Utc>>,
    pub winning_device_id: Option<Uuid>,
    pub losing_value: Option<String>,
    pub losing_edited_at: Option<DateTime<Utc>>,
    pub losing_device_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub resolved_at: Option<DateTime<Utc>>,
    pub resolution: Option<String>,
    pub resolved_by: Option<Uuid>,
}

impl SyncConflictRow {
    pub(crate) fn into_sync_conflict(self) -> Result<SyncConflict, ServerError> {
        let conflict_kind = ConflictKind::parse(&self.conflict_kind).ok_or_else(|| {
            ServerError::bad_request("invalid_conflict", "unknown conflict_kind in catalog")
        })?;
        let entity_type = CatalogEntityType::parse(&self.entity_type).ok_or_else(|| {
            ServerError::bad_request("invalid_conflict", "unknown entity_type in catalog")
        })?;
        let resolution = self
            .resolution
            .as_deref()
            .and_then(ConflictResolution::parse);
        Ok(SyncConflict {
            conflict_id: self.conflict_id,
            conflict_kind,
            entity_type,
            entity_id: self.entity_id,
            track_id: self.track_id,
            playlist_id: self.playlist_id,
            field_name: self.field_name,
            winning_value: self.winning_value,
            winning_edited_at: self.winning_edited_at,
            winning_device_id: self.winning_device_id,
            losing_value: self.losing_value,
            losing_edited_at: self.losing_edited_at,
            losing_device_id: self.losing_device_id,
            created_at: self.created_at,
            resolved_at: self.resolved_at,
            resolution,
            resolved_by: self.resolved_by,
        })
    }
}

pub(crate) async fn append_changelog(
    tx: &mut Transaction<'_, Postgres>,
    entity_type: CatalogEntityType,
    entity_id: &str,
    op: MutationOp,
    payload: &serde_json::Value,
    origin_device_id: Uuid,
) -> Result<i64, ServerError> {
    let seq = sqlx::query_scalar!(
        "INSERT INTO catalog_changelog (entity_type, entity_id, op, payload, origin_device_id)
         VALUES ($1, $2, $3, $4, $5)
         RETURNING seq",
        entity_type.as_str(),
        entity_id,
        op.as_str(),
        payload,
        origin_device_id,
    )
    .fetch_one(&mut **tx)
    .await?;
    Ok(seq)
}

pub(crate) async fn insert_or_update_sync_conflict(
    tx: &mut Transaction<'_, Postgres>,
    conflict: &SyncConflict,
) -> Result<SyncConflict, ServerError> {
    let row = sqlx::query_as!(
        SyncConflictRow,
        "INSERT INTO sync_conflicts (
            conflict_id, conflict_kind, entity_type, entity_id, track_id, playlist_id,
            field_name, winning_value, winning_edited_at, winning_device_id,
            losing_value, losing_edited_at, losing_device_id,
            created_at, resolved_at, resolution, resolved_by
         ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17)
         ON CONFLICT (conflict_id) DO UPDATE SET
            resolved_at = COALESCE(EXCLUDED.resolved_at, sync_conflicts.resolved_at),
            resolution = COALESCE(EXCLUDED.resolution, sync_conflicts.resolution),
            resolved_by = COALESCE(EXCLUDED.resolved_by, sync_conflicts.resolved_by)
         RETURNING conflict_id, conflict_kind, entity_type, entity_id, track_id, playlist_id,
                   field_name, winning_value, winning_edited_at, winning_device_id,
                   losing_value, losing_edited_at, losing_device_id,
                   created_at, resolved_at, resolution, resolved_by",
        conflict.conflict_id,
        conflict.conflict_kind.as_str(),
        conflict.entity_type.as_str(),
        conflict.entity_id,
        conflict.track_id,
        conflict.playlist_id,
        conflict.field_name,
        conflict.winning_value,
        conflict.winning_edited_at,
        conflict.winning_device_id,
        conflict.losing_value,
        conflict.losing_edited_at,
        conflict.losing_device_id,
        conflict.created_at,
        conflict.resolved_at,
        conflict.resolution.map(|r| r.as_str().to_string()),
        conflict.resolved_by,
    )
    .fetch_one(&mut **tx)
    .await?;
    row.into_sync_conflict()
}

async fn persist_conflict_and_changelog(
    tx: &mut Transaction<'_, Postgres>,
    conflict: &SyncConflict,
    origin_device_id: Uuid,
) -> Result<i64, ServerError> {
    let persisted = insert_or_update_sync_conflict(tx, conflict).await?;
    let conflict_payload = serde_json::to_value(&persisted)?;
    append_changelog(
        tx,
        CatalogEntityType::SyncConflict,
        &persisted.conflict_id.to_string(),
        MutationOp::Upsert,
        &conflict_payload,
        origin_device_id,
    )
    .await
}

#[derive(Debug, Deserialize)]
pub struct DeltasQuery {
    pub since_seq: Option<i64>,
}

/// `POST /catalog/mutations` — applies an idempotent batch of **Catalog** mutations.
pub async fn post_mutations(
    State(state): State<AppState>,
    device: AuthenticatedDevice,
    Json(req): Json<CatalogMutationsRequest>,
) -> Result<Json<CatalogMutationsResponse>, ServerError> {
    if req.mutations.is_empty() {
        return Err(ServerError::bad_request(
            "empty_mutations",
            "mutations list must not be empty",
        ));
    }

    let mut tx = state.pool.begin().await?;

    if let Some(existing) = sqlx::query!(
        "SELECT device_id, response_payload FROM idempotency_keys WHERE idempotency_key = $1",
        req.idempotency_key
    )
    .fetch_optional(&mut *tx)
    .await?
    {
        if existing.device_id != device.device_id {
            return Err(ServerError::conflict(
                "idempotency_key_conflict",
                "idempotency_key belongs to another device",
            ));
        }
        let cached: CatalogMutationsResponse = serde_json::from_value(existing.response_payload)?;
        tx.commit().await?;
        return Ok(Json(cached));
    }

    let server_now = Utc::now();
    let mut applied = Vec::with_capacity(req.mutations.len());

    for item in &req.mutations {
        if item.op != MutationOp::Upsert {
            return Err(ServerError::bad_request(
                "unsupported_op",
                "only upsert mutations are supported in this endpoint",
            ));
        }

        let outcome: LwwOutcome<serde_json::Value> = match item.entity_type {
            CatalogEntityType::Playlist => {
                let mut playlist: Playlist = serde_json::from_value(item.payload.clone())?;
                if playlist.playlist_id.to_string() != item.entity_id {
                    return Err(ServerError::bad_request(
                        "entity_id_mismatch",
                        "playlist entity_id does not match payload.playlist_id",
                    ));
                }
                apply_playlist_upsert(
                    &mut tx,
                    device.device_id,
                    item.base_version,
                    server_now,
                    &mut playlist,
                )
                .await?
                .into_json()?
            }
            CatalogEntityType::Track => {
                let mut track: Track = serde_json::from_value(item.payload.clone())?;
                if track.track_id.to_string() != item.entity_id {
                    return Err(ServerError::bad_request(
                        "entity_id_mismatch",
                        "track entity_id does not match payload.track_id",
                    ));
                }
                apply_track_upsert(
                    &mut tx,
                    device.device_id,
                    item.base_version,
                    server_now,
                    &mut track,
                )
                .await?
                .into_json()?
            }
            CatalogEntityType::PlaylistMembership => {
                let mut membership: PlaylistMembership =
                    serde_json::from_value(item.payload.clone())?;
                if format!("{}:{}", membership.playlist_id, membership.track_id) != item.entity_id {
                    return Err(ServerError::bad_request(
                        "entity_id_mismatch",
                        "playlist_membership entity_id must be '<playlist_id>:<track_id>'",
                    ));
                }
                apply_membership_upsert(
                    &mut tx,
                    device.device_id,
                    item.base_version,
                    &mut membership,
                )
                .await?
            }
            CatalogEntityType::TrackTag => {
                let mut tag: TrackTag = serde_json::from_value(item.payload.clone())?;
                if format!("{}:{}", tag.track_id, tag.field_name) != item.entity_id {
                    return Err(ServerError::bad_request(
                        "entity_id_mismatch",
                        "track_tag entity_id must be '<track_id>:<field_name>'",
                    ));
                }
                if let Err(msg) =
                    validate_track_tag_field(&tag.field_name, tag.field_value.as_deref())
                {
                    return Err(ServerError::bad_request("invalid_tag_field", msg));
                }
                apply_track_tag_upsert(
                    &mut tx,
                    device.device_id,
                    item.base_version,
                    server_now,
                    &mut tag,
                )
                .await?
                .into_json()?
            }
            CatalogEntityType::CoverArt => {
                let art: CoverArtBlob = serde_json::from_value(item.payload.clone())?;
                if art.art_hash != item.entity_id {
                    return Err(ServerError::bad_request(
                        "entity_id_mismatch",
                        "cover_art entity_id does not match payload.art_hash",
                    ));
                }
                if art.byte_size <= 0 {
                    return Err(ServerError::bad_request(
                        "invalid_cover_art",
                        "cover_art byte_size must be positive",
                    ));
                }
                let updated = apply_cover_art_upsert(&mut tx, device.device_id, &art).await?;
                LwwOutcome::Applied {
                    payload: serde_json::to_value(&updated)?,
                    new_version: 1,
                    conflict: None,
                }
            }
            CatalogEntityType::SyncConflict => {
                let conflict: SyncConflict = serde_json::from_value(item.payload.clone())?;
                if conflict.conflict_id.to_string() != item.entity_id {
                    return Err(ServerError::bad_request(
                        "entity_id_mismatch",
                        "sync_conflict entity_id does not match payload.conflict_id",
                    ));
                }
                let persisted = insert_or_update_sync_conflict(&mut tx, &conflict).await?;
                LwwOutcome::Applied {
                    payload: serde_json::to_value(&persisted)?,
                    new_version: 1,
                    conflict: None,
                }
            }
        };

        let (seq, new_version) = match outcome {
            LwwOutcome::Applied {
                payload,
                new_version,
                conflict,
            } => {
                let seq = append_changelog(
                    &mut tx,
                    item.entity_type,
                    &item.entity_id,
                    item.op,
                    &payload,
                    device.device_id,
                )
                .await?;
                if let Some(conflict) = conflict {
                    persist_conflict_and_changelog(&mut tx, &conflict, device.device_id).await?;
                }
                (seq, new_version)
            }
            LwwOutcome::KeptExisting {
                existing_version,
                conflict,
            } => {
                let seq = if let Some(conflict) = conflict {
                    persist_conflict_and_changelog(&mut tx, &conflict, device.device_id).await?
                } else {
                    sqlx::query_scalar!("SELECT COALESCE(MAX(seq), 0) FROM catalog_changelog")
                        .fetch_one(&mut *tx)
                        .await?
                        .unwrap_or(0)
                };
                (seq, existing_version)
            }
        };

        applied.push(AppliedMutation {
            entity_type: item.entity_type,
            entity_id: item.entity_id.clone(),
            seq,
            new_version,
        });
    }

    let batch_seq = applied.last().map(|a| a.seq).unwrap_or(0);
    let response = CatalogMutationsResponse { batch_seq, applied };
    let response_json = serde_json::to_value(&response)?;

    sqlx::query!(
        "INSERT INTO idempotency_keys (idempotency_key, device_id, response_seq, response_payload)
         VALUES ($1, $2, $3, $4)",
        req.idempotency_key,
        device.device_id,
        batch_seq,
        response_json,
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "UPDATE device_sync_state SET last_sync_at = now() WHERE device_id = $1",
        device.device_id,
    )
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    Ok(Json(response))
}

/// `GET /catalog/deltas?since_seq=<n>` — returns ordered changelog entries after `since_seq`.
pub async fn get_deltas(
    State(state): State<AppState>,
    device: AuthenticatedDevice,
    Query(query): Query<DeltasQuery>,
) -> Result<Json<CatalogDeltasResponse>, ServerError> {
    let since_seq = query.since_seq.unwrap_or(0).max(0);

    let mut tx = state.pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *tx)
        .await?;

    let current_seq =
        sqlx::query_scalar!("SELECT COALESCE(MAX(seq), 0) AS \"seq!\" FROM catalog_changelog")
            .fetch_one(&mut *tx)
            .await?;

    let rows = sqlx::query!(
        "SELECT seq, entity_type, entity_id, op, payload, origin_device_id, created_at
         FROM catalog_changelog
         WHERE seq > $1
         ORDER BY seq ASC",
        since_seq
    )
    .fetch_all(&mut *tx)
    .await?;

    // Only advance server-side last_pulled_seq up to `since_seq`, which the Device already persisted.
    sqlx::query!(
        "UPDATE device_sync_state
         SET last_pulled_seq = GREATEST(last_pulled_seq, $2),
             last_sync_at = now()
         WHERE device_id = $1",
        device.device_id,
        since_seq,
    )
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    let mut deltas = Vec::with_capacity(rows.len());
    for row in rows {
        let entity_type = CatalogEntityType::parse(&row.entity_type).ok_or_else(|| {
            ServerError::bad_request(
                "invalid_changelog",
                format!("unknown entity_type: {}", row.entity_type),
            )
        })?;
        let op = MutationOp::parse(&row.op).ok_or_else(|| {
            ServerError::bad_request("invalid_changelog", format!("unknown op: {}", row.op))
        })?;
        deltas.push(CatalogDeltaEntry {
            seq: row.seq,
            entity_type,
            entity_id: row.entity_id,
            op,
            payload: row.payload,
            origin_device_id: row.origin_device_id,
            created_at: row.created_at,
        });
    }

    Ok(Json(CatalogDeltasResponse {
        current_seq,
        deltas,
    }))
}

async fn apply_playlist_upsert(
    tx: &mut Transaction<'_, Postgres>,
    device_id: Uuid,
    base_version: i64,
    server_now: DateTime<Utc>,
    playlist: &mut Playlist,
) -> Result<LwwOutcome<Playlist>, ServerError> {
    let clamped_ts = clamp_edited_at(playlist.name_edited_at, server_now);

    let existing = sqlx::query!(
        "SELECT playlist_id, name, name_edited_at, name_edited_by, version, deleted_at, deleted_by
         FROM playlists
         WHERE playlist_id = $1
         FOR UPDATE",
        playlist.playlist_id,
    )
    .fetch_optional(&mut **tx)
    .await?;

    let Some(existing) = existing else {
        if base_version != 0 {
            return Err(ServerError::conflict(
                "version_conflict",
                "playlist base_version mismatch",
            ));
        }
        let row = sqlx::query!(
            "INSERT INTO playlists (playlist_id, name, name_edited_at, name_edited_by, version)
             VALUES ($1, $2, $3, $4, 1)
             RETURNING playlist_id, name, name_edited_at, name_edited_by, version, deleted_at, deleted_by",
            playlist.playlist_id,
            playlist.name,
            clamped_ts,
            device_id,
        )
        .fetch_one(&mut **tx)
        .await
        .map_err(|err| {
            map_case_collision(
                err,
                CatalogEntityType::Playlist,
                &playlist.playlist_id.to_string(),
                &playlist.name,
            )
        })?;

        return Ok(LwwOutcome::Applied {
            payload: Playlist {
                playlist_id: row.playlist_id,
                name: row.name,
                name_edited_at: row.name_edited_at,
                name_edited_by: row.name_edited_by,
                version: row.version,
                deleted_at: row.deleted_at,
                deleted_by: row.deleted_by,
            },
            new_version: row.version,
            conflict: None,
        });
    };

    if base_version == existing.version {
        let row = sqlx::query!(
            "UPDATE playlists
             SET name = $2,
                 name_edited_at = $3,
                 name_edited_by = $4,
                 version = version + 1,
                 deleted_at = NULL,
                 deleted_by = NULL
             WHERE playlist_id = $1
             RETURNING playlist_id, name, name_edited_at, name_edited_by, version, deleted_at, deleted_by",
            playlist.playlist_id,
            playlist.name,
            clamped_ts,
            device_id,
        )
        .fetch_one(&mut **tx)
        .await
        .map_err(|err| {
            map_case_collision(
                err,
                CatalogEntityType::Playlist,
                &playlist.playlist_id.to_string(),
                &playlist.name,
            )
        })?;

        return Ok(LwwOutcome::Applied {
            payload: Playlist {
                playlist_id: row.playlist_id,
                name: row.name,
                name_edited_at: row.name_edited_at,
                name_edited_by: row.name_edited_by,
                version: row.version,
                deleted_at: row.deleted_at,
                deleted_by: row.deleted_by,
            },
            new_version: row.version,
            conflict: None,
        });
    }

    if playlist.name == existing.name {
        return Ok(LwwOutcome::KeptExisting {
            existing_version: existing.version,
            conflict: None,
        });
    }

    if lww_incoming_wins(
        clamped_ts,
        device_id,
        existing.name_edited_at,
        existing.name_edited_by,
    ) {
        let row = sqlx::query!(
            "UPDATE playlists
             SET name = $2,
                 name_edited_at = $3,
                 name_edited_by = $4,
                 version = version + 1,
                 deleted_at = NULL,
                 deleted_by = NULL
             WHERE playlist_id = $1
             RETURNING playlist_id, name, name_edited_at, name_edited_by, version, deleted_at, deleted_by",
            playlist.playlist_id,
            playlist.name,
            clamped_ts,
            device_id,
        )
        .fetch_one(&mut **tx)
        .await
        .map_err(|err| {
            map_case_collision(
                err,
                CatalogEntityType::Playlist,
                &playlist.playlist_id.to_string(),
                &playlist.name,
            )
        })?;

        let conflict = make_lww_conflict(
            LwwConflictTarget {
                entity_type: CatalogEntityType::Playlist,
                entity_id: playlist.playlist_id.to_string(),
                track_id: None,
                playlist_id: Some(playlist.playlist_id),
                field_name: "name",
            },
            LwwConflictSide {
                value: Some(row.name.clone()),
                edited_at: row.name_edited_at,
                device_id: row.name_edited_by,
            },
            LwwConflictSide {
                value: Some(existing.name),
                edited_at: existing.name_edited_at,
                device_id: existing.name_edited_by,
            },
            server_now,
        );

        Ok(LwwOutcome::Applied {
            payload: Playlist {
                playlist_id: row.playlist_id,
                name: row.name,
                name_edited_at: row.name_edited_at,
                name_edited_by: row.name_edited_by,
                version: row.version,
                deleted_at: row.deleted_at,
                deleted_by: row.deleted_by,
            },
            new_version: row.version,
            conflict: Some(conflict),
        })
    } else {
        let conflict = make_lww_conflict(
            LwwConflictTarget {
                entity_type: CatalogEntityType::Playlist,
                entity_id: playlist.playlist_id.to_string(),
                track_id: None,
                playlist_id: Some(playlist.playlist_id),
                field_name: "name",
            },
            LwwConflictSide {
                value: Some(existing.name),
                edited_at: existing.name_edited_at,
                device_id: existing.name_edited_by,
            },
            LwwConflictSide {
                value: Some(playlist.name.clone()),
                edited_at: clamped_ts,
                device_id,
            },
            server_now,
        );

        Ok(LwwOutcome::KeptExisting {
            existing_version: existing.version,
            conflict: Some(conflict),
        })
    }
}

async fn apply_track_upsert(
    tx: &mut Transaction<'_, Postgres>,
    device_id: Uuid,
    base_version: i64,
    server_now: DateTime<Utc>,
    track: &mut Track,
) -> Result<LwwOutcome<Track>, ServerError> {
    let clamped_ts = clamp_edited_at(track.filename_edited_at, server_now);

    let existing = sqlx::query!(
        "SELECT track_id, codec, stream_hash, byte_size, duration_ms, sample_rate_hz,
                channels, bit_depth, canonical_filename, filename_edited_at, filename_edited_by,
                blob_state, date_added, version, deleted_at, deleted_by
         FROM tracks
         WHERE track_id = $1
         FOR UPDATE",
        track.track_id,
    )
    .fetch_optional(&mut **tx)
    .await?;

    let Some(existing) = existing else {
        if base_version != 0 {
            return Err(ServerError::conflict(
                "version_conflict",
                "track base_version mismatch",
            ));
        }
        let row = sqlx::query!(
            "INSERT INTO tracks (
                track_id, codec, stream_hash, byte_size, duration_ms, sample_rate_hz,
                channels, bit_depth, canonical_filename, filename_edited_at, filename_edited_by,
                blob_state, date_added, version
             ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, 1)
             RETURNING track_id, codec, stream_hash, byte_size, duration_ms, sample_rate_hz,
                       channels, bit_depth, canonical_filename, filename_edited_at, filename_edited_by,
                       blob_state, date_added, version, deleted_at, deleted_by",
            track.track_id,
            track.codec,
            track.stream_hash,
            track.byte_size,
            track.duration_ms,
            track.sample_rate_hz,
            track.channels,
            track.bit_depth,
            track.canonical_filename,
            clamped_ts,
            device_id,
            track.blob_state,
            track.date_added,
        )
        .fetch_one(&mut **tx)
        .await
        .map_err(|err| {
            map_case_collision(
                err,
                CatalogEntityType::Track,
                &track.track_id.to_string(),
                &track.canonical_filename,
            )
        })?;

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
        record_blob_deliveries_for_upsert(
            tx,
            BlobKind::Track,
            &out.track_id.to_string(),
            device_id,
        )
        .await?;
        let new_version = out.version;
        return Ok(LwwOutcome::Applied {
            payload: out,
            new_version,
            conflict: None,
        });
    };

    if base_version == existing.version {
        let row = sqlx::query!(
            "UPDATE tracks
             SET canonical_filename = $2,
                 filename_edited_at = $3,
                 filename_edited_by = $4,
                 blob_state = CASE WHEN tracks.blob_state = 'delivered' THEN 'delivered' ELSE $5 END,
                 version = version + 1,
                 deleted_at = NULL,
                 deleted_by = NULL
             WHERE track_id = $1
             RETURNING track_id, codec, stream_hash, byte_size, duration_ms, sample_rate_hz,
                       channels, bit_depth, canonical_filename, filename_edited_at, filename_edited_by,
                       blob_state, date_added, version, deleted_at, deleted_by",
            track.track_id,
            track.canonical_filename,
            clamped_ts,
            device_id,
            track.blob_state,
        )
        .fetch_one(&mut **tx)
        .await
        .map_err(|err| {
            map_case_collision(
                err,
                CatalogEntityType::Track,
                &track.track_id.to_string(),
                &track.canonical_filename,
            )
        })?;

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
        record_blob_deliveries_for_upsert(
            tx,
            BlobKind::Track,
            &out.track_id.to_string(),
            device_id,
        )
        .await?;
        let new_version = out.version;
        return Ok(LwwOutcome::Applied {
            payload: out,
            new_version,
            conflict: None,
        });
    }

    if track.canonical_filename == existing.canonical_filename {
        record_blob_deliveries_for_upsert(
            tx,
            BlobKind::Track,
            &existing.track_id.to_string(),
            device_id,
        )
        .await?;
        return Ok(LwwOutcome::KeptExisting {
            existing_version: existing.version,
            conflict: None,
        });
    }

    if lww_incoming_wins(
        clamped_ts,
        device_id,
        existing.filename_edited_at,
        existing.filename_edited_by,
    ) {
        let row = sqlx::query!(
            "UPDATE tracks
             SET canonical_filename = $2,
                 filename_edited_at = $3,
                 filename_edited_by = $4,
                 blob_state = CASE WHEN tracks.blob_state = 'delivered' THEN 'delivered' ELSE $5 END,
                 version = version + 1,
                 deleted_at = NULL,
                 deleted_by = NULL
             WHERE track_id = $1
             RETURNING track_id, codec, stream_hash, byte_size, duration_ms, sample_rate_hz,
                       channels, bit_depth, canonical_filename, filename_edited_at, filename_edited_by,
                       blob_state, date_added, version, deleted_at, deleted_by",
            track.track_id,
            track.canonical_filename,
            clamped_ts,
            device_id,
            track.blob_state,
        )
        .fetch_one(&mut **tx)
        .await
        .map_err(|err| {
            map_case_collision(
                err,
                CatalogEntityType::Track,
                &track.track_id.to_string(),
                &track.canonical_filename,
            )
        })?;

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
        record_blob_deliveries_for_upsert(
            tx,
            BlobKind::Track,
            &out.track_id.to_string(),
            device_id,
        )
        .await?;

        let conflict = make_lww_conflict(
            LwwConflictTarget {
                entity_type: CatalogEntityType::Track,
                entity_id: out.track_id.to_string(),
                track_id: Some(out.track_id),
                playlist_id: None,
                field_name: "canonical_filename",
            },
            LwwConflictSide {
                value: Some(out.canonical_filename.clone()),
                edited_at: out.filename_edited_at,
                device_id: out.filename_edited_by,
            },
            LwwConflictSide {
                value: Some(existing.canonical_filename),
                edited_at: existing.filename_edited_at,
                device_id: existing.filename_edited_by,
            },
            server_now,
        );
        let new_version = out.version;
        Ok(LwwOutcome::Applied {
            payload: out,
            new_version,
            conflict: Some(conflict),
        })
    } else {
        record_blob_deliveries_for_upsert(
            tx,
            BlobKind::Track,
            &existing.track_id.to_string(),
            device_id,
        )
        .await?;
        let conflict = make_lww_conflict(
            LwwConflictTarget {
                entity_type: CatalogEntityType::Track,
                entity_id: existing.track_id.to_string(),
                track_id: Some(existing.track_id),
                playlist_id: None,
                field_name: "canonical_filename",
            },
            LwwConflictSide {
                value: Some(existing.canonical_filename),
                edited_at: existing.filename_edited_at,
                device_id: existing.filename_edited_by,
            },
            LwwConflictSide {
                value: Some(track.canonical_filename.clone()),
                edited_at: clamped_ts,
                device_id,
            },
            server_now,
        );
        Ok(LwwOutcome::KeptExisting {
            existing_version: existing.version,
            conflict: Some(conflict),
        })
    }
}

async fn apply_membership_upsert(
    tx: &mut Transaction<'_, Postgres>,
    device_id: Uuid,
    base_version: i64,
    membership: &mut PlaylistMembership,
) -> Result<LwwOutcome<serde_json::Value>, ServerError> {
    if base_version == 0 {
        if let Some(existing) = sqlx::query!(
            "SELECT playlist_id, track_id, added_at, added_by, version, deleted_at, deleted_by
             FROM playlist_memberships
             WHERE playlist_id = $1 AND track_id = $2
             FOR UPDATE",
            membership.playlist_id,
            membership.track_id,
        )
        .fetch_optional(&mut **tx)
        .await?
        {
            if existing.deleted_at.is_none() {
                return Ok(LwwOutcome::KeptExisting {
                    existing_version: existing.version,
                    conflict: None,
                });
            }
            return Err(ServerError::conflict(
                "version_conflict",
                "playlist_membership base_version mismatch",
            ));
        }

        let row = sqlx::query!(
            "INSERT INTO playlist_memberships (playlist_id, track_id, added_at, added_by, version)
             VALUES ($1, $2, $3, $4, 1)
             RETURNING playlist_id, track_id, added_at, added_by, version, deleted_at, deleted_by",
            membership.playlist_id,
            membership.track_id,
            membership.added_at,
            device_id,
        )
        .fetch_one(&mut **tx)
        .await?;

        let out = PlaylistMembership {
            playlist_id: row.playlist_id,
            track_id: row.track_id,
            added_at: row.added_at,
            added_by: row.added_by,
            version: row.version,
            deleted_at: row.deleted_at,
            deleted_by: row.deleted_by,
        };
        Ok(LwwOutcome::Applied {
            payload: serde_json::to_value(&out)?,
            new_version: out.version,
            conflict: None,
        })
    } else {
        let row = sqlx::query!(
            "UPDATE playlist_memberships
             SET added_at = $3,
                 added_by = $4,
                 version = version + 1,
                 deleted_at = NULL,
                 deleted_by = NULL
             WHERE playlist_id = $1 AND track_id = $2 AND version = $5
             RETURNING playlist_id, track_id, added_at, added_by, version, deleted_at, deleted_by",
            membership.playlist_id,
            membership.track_id,
            membership.added_at,
            device_id,
            base_version,
        )
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| {
            ServerError::conflict(
                "version_conflict",
                "playlist_membership base_version mismatch",
            )
        })?;

        let out = PlaylistMembership {
            playlist_id: row.playlist_id,
            track_id: row.track_id,
            added_at: row.added_at,
            added_by: row.added_by,
            version: row.version,
            deleted_at: row.deleted_at,
            deleted_by: row.deleted_by,
        };
        Ok(LwwOutcome::Applied {
            payload: serde_json::to_value(&out)?,
            new_version: out.version,
            conflict: None,
        })
    }
}

async fn apply_track_tag_upsert(
    tx: &mut Transaction<'_, Postgres>,
    device_id: Uuid,
    base_version: i64,
    server_now: DateTime<Utc>,
    tag: &mut TrackTag,
) -> Result<LwwOutcome<TrackTag>, ServerError> {
    let clamped_ts = clamp_edited_at(tag.edited_at, server_now);

    let existing = sqlx::query!(
        "SELECT track_id, field_name, field_value, edited_at, edited_by, version
         FROM track_tags
         WHERE track_id = $1 AND field_name = $2
         FOR UPDATE",
        tag.track_id,
        tag.field_name,
    )
    .fetch_optional(&mut **tx)
    .await?;

    let Some(existing) = existing else {
        if base_version != 0 {
            return Err(ServerError::conflict(
                "version_conflict",
                "track_tag base_version mismatch",
            ));
        }
        let row = sqlx::query!(
            "INSERT INTO track_tags (track_id, field_name, field_value, edited_at, edited_by, version)
             VALUES ($1, $2, $3, $4, $5, 1)
             RETURNING track_id, field_name, field_value, edited_at, edited_by, version",
            tag.track_id,
            tag.field_name,
            tag.field_value,
            clamped_ts,
            device_id,
        )
        .fetch_one(&mut **tx)
        .await?;

        let out = TrackTag {
            track_id: row.track_id,
            field_name: row.field_name,
            field_value: row.field_value,
            edited_at: row.edited_at,
            edited_by: row.edited_by,
            version: row.version,
        };
        let new_version = out.version;
        return Ok(LwwOutcome::Applied {
            payload: out,
            new_version,
            conflict: None,
        });
    };

    if base_version == existing.version {
        let row = sqlx::query!(
            "UPDATE track_tags
             SET field_value = $3,
                 edited_at = $4,
                 edited_by = $5,
                 version = version + 1
             WHERE track_id = $1 AND field_name = $2
             RETURNING track_id, field_name, field_value, edited_at, edited_by, version",
            tag.track_id,
            tag.field_name,
            tag.field_value,
            clamped_ts,
            device_id,
        )
        .fetch_one(&mut **tx)
        .await?;

        let out = TrackTag {
            track_id: row.track_id,
            field_name: row.field_name,
            field_value: row.field_value,
            edited_at: row.edited_at,
            edited_by: row.edited_by,
            version: row.version,
        };
        let new_version = out.version;
        return Ok(LwwOutcome::Applied {
            payload: out,
            new_version,
            conflict: None,
        });
    }

    if tag.field_value == existing.field_value {
        return Ok(LwwOutcome::KeptExisting {
            existing_version: existing.version,
            conflict: None,
        });
    }

    let entity_id = format!("{}:{}", tag.track_id, tag.field_name);
    if lww_incoming_wins(
        clamped_ts,
        device_id,
        existing.edited_at,
        existing.edited_by,
    ) {
        let row = sqlx::query!(
            "UPDATE track_tags
             SET field_value = $3,
                 edited_at = $4,
                 edited_by = $5,
                 version = version + 1
             WHERE track_id = $1 AND field_name = $2
             RETURNING track_id, field_name, field_value, edited_at, edited_by, version",
            tag.track_id,
            tag.field_name,
            tag.field_value,
            clamped_ts,
            device_id,
        )
        .fetch_one(&mut **tx)
        .await?;

        let out = TrackTag {
            track_id: row.track_id,
            field_name: row.field_name,
            field_value: row.field_value,
            edited_at: row.edited_at,
            edited_by: row.edited_by,
            version: row.version,
        };
        let conflict = make_lww_conflict(
            LwwConflictTarget {
                entity_type: CatalogEntityType::TrackTag,
                entity_id,
                track_id: Some(out.track_id),
                playlist_id: None,
                field_name: &out.field_name,
            },
            LwwConflictSide {
                value: out.field_value.clone(),
                edited_at: out.edited_at,
                device_id: out.edited_by,
            },
            LwwConflictSide {
                value: existing.field_value,
                edited_at: existing.edited_at,
                device_id: existing.edited_by,
            },
            server_now,
        );
        let new_version = out.version;
        Ok(LwwOutcome::Applied {
            payload: out,
            new_version,
            conflict: Some(conflict),
        })
    } else {
        let conflict = make_lww_conflict(
            LwwConflictTarget {
                entity_type: CatalogEntityType::TrackTag,
                entity_id,
                track_id: Some(existing.track_id),
                playlist_id: None,
                field_name: &existing.field_name,
            },
            LwwConflictSide {
                value: existing.field_value,
                edited_at: existing.edited_at,
                device_id: existing.edited_by,
            },
            LwwConflictSide {
                value: tag.field_value.clone(),
                edited_at: clamped_ts,
                device_id,
            },
            server_now,
        );
        Ok(LwwOutcome::KeptExisting {
            existing_version: existing.version,
            conflict: Some(conflict),
        })
    }
}

async fn apply_cover_art_upsert(
    tx: &mut Transaction<'_, Postgres>,
    device_id: Uuid,
    art: &CoverArtBlob,
) -> Result<CoverArtBlob, ServerError> {
    let row = sqlx::query!(
        "INSERT INTO cover_art_blobs (art_hash, mime_type, byte_size, r2_key)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT(art_hash) DO UPDATE SET
            mime_type = excluded.mime_type,
            byte_size = excluded.byte_size
         RETURNING art_hash, mime_type, byte_size, r2_key, created_at",
        art.art_hash,
        art.mime_type,
        art.byte_size,
        art.r2_key,
    )
    .fetch_one(&mut **tx)
    .await?;

    record_blob_deliveries_for_upsert(tx, BlobKind::CoverArt, &row.art_hash, device_id).await?;

    Ok(CoverArtBlob {
        art_hash: row.art_hash,
        mime_type: row.mime_type,
        byte_size: row.byte_size,
        r2_key: row.r2_key,
        created_at: row.created_at,
    })
}

async fn record_blob_deliveries_for_upsert(
    tx: &mut Transaction<'_, Postgres>,
    blob_kind: BlobKind,
    blob_id: &str,
    origin_device_id: Uuid,
) -> Result<(), ServerError> {
    let kind_str = blob_kind.as_str();
    sqlx::query!(
        "INSERT INTO blob_deliveries (blob_kind, blob_id, device_id, state, updated_at)
         VALUES ($1, $2, $3, 'delivered', now())
         ON CONFLICT (blob_kind, blob_id, device_id) DO UPDATE SET
            state = 'delivered',
            updated_at = now()",
        kind_str,
        blob_id,
        origin_device_id,
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        "INSERT INTO blob_deliveries (blob_kind, blob_id, device_id, state, updated_at)
         SELECT $1, $2, d.device_id, 'pending', now()
         FROM devices d
         WHERE d.revoked_at IS NULL
           AND d.device_id <> $3
         ON CONFLICT (blob_kind, blob_id, device_id) DO NOTHING",
        kind_str,
        blob_id,
        origin_device_id,
    )
    .execute(&mut **tx)
    .await?;

    Ok(())
}

pub(crate) fn map_case_collision(
    err: sqlx::Error,
    entity_type: CatalogEntityType,
    entity_id: &str,
    colliding_name: &str,
) -> ServerError {
    if let Some(db_err) = err.as_database_error()
        && db_err.code().as_deref() == Some("23505")
        && matches!(
            db_err.constraint(),
            Some("playlists_active_name_ci" | "tracks_active_canonical_filename_ci")
        )
    {
        return ServerError::case_collision(
            entity_type,
            entity_id,
            colliding_name,
            db_err.message(),
        );
    }
    ServerError::Database(err)
}
