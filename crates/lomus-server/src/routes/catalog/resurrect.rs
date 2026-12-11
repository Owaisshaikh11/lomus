use super::lww::{CatalogFollowUp, LwwConflictSide, LwwConflictTarget};
use super::mutations::map_case_collision;
use crate::error::ServerError;
use chrono::{DateTime, Utc};
use lomus_core::{
    CatalogEntityType, ConflictKind, MutationOp, Playlist, PlaylistMembership, SyncConflict, Track,
};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

pub(super) fn make_resurrection_conflict(
    target: LwwConflictTarget<'_>,
    winner: LwwConflictSide,
    deleted_at: Option<DateTime<Utc>>,
    deleted_by: Option<Uuid>,
    created_at: DateTime<Utc>,
) -> SyncConflict {
    SyncConflict {
        conflict_id: Uuid::new_v4(),
        conflict_kind: ConflictKind::Resurrection,
        entity_type: target.entity_type,
        entity_id: target.entity_id,
        track_id: target.track_id,
        playlist_id: target.playlist_id,
        field_name: target.field_name.to_string(),
        winning_value: winner.value,
        winning_edited_at: Some(winner.edited_at),
        winning_device_id: Some(winner.device_id),
        losing_value: Some("tombstoned".to_string()),
        losing_edited_at: deleted_at,
        losing_device_id: deleted_by,
        created_at,
        resolved_at: None,
        resolution: None,
        resolved_by: None,
    }
}

