use super::lww::{
    CatalogFollowUp, LwwConflictSide, LwwConflictTarget, LwwOutcome, clamp_edited_at,
    insert_or_update_sync_conflict, lww_incoming_wins, make_lww_conflict,
    persist_conflict_and_changelog,
};
use super::resurrect::{
    ensure_track_has_live_membership, make_resurrection_conflict,
    restore_track_deliveries_on_resurrection, resurrect_playlist_if_tombstoned,
    resurrect_track_if_tombstoned,
};
use super::tombstone::{
    apply_membership_tombstone, apply_playlist_tombstone, apply_track_tombstone,
};
use super::{append_changelog, append_follow_ups, current_catalog_seq};
use crate::AppState;
use crate::auth::AuthenticatedDevice;
use crate::error::ServerError;
use crate::routes::blobs::delete_r2_objects;
use axum::Json;
use axum::extract::State;
use chrono::{DateTime, Utc};
use lomus_core::{
    AppliedMutation, BlobKind, CatalogEntityType, CatalogMutationsRequest,
    CatalogMutationsResponse, CoverArtBlob, MutationOp, Playlist, PlaylistMembership, SyncConflict,
    Track, TrackTag, validate_track_tag_field,
};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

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
    let mut r2_keys_to_delete = Vec::new();
    let mut latest_seq: i64 = 0;

    for item in &req.mutations {
        let outcome: LwwOutcome<serde_json::Value> = match (item.op, item.entity_type) {
            (MutationOp::Upsert | MutationOp::Resurrect, CatalogEntityType::Playlist) => {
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
            (MutationOp::Upsert | MutationOp::Resurrect, CatalogEntityType::Track) => {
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
            (MutationOp::Upsert | MutationOp::Resurrect, CatalogEntityType::PlaylistMembership) => {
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
                    item.op,
                    item.base_version,
                    server_now,
                    &mut membership,
                )
                .await?
            }
            (MutationOp::Upsert, CatalogEntityType::TrackTag) => {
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
            (MutationOp::Upsert, CatalogEntityType::CoverArt) => {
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
                    op: MutationOp::Upsert,
                    conflicts: Vec::new(),
                    follow_ups: Vec::new(),
                }
            }
            (MutationOp::Upsert, CatalogEntityType::SyncConflict) => {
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
                    op: MutationOp::Upsert,
                    conflicts: Vec::new(),
                    follow_ups: Vec::new(),
                }
            }
            (MutationOp::Tombstone, CatalogEntityType::PlaylistMembership) => {
                let membership: PlaylistMembership = serde_json::from_value(item.payload.clone())?;
                if format!("{}:{}", membership.playlist_id, membership.track_id) != item.entity_id {
                    return Err(ServerError::bad_request(
                        "entity_id_mismatch",
                        "playlist_membership entity_id must be '<playlist_id>:<track_id>'",
                    ));
                }
                apply_membership_tombstone(
                    &mut tx,
                    device.device_id,
                    item.base_version,
                    server_now,
                    &membership,
                    &mut r2_keys_to_delete,
                )
                .await?
            }
            (MutationOp::Tombstone, CatalogEntityType::Playlist) => {
                let playlist: Playlist = serde_json::from_value(item.payload.clone())?;
                if playlist.playlist_id.to_string() != item.entity_id {
                    return Err(ServerError::bad_request(
                        "entity_id_mismatch",
                        "playlist entity_id does not match payload.playlist_id",
                    ));
                }
                apply_playlist_tombstone(
                    &mut tx,
                    device.device_id,
                    item.base_version,
                    server_now,
                    &playlist,
                    &mut r2_keys_to_delete,
                )
                .await?
            }
            (MutationOp::Tombstone, CatalogEntityType::Track) => {
                let track: Track = serde_json::from_value(item.payload.clone())?;
                if track.track_id.to_string() != item.entity_id {
                    return Err(ServerError::bad_request(
                        "entity_id_mismatch",
                        "track entity_id does not match payload.track_id",
                    ));
                }
                apply_track_tombstone(
                    &mut tx,
                    device.device_id,
                    item.base_version,
                    server_now,
                    &track,
                    &mut r2_keys_to_delete,
                )
                .await?
            }
            (MutationOp::Upsert, CatalogEntityType::DuplicateIgnore) => {
                return Err(ServerError::bad_request(
                    "unsupported_op",
                    "duplicate_ignores are managed via /hygiene/duplicate-ignores",
                ));
            }
            (MutationOp::Tombstone | MutationOp::Resurrect, _) => {
                return Err(ServerError::bad_request(
                    "unsupported_op",
                    "operation is only supported for playlist, track, and playlist_membership",
                ));
            }
        };

        let (seq, new_version) = match outcome {
            LwwOutcome::Applied {
                payload,
                new_version,
                op,
                conflicts,
                follow_ups,
            } => {
                let mut max_seq = append_changelog(
                    &mut tx,
                    item.entity_type,
                    &item.entity_id,
                    op,
                    &payload,
                    device.device_id,
                )
                .await?;
                if let Some(follow_up_seq) =
                    append_follow_ups(&mut tx, &follow_ups, device.device_id).await?
                {
                    max_seq = max_seq.max(follow_up_seq);
                }
                for conflict in &conflicts {
                    let conflict_seq =
                        persist_conflict_and_changelog(&mut tx, conflict, device.device_id).await?;
                    max_seq = max_seq.max(conflict_seq);
                }
                latest_seq = latest_seq.max(max_seq);
                (max_seq, new_version)
            }
            LwwOutcome::KeptExisting {
                existing_version,
                conflicts,
                follow_ups,
            } => {
                let mut max_seq: i64 = append_follow_ups(&mut tx, &follow_ups, device.device_id)
                    .await?
                    .unwrap_or_default();
                for conflict in &conflicts {
                    let conflict_seq =
                        persist_conflict_and_changelog(&mut tx, conflict, device.device_id).await?;
                    max_seq = max_seq.max(conflict_seq);
                }
                if max_seq == 0 {
                    max_seq = current_catalog_seq(&mut tx).await?.1;
                }
                latest_seq = latest_seq.max(max_seq);
                (max_seq, existing_version)
            }
        };

        applied.push(AppliedMutation {
            entity_type: item.entity_type,
            entity_id: item.entity_id.clone(),
            seq,
            new_version,
        });
    }

    let batch_seq = latest_seq;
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

    if !r2_keys_to_delete.is_empty()
        && let Some(r2) = &state.r2
    {
        delete_r2_objects(r2, &r2_keys_to_delete).await;
    }

    Ok(Json(response))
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
            op: MutationOp::Upsert,
            conflicts: Vec::new(),
            follow_ups: Vec::new(),
        });
    };

    let was_tombstoned = existing.deleted_at.is_some();
    let name_edited = playlist.name != existing.name;
    if base_version == existing.version || was_tombstoned {
        let use_incoming = base_version == existing.version
            || !name_edited
            || lww_incoming_wins(
                clamped_ts,
                device_id,
                existing.name_edited_at,
                existing.name_edited_by,
            );
        let (target_name, target_ts, target_by) = if use_incoming {
            (playlist.name.clone(), clamped_ts, device_id)
        } else {
            (
                existing.name.clone(),
                existing.name_edited_at,
                existing.name_edited_by,
            )
        };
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
            target_name,
            target_ts,
            target_by,
        )
        .fetch_one(&mut **tx)
        .await
        .map_err(|err| {
            map_case_collision(
                err,
                CatalogEntityType::Playlist,
                &playlist.playlist_id.to_string(),
                &target_name,
            )
        })?;

        let mut conflicts = Vec::new();
        if was_tombstoned {
            conflicts.push(make_resurrection_conflict(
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
                existing.deleted_at,
                existing.deleted_by,
                server_now,
            ));
            if base_version != existing.version && name_edited {
                let (winner, loser) = if use_incoming {
                    (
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
                    )
                } else {
                    (
                        LwwConflictSide {
                            value: Some(row.name.clone()),
                            edited_at: row.name_edited_at,
                            device_id: row.name_edited_by,
                        },
                        LwwConflictSide {
                            value: Some(playlist.name.clone()),
                            edited_at: clamped_ts,
                            device_id,
                        },
                    )
                };
                conflicts.push(make_lww_conflict(
                    LwwConflictTarget {
                        entity_type: CatalogEntityType::Playlist,
                        entity_id: playlist.playlist_id.to_string(),
                        track_id: None,
                        playlist_id: Some(playlist.playlist_id),
                        field_name: "name",
                    },
                    winner,
                    loser,
                    server_now,
                ));
            }
        }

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
            op: if was_tombstoned {
                MutationOp::Resurrect
            } else {
                MutationOp::Upsert
            },
            conflicts,
            follow_ups: Vec::new(),
        });
    }

    if playlist.name == existing.name {
        return Ok(LwwOutcome::kept(existing.version, None));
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
            op: MutationOp::Upsert,
            conflicts: vec![conflict],
            follow_ups: Vec::new(),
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

        Ok(LwwOutcome::kept(existing.version, Some(conflict)))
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
            op: MutationOp::Upsert,
            conflicts: Vec::new(),
            follow_ups: Vec::new(),
        });
    };

    let was_tombstoned = existing.deleted_at.is_some();
    let filename_edited = track.canonical_filename != existing.canonical_filename;
    if base_version == existing.version || was_tombstoned {
        let use_incoming = base_version == existing.version
            || !filename_edited
            || lww_incoming_wins(
                clamped_ts,
                device_id,
                existing.filename_edited_at,
                existing.filename_edited_by,
            );
        let (target_filename, target_ts, target_by) = if use_incoming {
            (track.canonical_filename.clone(), clamped_ts, device_id)
        } else {
            (
                existing.canonical_filename.clone(),
                existing.filename_edited_at,
                existing.filename_edited_by,
            )
        };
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
            target_filename,
            target_ts,
            target_by,
            track.blob_state,
        )
        .fetch_one(&mut **tx)
        .await
        .map_err(|err| {
            map_case_collision(
                err,
                CatalogEntityType::Track,
                &track.track_id.to_string(),
                &target_filename,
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
        let mut follow_ups = Vec::new();
        let mut conflicts = Vec::new();
        if was_tombstoned {
            restore_track_deliveries_on_resurrection(tx, out.track_id, device_id).await?;
            ensure_track_has_live_membership(tx, out.track_id, &mut follow_ups).await?;
            conflicts.push(make_resurrection_conflict(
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
                existing.deleted_at,
                existing.deleted_by,
                server_now,
            ));
            if base_version != existing.version && filename_edited {
                let (winner, loser) = if use_incoming {
                    (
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
                    )
                } else {
                    (
                        LwwConflictSide {
                            value: Some(out.canonical_filename.clone()),
                            edited_at: out.filename_edited_at,
                            device_id: out.filename_edited_by,
                        },
                        LwwConflictSide {
                            value: Some(track.canonical_filename.clone()),
                            edited_at: clamped_ts,
                            device_id,
                        },
                    )
                };
                conflicts.push(make_lww_conflict(
                    LwwConflictTarget {
                        entity_type: CatalogEntityType::Track,
                        entity_id: out.track_id.to_string(),
                        track_id: Some(out.track_id),
                        playlist_id: None,
                        field_name: "canonical_filename",
                    },
                    winner,
                    loser,
                    server_now,
                ));
            }
        }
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
            op: if was_tombstoned {
                MutationOp::Resurrect
            } else {
                MutationOp::Upsert
            },
            conflicts,
            follow_ups,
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
        return Ok(LwwOutcome::kept(existing.version, None));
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
            op: MutationOp::Upsert,
            conflicts: vec![conflict],
            follow_ups: Vec::new(),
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
        Ok(LwwOutcome::kept(existing.version, Some(conflict)))
    }
}

async fn apply_membership_upsert(
    tx: &mut Transaction<'_, Postgres>,
    device_id: Uuid,
    item_op: MutationOp,
    base_version: i64,
    server_now: DateTime<Utc>,
    membership: &mut PlaylistMembership,
) -> Result<LwwOutcome<serde_json::Value>, ServerError> {
    let parent_playlist = sqlx::query!(
        "SELECT playlist_id, deleted_at, deleted_by FROM playlists WHERE playlist_id = $1 FOR UPDATE",
        membership.playlist_id,
    )
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| ServerError::not_found("playlist_not_found", "playlist does not exist"))?;

    let parent_track = sqlx::query!(
        "SELECT track_id, deleted_at, deleted_by FROM tracks WHERE track_id = $1 FOR UPDATE",
        membership.track_id,
    )
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| ServerError::not_found("track_not_found", "track does not exist"))?;

    let clamped_ts = clamp_edited_at(membership.added_at, server_now);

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
            if base_version == 0 && item_op == MutationOp::Upsert {
                return Ok(LwwOutcome::kept(existing.version, None));
            }
            if base_version != existing.version && item_op != MutationOp::Resurrect {
                return Err(ServerError::conflict(
                    "version_conflict",
                    "playlist_membership base_version mismatch",
                ));
            }
            let row = sqlx::query!(
                "UPDATE playlist_memberships
                 SET added_at = $3,
                     added_by = $4,
                     version = version + 1,
                     deleted_at = NULL,
                     deleted_by = NULL
                 WHERE playlist_id = $1 AND track_id = $2
                 RETURNING playlist_id, track_id, added_at, added_by, version, deleted_at, deleted_by",
                membership.playlist_id,
                membership.track_id,
                clamped_ts,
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
            return Ok(LwwOutcome::Applied {
                payload: serde_json::to_value(&out)?,
                new_version: out.version,
                op: MutationOp::Upsert,
                conflicts: Vec::new(),
                follow_ups: Vec::new(),
            });
        }

        if base_version != 0 && base_version > existing.version {
            return Err(ServerError::conflict(
                "version_conflict",
                "playlist_membership base_version mismatch",
            ));
        }

        let row = sqlx::query!(
            "UPDATE playlist_memberships
             SET added_at = $3,
                 added_by = $4,
                 version = version + 1,
                 deleted_at = NULL,
                 deleted_by = NULL
             WHERE playlist_id = $1 AND track_id = $2
             RETURNING playlist_id, track_id, added_at, added_by, version, deleted_at, deleted_by",
            membership.playlist_id,
            membership.track_id,
            clamped_ts,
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

        let mut follow_ups = Vec::new();
        if parent_playlist.deleted_at.is_some() {
            resurrect_playlist_if_tombstoned(tx, membership.playlist_id, &mut follow_ups).await?;
        }
        if parent_track.deleted_at.is_some() {
            resurrect_track_if_tombstoned(tx, membership.track_id, device_id, &mut follow_ups)
                .await?;
        }

        let conflict = make_resurrection_conflict(
            LwwConflictTarget {
                entity_type: CatalogEntityType::PlaylistMembership,
                entity_id: format!("{}:{}", out.playlist_id, out.track_id),
                track_id: Some(out.track_id),
                playlist_id: Some(out.playlist_id),
                field_name: "membership",
            },
            LwwConflictSide {
                value: Some("present".to_string()),
                edited_at: out.added_at,
                device_id: out.added_by,
            },
            existing.deleted_at,
            existing.deleted_by,
            server_now,
        );

        return Ok(LwwOutcome::Applied {
            payload: serde_json::to_value(&out)?,
            new_version: out.version,
            op: MutationOp::Resurrect,
            conflicts: vec![conflict],
            follow_ups,
        });
    }

    if base_version != 0 {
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
        clamped_ts,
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

    let mut follow_ups = Vec::new();
    let playlist_resurrected = if parent_playlist.deleted_at.is_some() {
        resurrect_playlist_if_tombstoned(tx, membership.playlist_id, &mut follow_ups).await?;
        true
    } else {
        false
    };
    let conflict = if parent_track.deleted_at.is_some() {
        resurrect_track_if_tombstoned(tx, membership.track_id, device_id, &mut follow_ups).await?;
        Some(make_resurrection_conflict(
            LwwConflictTarget {
                entity_type: CatalogEntityType::Track,
                entity_id: out.track_id.to_string(),
                track_id: Some(out.track_id),
                playlist_id: Some(out.playlist_id),
                field_name: "membership",
            },
            LwwConflictSide {
                value: Some("present".to_string()),
                edited_at: out.added_at,
                device_id: out.added_by,
            },
            parent_track.deleted_at,
            parent_track.deleted_by,
            server_now,
        ))
    } else if playlist_resurrected {
        Some(make_resurrection_conflict(
            LwwConflictTarget {
                entity_type: CatalogEntityType::Playlist,
                entity_id: out.playlist_id.to_string(),
                track_id: Some(out.track_id),
                playlist_id: Some(out.playlist_id),
                field_name: "membership",
            },
            LwwConflictSide {
                value: Some("present".to_string()),
                edited_at: out.added_at,
                device_id: out.added_by,
            },
            parent_playlist.deleted_at,
            parent_playlist.deleted_by,
            server_now,
        ))
    } else {
        None
    };

    Ok(LwwOutcome::Applied {
        payload: serde_json::to_value(&out)?,
        new_version: out.version,
        op: MutationOp::Upsert,
        conflicts: conflict.into_iter().collect(),
        follow_ups,
    })
}

