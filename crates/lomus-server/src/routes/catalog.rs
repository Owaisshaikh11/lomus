use crate::AppState;
use crate::auth::AuthenticatedDevice;
use crate::error::ServerError;
use axum::Json;
use axum::extract::{Query, State};
use lomus_core::{
    AppliedMutation, BlobKind, CatalogDeltaEntry, CatalogDeltasResponse, CatalogEntityType,
    CatalogMutationsRequest, CatalogMutationsResponse, CoverArtBlob, MutationOp, Playlist,
    PlaylistMembership, Track, TrackTag, validate_track_tag_field,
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
        if item.op != MutationOp::Upsert {
            return Err(ServerError::bad_request(
                "unsupported_op",
                "only upsert mutations are supported in this endpoint",
            ));
        }

        let (canonical_payload, new_version) = match item.entity_type {
            CatalogEntityType::Playlist => {
                let mut playlist: Playlist = serde_json::from_value(item.payload.clone())?;
                if playlist.playlist_id.to_string() != item.entity_id {
                    return Err(ServerError::bad_request(
                        "entity_id_mismatch",
                        "playlist entity_id does not match payload.playlist_id",
                    ));
                }
                let updated = apply_playlist_upsert(
                    &mut tx,
                    device.device_id,
                    item.base_version,
                    &mut playlist,
                )
                .await?;
                let ver = updated.version;
                (serde_json::to_value(&updated)?, ver)
            }
            CatalogEntityType::Track => {
                let mut track: Track = serde_json::from_value(item.payload.clone())?;
                if track.track_id.to_string() != item.entity_id {
                    return Err(ServerError::bad_request(
                        "entity_id_mismatch",
                        "track entity_id does not match payload.track_id",
                    ));
                }
                let updated =
                    apply_track_upsert(&mut tx, device.device_id, item.base_version, &mut track)
                        .await?;
                let ver = updated.version;
                (serde_json::to_value(&updated)?, ver)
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
                let updated = apply_membership_upsert(
                    &mut tx,
                    device.device_id,
                    item.base_version,
                    &mut membership,
                )
                .await?;
                let ver = updated.version;
                (serde_json::to_value(&updated)?, ver)
            }
            CatalogEntityType::TrackTag => {
                let tag: TrackTag = serde_json::from_value(item.payload.clone())?;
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
                let updated =
                    apply_track_tag_upsert(&mut tx, device.device_id, item.base_version, &tag)
                        .await?;
                let ver = updated.version;
                (serde_json::to_value(&updated)?, ver)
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
                (serde_json::to_value(&updated)?, 1)
            }
            CatalogEntityType::SyncConflict => {
                return Err(ServerError::bad_request(
                    "unsupported_entity_type",
                    "sync_conflict push not yet implemented",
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
    playlist: &mut Playlist,
) -> Result<Playlist, ServerError> {
    if base_version == 0 {
        let row = sqlx::query!(
            "INSERT INTO playlists (playlist_id, name, name_edited_at, name_edited_by, version)
             VALUES ($1, $2, $3, $4, 1)
             RETURNING playlist_id, name, name_edited_at, name_edited_by, version, deleted_at, deleted_by",
            playlist.playlist_id,
            playlist.name,
            playlist.name_edited_at,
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

        Ok(Playlist {
            playlist_id: row.playlist_id,
            name: row.name,
            name_edited_at: row.name_edited_at,
            name_edited_by: row.name_edited_by,
            version: row.version,
            deleted_at: row.deleted_at,
            deleted_by: row.deleted_by,
        })
    } else {
        let row = sqlx::query!(
            "UPDATE playlists
             SET name = $2,
                 name_edited_at = $3,
                 name_edited_by = $4,
                 version = version + 1,
                 deleted_at = NULL,
                 deleted_by = NULL
             WHERE playlist_id = $1 AND version = $5
             RETURNING playlist_id, name, name_edited_at, name_edited_by, version, deleted_at, deleted_by",
            playlist.playlist_id,
            playlist.name,
            playlist.name_edited_at,
            device_id,
            base_version,
        )
        .fetch_optional(&mut **tx)
        .await
        .map_err(|err| {
            map_case_collision(
                err,
                CatalogEntityType::Playlist,
                &playlist.playlist_id.to_string(),
                &playlist.name,
            )
        })?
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
}

async fn apply_track_upsert(
    tx: &mut Transaction<'_, Postgres>,
    device_id: Uuid,
    base_version: i64,
    track: &mut Track,
) -> Result<Track, ServerError> {
    if base_version == 0 {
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
            track.filename_edited_at,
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
        Ok(out)
    } else {
        let row = sqlx::query!(
            "UPDATE tracks
             SET canonical_filename = $2,
                 filename_edited_at = $3,
                 filename_edited_by = $4,
                 blob_state = CASE WHEN tracks.blob_state = 'delivered' THEN 'delivered' ELSE $5 END,
                 version = version + 1,
                 deleted_at = NULL,
                 deleted_by = NULL
             WHERE track_id = $1 AND version = $6
             RETURNING track_id, codec, stream_hash, byte_size, duration_ms, sample_rate_hz,
                       channels, bit_depth, canonical_filename, filename_edited_at, filename_edited_by,
                       blob_state, date_added, version, deleted_at, deleted_by",
            track.track_id,
            track.canonical_filename,
            track.filename_edited_at,
            device_id,
            track.blob_state,
            base_version,
        )
        .fetch_optional(&mut **tx)
        .await
        .map_err(|err| {
            map_case_collision(
                err,
                CatalogEntityType::Track,
                &track.track_id.to_string(),
                &track.canonical_filename,
            )
        })?
        .ok_or_else(|| ServerError::conflict("version_conflict", "track base_version mismatch"))?;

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
        Ok(out)
    }
}

async fn apply_membership_upsert(
    tx: &mut Transaction<'_, Postgres>,
    device_id: Uuid,
    base_version: i64,
    membership: &mut PlaylistMembership,
) -> Result<PlaylistMembership, ServerError> {
    if base_version == 0 {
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

        Ok(PlaylistMembership {
            playlist_id: row.playlist_id,
            track_id: row.track_id,
            added_at: row.added_at,
            added_by: row.added_by,
            version: row.version,
            deleted_at: row.deleted_at,
            deleted_by: row.deleted_by,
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
}

async fn apply_track_tag_upsert(
    tx: &mut Transaction<'_, Postgres>,
    device_id: Uuid,
    base_version: i64,
    tag: &TrackTag,
) -> Result<TrackTag, ServerError> {
    if base_version == 0 {
        let row = sqlx::query!(
            "INSERT INTO track_tags (track_id, field_name, field_value, edited_at, edited_by, version)
             VALUES ($1, $2, $3, $4, $5, 1)
             RETURNING track_id, field_name, field_value, edited_at, edited_by, version",
            tag.track_id,
            tag.field_name,
            tag.field_value,
            tag.edited_at,
            device_id,
        )
        .fetch_one(&mut **tx)
        .await?;

        Ok(TrackTag {
            track_id: row.track_id,
            field_name: row.field_name,
            field_value: row.field_value,
            edited_at: row.edited_at,
            edited_by: row.edited_by,
            version: row.version,
        })
    } else {
        let row = sqlx::query!(
            "UPDATE track_tags
             SET field_value = $3,
                 edited_at = $4,
                 edited_by = $5,
                 version = version + 1
             WHERE track_id = $1 AND field_name = $2 AND version = $6
             RETURNING track_id, field_name, field_value, edited_at, edited_by, version",
            tag.track_id,
            tag.field_name,
            tag.field_value,
            tag.edited_at,
            device_id,
            base_version,
        )
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| {
            ServerError::conflict("version_conflict", "track_tag base_version mismatch")
        })?;

        Ok(TrackTag {
            track_id: row.track_id,
            field_name: row.field_name,
            field_value: row.field_value,
            edited_at: row.edited_at,
            edited_by: row.edited_by,
            version: row.version,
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

fn map_case_collision(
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
