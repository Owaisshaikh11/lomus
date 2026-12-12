use super::cover_art::record_blob_deliveries_for_upsert;
use super::map_case_collision;
use crate::error::ServerError;
use crate::routes::catalog::lww::{
    ExistingLwwState, LwwConflictTarget, LwwFieldState, LwwUpsertDecision, MutationOutcome,
    clamp_edited_at, decide_lww_upsert,
};
use crate::routes::catalog::resurrect::{
    ensure_track_has_live_membership, restore_track_deliveries_on_resurrection,
};
use crate::routes::catalog::rows::{PlaylistRow, TrackRow};
use chrono::{DateTime, Utc};
use lomus_core::{BlobKind, CatalogEntityType, MutationOp, Playlist, Track};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

pub(super) async fn apply_playlist_upsert(
    tx: &mut Transaction<'_, Postgres>,
    device_id: Uuid,
    base_version: i64,
    server_now: DateTime<Utc>,
    playlist: &Playlist,
) -> Result<MutationOutcome<Playlist>, ServerError> {
    let clamped_ts = clamp_edited_at(playlist.name_edited_at, server_now);

    let existing = sqlx::query_as!(
        PlaylistRow,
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
        let row = sqlx::query_as!(
            PlaylistRow,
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

        let out: Playlist = row.into();
        let new_version = out.version;
        return Ok(MutationOutcome::Applied {
            payload: out,
            new_version,
            op: MutationOp::Upsert,
            conflicts: Vec::new(),
            follow_ups: Vec::new(),
        });
    };

    let existing_version = existing.version;
    let incoming = LwwFieldState {
        value: playlist.name.clone(),
        edited_at: clamped_ts,
        device_id,
    };
    let decision = decide_lww_upsert(
        base_version,
        incoming,
        ExistingLwwState {
            field: LwwFieldState {
                value: existing.name,
                edited_at: existing.name_edited_at,
                device_id: existing.name_edited_by,
            },
            version: existing.version,
            deleted_at: existing.deleted_at,
            deleted_by: existing.deleted_by,
            target: LwwConflictTarget {
                entity_type: CatalogEntityType::Playlist,
                entity_id: playlist.playlist_id.to_string(),
                track_id: None,
                playlist_id: Some(playlist.playlist_id),
                field_name: "name",
            },
        },
        server_now,
    );

    match decision {
        LwwUpsertDecision::Apply {
            target_field,
            was_tombstoned,
            conflicts,
        } => {
            let row = sqlx::query_as!(
                PlaylistRow,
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
                target_field.value,
                target_field.edited_at,
                target_field.device_id,
            )
            .fetch_one(&mut **tx)
            .await
            .map_err(|err| {
                map_case_collision(
                    err,
                    CatalogEntityType::Playlist,
                    &playlist.playlist_id.to_string(),
                    &target_field.value,
                )
            })?;

            let out: Playlist = row.into();
            let new_version = out.version;
            Ok(MutationOutcome::Applied {
                payload: out,
                new_version,
                op: if was_tombstoned {
                    MutationOp::Resurrect
                } else {
                    MutationOp::Upsert
                },
                conflicts,
                follow_ups: Vec::new(),
            })
        }
        LwwUpsertDecision::KeepExisting { conflict } => {
            Ok(MutationOutcome::kept(existing_version, conflict))
        }
    }
}

pub(super) async fn apply_track_upsert(
    tx: &mut Transaction<'_, Postgres>,
    device_id: Uuid,
    base_version: i64,
    server_now: DateTime<Utc>,
    track: &Track,
) -> Result<MutationOutcome<Track>, ServerError> {
    let clamped_ts = clamp_edited_at(track.filename_edited_at, server_now);

    let existing = sqlx::query_as!(
        TrackRow,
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
        let row = sqlx::query_as!(
            TrackRow,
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

        let out: Track = row.into();
        record_blob_deliveries_for_upsert(
            tx,
            BlobKind::Track,
            &out.track_id.to_string(),
            device_id,
        )
        .await?;
        let new_version = out.version;
        return Ok(MutationOutcome::Applied {
            payload: out,
            new_version,
            op: MutationOp::Upsert,
            conflicts: Vec::new(),
            follow_ups: Vec::new(),
        });
    };

    let existing_version = existing.version;
    let existing_id = existing.track_id;
    let incoming = LwwFieldState {
        value: track.canonical_filename.clone(),
        edited_at: clamped_ts,
        device_id,
    };
    let decision = decide_lww_upsert(
        base_version,
        incoming,
        ExistingLwwState {
            field: LwwFieldState {
                value: existing.canonical_filename,
                edited_at: existing.filename_edited_at,
                device_id: existing.filename_edited_by,
            },
            version: existing.version,
            deleted_at: existing.deleted_at,
            deleted_by: existing.deleted_by,
            target: LwwConflictTarget {
                entity_type: CatalogEntityType::Track,
                entity_id: existing_id.to_string(),
                track_id: Some(existing_id),
                playlist_id: None,
                field_name: "canonical_filename",
            },
        },
        server_now,
    );

    match decision {
        LwwUpsertDecision::Apply {
            target_field,
            was_tombstoned,
            conflicts,
        } => {
            let row = sqlx::query_as!(
                TrackRow,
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
                target_field.value,
                target_field.edited_at,
                target_field.device_id,
                track.blob_state,
            )
            .fetch_one(&mut **tx)
            .await
            .map_err(|err| {
                map_case_collision(
                    err,
                    CatalogEntityType::Track,
                    &track.track_id.to_string(),
                    &target_field.value,
                )
            })?;

            let out: Track = row.into();
            let mut follow_ups = Vec::new();
            if was_tombstoned {
                restore_track_deliveries_on_resurrection(tx, out.track_id, device_id).await?;
                ensure_track_has_live_membership(tx, out.track_id, &mut follow_ups).await?;
            }
            record_blob_deliveries_for_upsert(
                tx,
                BlobKind::Track,
                &out.track_id.to_string(),
                device_id,
            )
            .await?;
            let new_version = out.version;
            Ok(MutationOutcome::Applied {
                payload: out,
                new_version,
                op: if was_tombstoned {
                    MutationOp::Resurrect
                } else {
                    MutationOp::Upsert
                },
                conflicts,
                follow_ups,
            })
        }
        LwwUpsertDecision::KeepExisting { conflict } => {
            record_blob_deliveries_for_upsert(
                tx,
                BlobKind::Track,
                &existing_id.to_string(),
                device_id,
            )
            .await?;
            Ok(MutationOutcome::kept(existing_version, conflict))
        }
    }
}