pub(super) async fn restore_track_deliveries_on_resurrection(
    tx: &mut Transaction<'_, Postgres>,
    track_id: Uuid,
    origin_device_id: Uuid,
) -> Result<(), ServerError> {
    let track_id_str = track_id.to_string();
    // Reset both 'not_needed' rows and non-origin 'delivered' rows (whose local
    // .lomus/trash/ copy may have been purged after 30 days) back to 'pending'.
    // Devices that still hold the copy in trash restore it locally before Phase 5
    // and re-ack Delivered without re-downloading.
    sqlx::query!(
        "UPDATE blob_deliveries
         SET state = 'pending',
             updated_at = now()
         WHERE blob_kind = 'track'
           AND blob_id = $1
           AND (
               state = 'not_needed'
               OR (state = 'delivered' AND device_id <> $2)
           )",
        track_id_str,
        origin_device_id,
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        "INSERT INTO blob_deliveries (blob_kind, blob_id, device_id, state, updated_at)
         SELECT 'track', $1, d.device_id, 'pending', now()
         FROM devices d
         WHERE d.revoked_at IS NULL
         ON CONFLICT (blob_kind, blob_id, device_id) DO NOTHING",
        track_id_str,
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub(super) async fn resurrect_playlist_if_tombstoned(
    tx: &mut Transaction<'_, Postgres>,
    playlist_id: Uuid,
    follow_ups: &mut Vec<CatalogFollowUp>,
) -> Result<(), ServerError> {
    let Some(tombstoned_name) = sqlx::query_scalar!(
        "SELECT name FROM playlists WHERE playlist_id = $1 AND deleted_at IS NOT NULL FOR UPDATE",
        playlist_id,
    )
    .fetch_optional(&mut **tx)
    .await?
    else {
        return Ok(());
    };

    let row = sqlx::query!(
        "UPDATE playlists
         SET deleted_at = NULL,
             deleted_by = NULL,
             version = version + 1
         WHERE playlist_id = $1 AND deleted_at IS NOT NULL
         RETURNING playlist_id, name, name_edited_at, name_edited_by, version, deleted_at, deleted_by",
        playlist_id,
    )
    .fetch_one(&mut **tx)
    .await
    .map_err(|err| {
        map_case_collision(
            err,
            CatalogEntityType::Playlist,
            &playlist_id.to_string(),
            &tombstoned_name,
        )
    })?;

    let playlist = Playlist {
        playlist_id: row.playlist_id,
        name: row.name,
        name_edited_at: row.name_edited_at,
        name_edited_by: row.name_edited_by,
        version: row.version,
        deleted_at: row.deleted_at,
        deleted_by: row.deleted_by,
    };
    follow_ups.push(CatalogFollowUp {
        entity_type: CatalogEntityType::Playlist,
        entity_id: playlist.playlist_id.to_string(),
        op: MutationOp::Resurrect,
        payload: serde_json::to_value(&playlist)?,
    });
    Ok(())
}

pub(super) async fn resurrect_track_if_tombstoned(
    tx: &mut Transaction<'_, Postgres>,
    track_id: Uuid,
    origin_device_id: Uuid,
    follow_ups: &mut Vec<CatalogFollowUp>,
) -> Result<Option<Track>, ServerError> {
    let Some(tombstoned_filename) = sqlx::query_scalar!(
        "SELECT canonical_filename FROM tracks WHERE track_id = $1 AND deleted_at IS NOT NULL FOR UPDATE",
        track_id,
    )
    .fetch_optional(&mut **tx)
    .await?
    else {
        return Ok(None);
    };

    let row = sqlx::query!(
        "UPDATE tracks
         SET deleted_at = NULL,
             deleted_by = NULL,
             version = version + 1
         WHERE track_id = $1 AND deleted_at IS NOT NULL
         RETURNING track_id, codec, stream_hash, byte_size, duration_ms,
                   sample_rate_hz, channels, bit_depth, canonical_filename,
                   filename_edited_at, filename_edited_by, blob_state, date_added,
                   version, deleted_at, deleted_by",
        track_id,
    )
    .fetch_one(&mut **tx)
    .await
    .map_err(|err| {
        map_case_collision(
            err,
            CatalogEntityType::Track,
            &track_id.to_string(),
            &tombstoned_filename,
        )
    })?;

    restore_track_deliveries_on_resurrection(tx, track_id, origin_device_id).await?;

    let track = Track {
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
    follow_ups.push(CatalogFollowUp {
        entity_type: CatalogEntityType::Track,
        entity_id: track.track_id.to_string(),
        op: MutationOp::Resurrect,
        payload: serde_json::to_value(&track)?,
    });
    Ok(Some(track))
}

/// Ensures a resurrected **Track** has at least one live **Playlist Membership** by
/// resurrecting its most recently tombstoned membership (and **Playlist** if needed).
pub(super) async fn ensure_track_has_live_membership(
    tx: &mut Transaction<'_, Postgres>,
    track_id: Uuid,
    follow_ups: &mut Vec<CatalogFollowUp>,
) -> Result<(), ServerError> {
    let live_count: i64 = sqlx::query_scalar!(
        "SELECT COUNT(*) FROM playlist_memberships WHERE track_id = $1 AND deleted_at IS NULL",
        track_id,
    )
    .fetch_one(&mut **tx)
    .await?
    .unwrap_or(0);

    if live_count > 0 {
        return Ok(());
    }

    let Some(latest_deleted) = sqlx::query!(
        "SELECT playlist_id, track_id
         FROM playlist_memberships
         WHERE track_id = $1 AND deleted_at IS NOT NULL
         ORDER BY deleted_at DESC, version DESC
         LIMIT 1
         FOR UPDATE",
        track_id,
    )
    .fetch_optional(&mut **tx)
    .await?
    else {
        return Ok(());
    };

    resurrect_playlist_if_tombstoned(tx, latest_deleted.playlist_id, follow_ups).await?;

    let row = sqlx::query!(
        "UPDATE playlist_memberships
         SET deleted_at = NULL,
             deleted_by = NULL,
             version = version + 1
         WHERE playlist_id = $1 AND track_id = $2
         RETURNING playlist_id, track_id, added_at, added_by, version, deleted_at, deleted_by",
        latest_deleted.playlist_id,
        latest_deleted.track_id,
    )
    .fetch_one(&mut **tx)
    .await?;

    let membership = PlaylistMembership {
        playlist_id: row.playlist_id,
        track_id: row.track_id,
        added_at: row.added_at,
        added_by: row.added_by,
        version: row.version,
        deleted_at: row.deleted_at,
        deleted_by: row.deleted_by,
    };
    follow_ups.push(CatalogFollowUp {
        entity_type: CatalogEntityType::PlaylistMembership,
        entity_id: format!("{}:{}", membership.playlist_id, membership.track_id),
        op: MutationOp::Resurrect,
        payload: serde_json::to_value(&membership)?,
    });
    Ok(())
}
