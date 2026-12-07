use crate::AppState;
use crate::auth::AuthenticatedDevice;
use crate::error::ServerError;
use axum::Json;
use axum::extract::{Query, State};
use chrono::Utc;
use lomus_core::{
    AppliedMutation, CatalogDeltaEntry, CatalogDeltasResponse, CatalogEntityType,
    CatalogMutationsRequest, CatalogMutationsResponse, MutationOp, Playlist, PlaylistMembership,
    Track,
};
use serde::Deserialize;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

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

    let mut applied = Vec::with_capacity(req.mutations.len());

    for item in &req.mutations {
        let (canonical_payload, new_version) = match (item.entity_type, item.op) {
            (CatalogEntityType::Playlist, MutationOp::Upsert) => {
                let mut playlist: Playlist = serde_json::from_value(item.payload.clone())?;
                if playlist.playlist_id.to_string() != item.entity_id {
                    return Err(ServerError::bad_request(
                        "entity_id_mismatch",
                        "playlist entity_id does not match payload.playlist_id",
                    ));
                }
                let ver = apply_playlist_upsert(&mut tx, device.device_id, item.base_version, &mut playlist).await?;
                (serde_json::to_value(&playlist)?, ver)
            }
            (CatalogEntityType::Playlist, MutationOp::Tombstone) => {
                let playlist_id = Uuid::parse_str(&item.entity_id).map_err(|e| {
                    ServerError::bad_request("invalid_entity_id", e.to_string())
                })?;
                let playlist = apply_playlist_tombstone(&mut tx, device.device_id, item.base_version, playlist_id).await?;
                let ver = playlist.version;
                (serde_json::to_value(&playlist)?, ver)
            }
            (CatalogEntityType::Track, MutationOp::Upsert) => {
                let mut track: Track = serde_json::from_value(item.payload.clone())?;
                if track.track_id.to_string() != item.entity_id {
                    return Err(ServerError::bad_request(
                        "entity_id_mismatch",
                        "track entity_id does not match payload.track_id",
                    ));
                }
                let ver = apply_track_upsert(&mut tx, device.device_id, item.base_version, &mut track).await?;
                (serde_json::to_value(&track)?, ver)
            }
            (CatalogEntityType::Track, MutationOp::Tombstone) => {
                let track_id = Uuid::parse_str(&item.entity_id).map_err(|e| {
                    ServerError::bad_request("invalid_entity_id", e.to_string())
                })?;
                let track = apply_track_tombstone(&mut tx, device.device_id, item.base_version, track_id).await?;
                let ver = track.version;
                (serde_json::to_value(&track)?, ver)
            }
            (CatalogEntityType::PlaylistMembership, MutationOp::Upsert) => {
                let mut membership: PlaylistMembership = serde_json::from_value(item.payload.clone())?;
                if format!("{}:{}", membership.playlist_id, membership.track_id) != item.entity_id {
                    return Err(ServerError::bad_request(
                        "entity_id_mismatch",
                        "playlist_membership entity_id must be '<playlist_id>:<track_id>'",
                    ));
                }
                let ver = apply_membership_upsert(&mut tx, device.device_id, item.base_version, &mut membership).await?;
                (serde_json::to_value(&membership)?, ver)
            }
            (CatalogEntityType::PlaylistMembership, MutationOp::Tombstone) => {
                let (playlist_id, track_id) = parse_membership_id(&item.entity_id)?;
                let membership = apply_membership_tombstone(
                    &mut tx,
                    device.device_id,
                    item.base_version,
                    playlist_id,
                    track_id,
                )
                .await?;
                let ver = membership.version;
                (serde_json::to_value(&membership)?, ver)
            }
            (_, MutationOp::Resurrect) => {
                return Err(ServerError::bad_request(
                    "unsupported_op",
                    "resurrect cannot be submitted directly by clients",
                ));
            }
        };

        let seq = sqlx::query_scalar!(
            "INSERT INTO catalog_changelog (entity_type, entity_id, op, payload, origin_device_id)
             VALUES ($1, $2, $3, $4, $5)
             RETURNING seq",
            item.entity_type.as_str(),
            item.entity_id,
            item.op.as_str(),
            canonical_payload,
            device.device_id,
        )
        .fetch_one(&mut *tx)
        .await?;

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

    let current_seq = sqlx::query_scalar!(
        "SELECT COALESCE(MAX(seq), 0) AS \"seq!\" FROM catalog_changelog"
    )
    .fetch_one(&state.pool)
    .await?;

    let rows = sqlx::query!(
        "SELECT seq, entity_type, entity_id, op, payload, origin_device_id, created_at
         FROM catalog_changelog
         WHERE seq > $1
         ORDER BY seq ASC",
        since_seq
    )
    .fetch_all(&state.pool)
    .await?;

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

    let pulled_seq = deltas.last().map(|d| d.seq).unwrap_or(current_seq.max(since_seq));
    sqlx::query!(
        "UPDATE device_sync_state
         SET last_pulled_seq = GREATEST(last_pulled_seq, $2),
             last_sync_at = now()
         WHERE device_id = $1",
        device.device_id,
        pulled_seq,
    )
    .execute(&state.pool)
    .await?;

    Ok(Json(CatalogDeltasResponse {
        current_seq,
        deltas,
    }))
}