async fn apply_track_tag_upsert(
    tx: &mut Transaction<'_, Postgres>,
    device_id: Uuid,
    base_version: i64,
    server_now: DateTime<Utc>,
    tag: &mut TrackTag,
) -> Result<LwwOutcome<TrackTag>, ServerError> {
    let parent_track = sqlx::query!(
        "SELECT track_id, deleted_at, deleted_by FROM tracks WHERE track_id = $1 FOR UPDATE",
        tag.track_id,
    )
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| ServerError::not_found("track_not_found", "track does not exist"))?;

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
        let mut follow_ups = Vec::new();
        let conflicts = if parent_track.deleted_at.is_some() {
            vec![
                resurrect_parent_track_for_tag(
                    tx,
                    &out,
                    device_id,
                    parent_track.deleted_at,
                    parent_track.deleted_by,
                    server_now,
                    &mut follow_ups,
                )
                .await?,
            ]
        } else {
            Vec::new()
        };
        return Ok(LwwOutcome::Applied {
            payload: out,
            new_version,
            op: MutationOp::Upsert,
            conflicts,
            follow_ups,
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
        let mut follow_ups = Vec::new();
        let conflicts = if parent_track.deleted_at.is_some() {
            vec![
                resurrect_parent_track_for_tag(
                    tx,
                    &out,
                    device_id,
                    parent_track.deleted_at,
                    parent_track.deleted_by,
                    server_now,
                    &mut follow_ups,
                )
                .await?,
            ]
        } else {
            Vec::new()
        };
        return Ok(LwwOutcome::Applied {
            payload: out,
            new_version,
            op: MutationOp::Upsert,
            conflicts,
            follow_ups,
        });
    }

    if tag.field_value == existing.field_value {
        if parent_track.deleted_at.is_some() {
            let existing_tag = TrackTag {
                track_id: existing.track_id,
                field_name: existing.field_name,
                field_value: existing.field_value,
                edited_at: existing.edited_at,
                edited_by: existing.edited_by,
                version: existing.version,
            };
            let mut follow_ups = Vec::new();
            let conflict = resurrect_parent_track_for_tag(
                tx,
                &existing_tag,
                device_id,
                parent_track.deleted_at,
                parent_track.deleted_by,
                server_now,
                &mut follow_ups,
            )
            .await?;
            return Ok(LwwOutcome::KeptExisting {
                existing_version: existing.version,
                conflicts: vec![conflict],
                follow_ups,
            });
        }
        return Ok(LwwOutcome::kept(existing.version, None));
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
        let new_version = out.version;
        let mut follow_ups = Vec::new();
        let mut conflicts = Vec::new();
        if parent_track.deleted_at.is_some() {
            conflicts.push(
                resurrect_parent_track_for_tag(
                    tx,
                    &out,
                    device_id,
                    parent_track.deleted_at,
                    parent_track.deleted_by,
                    server_now,
                    &mut follow_ups,
                )
                .await?,
            );
        }
        conflicts.push(make_lww_conflict(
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
        ));
        Ok(LwwOutcome::Applied {
            payload: out,
            new_version,
            op: MutationOp::Upsert,
            conflicts,
            follow_ups,
        })
    } else if parent_track.deleted_at.is_some() {
        let existing_tag = TrackTag {
            track_id: existing.track_id,
            field_name: existing.field_name,
            field_value: existing.field_value,
            edited_at: existing.edited_at,
            edited_by: existing.edited_by,
            version: existing.version,
        };
        let mut follow_ups = Vec::new();
        let resurrection_conflict = resurrect_parent_track_for_tag(
            tx,
            &existing_tag,
            device_id,
            parent_track.deleted_at,
            parent_track.deleted_by,
            server_now,
            &mut follow_ups,
        )
        .await?;
        let lww_conflict = make_lww_conflict(
            LwwConflictTarget {
                entity_type: CatalogEntityType::TrackTag,
                entity_id,
                track_id: Some(existing_tag.track_id),
                playlist_id: None,
                field_name: &existing_tag.field_name,
            },
            LwwConflictSide {
                value: existing_tag.field_value,
                edited_at: existing_tag.edited_at,
                device_id: existing_tag.edited_by,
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
            conflicts: vec![resurrection_conflict, lww_conflict],
            follow_ups,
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
        Ok(LwwOutcome::kept(existing.version, Some(conflict)))
    }
}

async fn resurrect_parent_track_for_tag(
    tx: &mut Transaction<'_, Postgres>,
    tag: &TrackTag,
    origin_device_id: Uuid,
    deleted_at: Option<DateTime<Utc>>,
    deleted_by: Option<Uuid>,
    server_now: DateTime<Utc>,
    follow_ups: &mut Vec<CatalogFollowUp>,
) -> Result<SyncConflict, ServerError> {
    resurrect_track_if_tombstoned(tx, tag.track_id, origin_device_id, follow_ups).await?;
    ensure_track_has_live_membership(tx, tag.track_id, follow_ups).await?;
    Ok(make_resurrection_conflict(
        LwwConflictTarget {
            entity_type: CatalogEntityType::TrackTag,
            entity_id: format!("{}:{}", tag.track_id, tag.field_name),
            track_id: Some(tag.track_id),
            playlist_id: None,
            field_name: &tag.field_name,
        },
        LwwConflictSide {
            value: tag.field_value.clone(),
            edited_at: tag.edited_at,
            device_id: tag.edited_by,
        },
        deleted_at,
        deleted_by,
        server_now,
    ))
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