async fn apply_playlist_upsert(
    tx: &mut Transaction<'_, Postgres>,
    device_id: Uuid,
    base_version: i64,
    playlist: &mut Playlist,
) -> Result<i64, ServerError> {
    playlist.name_edited_by = device_id;
    playlist.deleted_at = None;
    playlist.deleted_by = None;

    if base_version == 0 {
        sqlx::query!(
            "INSERT INTO playlists (playlist_id, name, name_edited_at, name_edited_by, version)
             VALUES ($1, $2, $3, $4, 1)",
            playlist.playlist_id,
            playlist.name,
            playlist.name_edited_at,
            device_id,
        )
        .execute(&mut **tx)
        .await?;
        playlist.version = 1;
        Ok(1)
    } else {
        let version = sqlx::query_scalar!(
            "UPDATE playlists
             SET name = $2,
                 name_edited_at = $3,
                 name_edited_by = $4,
                 version = version + 1,
                 deleted_at = NULL,
                 deleted_by = NULL
             WHERE playlist_id = $1 AND version = $5
             RETURNING version",
            playlist.playlist_id,
            playlist.name,
            playlist.name_edited_at,
            device_id,
            base_version,
        )
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| {
            ServerError::conflict("version_conflict", "playlist base_version mismatch")
        })?;
        playlist.version = version;
        Ok(version)
    }
}

async fn apply_playlist_tombstone(
    tx: &mut Transaction<'_, Postgres>,
    device_id: Uuid,
    base_version: i64,
    playlist_id: Uuid,
) -> Result<Playlist, ServerError> {
    if base_version <= 0 {
        return Err(ServerError::conflict(
            "version_conflict",
            "tombstone requires positive base_version",
        ));
    }
    let now = Utc::now();
    let row = sqlx::query!(
        "UPDATE playlists
         SET deleted_at = $2,
             deleted_by = $3,
             version = version + 1
         WHERE playlist_id = $1 AND version = $4
         RETURNING playlist_id, name, name_edited_at, name_edited_by, version, deleted_at, deleted_by",
        playlist_id,
        now,
        device_id,
        base_version,
    )
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| {
        ServerError::conflict("version_conflict", "playlist base_version mismatch")
    })?;

    Ok(Playlist {
        playlist_id: row.playlist_id,
        name: row.name,
        name_edited_at: row.name_edited_at,
        name_edited_by: row.name_edited_by,
        version: row.version,
        deleted_at: row.deleted_at,
        deleted_by: row.deleted_by,
    })
}

async fn apply_track_upsert(
    tx: &mut Transaction<'_, Postgres>,
    device_id: Uuid,
    base_version: i64,
    track: &mut Track,
) -> Result<i64, ServerError> {
    track.filename_edited_by = device_id;
    track.deleted_at = None;
    track.deleted_by = None;

    if base_version == 0 {
        sqlx::query!(
            "INSERT INTO tracks (
                track_id, codec, stream_hash, byte_size, duration_ms, sample_rate_hz,
                channels, bit_depth, canonical_filename, filename_edited_at, filename_edited_by,
                blob_state, date_added, version
             ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, 1)",
            track.track_id,
            track.codec,
            track.stream_hash,
            track.byte_size,
            track.duration_ms,
            track.sample_rate_hz,
            track.channels,
            track.bit_depth,
            track.canonical_filename,
            track.filename_edited_at,
            device_id,
            track.blob_state,
            track.date_added,
        )
        .execute(&mut **tx)
        .await?;
        track.version = 1;
        Ok(1)
    } else {
        let version = sqlx::query_scalar!(
            "UPDATE tracks
             SET canonical_filename = $2,
                 filename_edited_at = $3,
                 filename_edited_by = $4,
                 blob_state = $5,
                 version = version + 1,
                 deleted_at = NULL,
                 deleted_by = NULL
             WHERE track_id = $1 AND version = $6
             RETURNING version",
            track.track_id,
            track.canonical_filename,
            track.filename_edited_at,
            device_id,
            track.blob_state,
            base_version,
        )
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| ServerError::conflict("version_conflict", "track base_version mismatch"))?;
        track.version = version;
        Ok(version)
    }
}

async fn apply_track_tombstone(
    tx: &mut Transaction<'_, Postgres>,
    device_id: Uuid,
    base_version: i64,
    track_id: Uuid,
) -> Result<Track, ServerError> {
    if base_version <= 0 {
        return Err(ServerError::conflict(
            "version_conflict",
            "tombstone requires positive base_version",
        ));
    }
    let now = Utc::now();
    let row = sqlx::query!(
        "UPDATE tracks
         SET deleted_at = $2,
             deleted_by = $3,
             version = version + 1
         WHERE track_id = $1 AND version = $4
         RETURNING track_id, codec, stream_hash, byte_size, duration_ms, sample_rate_hz,
                   channels, bit_depth, canonical_filename, filename_edited_at, filename_edited_by,
                   blob_state, date_added, version, deleted_at, deleted_by",
        track_id,
        now,
        device_id,
        base_version,
    )
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| ServerError::conflict("version_conflict", "track base_version mismatch"))?;

    Ok(Track {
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
    })
}

async fn apply_membership_upsert(
    tx: &mut Transaction<'_, Postgres>,
    device_id: Uuid,
    base_version: i64,
    membership: &mut PlaylistMembership,
) -> Result<i64, ServerError> {
    membership.added_by = device_id;
    membership.deleted_at = None;
    membership.deleted_by = None;

    if base_version == 0 {
        sqlx::query!(
            "INSERT INTO playlist_memberships (playlist_id, track_id, added_at, added_by, version)
             VALUES ($1, $2, $3, $4, 1)",
            membership.playlist_id,
            membership.track_id,
            membership.added_at,
            device_id,
        )
        .execute(&mut **tx)
        .await?;
        membership.version = 1;
        Ok(1)
    } else {
        let version = sqlx::query_scalar!(
            "UPDATE playlist_memberships
             SET added_at = $3,
                 added_by = $4,
                 version = version + 1,
                 deleted_at = NULL,
                 deleted_by = NULL
             WHERE playlist_id = $1 AND track_id = $2 AND version = $5
             RETURNING version",
            membership.playlist_id,
            membership.track_id,
            membership.added_at,
            device_id,
            base_version,
        )
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| {
            ServerError::conflict("version_conflict", "playlist_membership base_version mismatch")
        })?;
        membership.version = version;
        Ok(version)
    }
}

async fn apply_membership_tombstone(
    tx: &mut Transaction<'_, Postgres>,
    device_id: Uuid,
    base_version: i64,
    playlist_id: Uuid,
    track_id: Uuid,
) -> Result<PlaylistMembership, ServerError> {
    if base_version <= 0 {
        return Err(ServerError::conflict(
            "version_conflict",
            "tombstone requires positive base_version",
        ));
    }
    let now = Utc::now();
    let row = sqlx::query!(
        "UPDATE playlist_memberships
         SET deleted_at = $3,
             deleted_by = $4,
             version = version + 1
         WHERE playlist_id = $1 AND track_id = $2 AND version = $5
         RETURNING playlist_id, track_id, added_at, added_by, version, deleted_at, deleted_by",
        playlist_id,
        track_id,
        now,
        device_id,
        base_version,
    )
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| {
        ServerError::conflict("version_conflict", "playlist_membership base_version mismatch")
    })?;

    Ok(PlaylistMembership {
        playlist_id: row.playlist_id,
        track_id: row.track_id,
        added_at: row.added_at,
        added_by: row.added_by,
        version: row.version,
        deleted_at: row.deleted_at,
        deleted_by: row.deleted_by,
    })
}

fn parse_membership_id(entity_id: &str) -> Result<(Uuid, Uuid), ServerError> {
    let (p, t) = entity_id.split_once(':').ok_or_else(|| {
        ServerError::bad_request(
            "invalid_entity_id",
            "playlist_membership entity_id must be '<playlist_id>:<track_id>'",
        )
    })?;
    let pid = Uuid::parse_str(p)
        .map_err(|e| ServerError::bad_request("invalid_entity_id", e.to_string()))?;
    let tid = Uuid::parse_str(t)
        .map_err(|e| ServerError::bad_request("invalid_entity_id", e.to_string()))?;
    Ok((pid, tid))
}
