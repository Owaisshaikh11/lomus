use super::lww::{CatalogFollowUp, LwwOutcome};
use crate::error::ServerError;
use chrono::{DateTime, Utc};
use lomus_core::{
    CatalogEntityType, MutationOp, Playlist, PlaylistMembership, Track, truncate_utc_micros,
};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

pub(super) async fn apply_membership_tombstone(
    tx: &mut Transaction<'_, Postgres>,
    device_id: Uuid,
    base_version: i64,
    server_now: DateTime<Utc>,
    membership: &PlaylistMembership,
    r2_keys_to_delete: &mut Vec<String>,
) -> Result<LwwOutcome<serde_json::Value>, ServerError> {
    // Lock the parent Track first (canonical order: playlists -> tracks -> playlist_memberships)
    // so concurrent membership upserts/tombstones serialize on the Track's orphan check.
    let _track_lock = sqlx::query_scalar!(
        "SELECT track_id FROM tracks WHERE track_id = $1 FOR UPDATE",
        membership.track_id,
    )
    .fetch_optional(&mut **tx)
    .await?;

    let existing = sqlx::query!(
        "SELECT playlist_id, track_id, added_at, added_by, version, deleted_at, deleted_by
         FROM playlist_memberships
         WHERE playlist_id = $1 AND track_id = $2
         FOR UPDATE",
        membership.playlist_id,
        membership.track_id,
    )
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| {
        ServerError::not_found("membership_not_found", "playlist_membership does not exist")
    })?;

    if existing.deleted_at.is_some() {
        return Ok(LwwOutcome::kept(existing.version, None));
    }

    if existing.version != base_version {
        return Err(ServerError::conflict(
            "version_conflict",
            "playlist_membership base_version mismatch",
        ));
    }

    let deleted_at = truncate_utc_micros(server_now);
    let row = sqlx::query!(
        "UPDATE playlist_memberships
         SET deleted_at = $3,
             deleted_by = $4,
             version = version + 1
         WHERE playlist_id = $1 AND track_id = $2
         RETURNING playlist_id, track_id, added_at, added_by, version, deleted_at, deleted_by",
        membership.playlist_id,
        membership.track_id,
        deleted_at,
        device_id,
    )
    .fetch_one(&mut **tx)
    .await?;

    let updated = PlaylistMembership {
        playlist_id: row.playlist_id,
        track_id: row.track_id,
        added_at: row.added_at,
        added_by: row.added_by,
        version: row.version,
        deleted_at: row.deleted_at,
        deleted_by: row.deleted_by,
    };

    let mut follow_ups = Vec::new();
    tombstone_track_if_orphan(
        tx,
        membership.track_id,
        device_id,
        deleted_at,
        r2_keys_to_delete,
        &mut follow_ups,
    )
    .await?;

    Ok(LwwOutcome::Applied {
        payload: serde_json::to_value(&updated)?,
        new_version: updated.version,
        op: MutationOp::Tombstone,
        conflicts: Vec::new(),
        follow_ups,
    })
}

pub(super) async fn apply_playlist_tombstone(
    tx: &mut Transaction<'_, Postgres>,
    device_id: Uuid,
    base_version: i64,
    server_now: DateTime<Utc>,
    playlist: &Playlist,
    r2_keys_to_delete: &mut Vec<String>,
) -> Result<LwwOutcome<serde_json::Value>, ServerError> {
    let existing = sqlx::query!(
        "SELECT playlist_id, name, name_edited_at, name_edited_by, version, deleted_at, deleted_by
         FROM playlists
         WHERE playlist_id = $1
         FOR UPDATE",
        playlist.playlist_id,
    )
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| ServerError::not_found("playlist_not_found", "playlist does not exist"))?;

    if existing.deleted_at.is_some() {
        return Ok(LwwOutcome::kept(existing.version, None));
    }

    if existing.version != base_version {
        return Err(ServerError::conflict(
            "version_conflict",
            "playlist base_version mismatch",
        ));
    }

    // Lock all referenced Tracks in deterministic ID order before updating memberships.
    let _locked_tracks = sqlx::query_scalar!(
        "SELECT t.track_id
         FROM tracks t
         JOIN playlist_memberships pm ON pm.track_id = t.track_id
         WHERE pm.playlist_id = $1 AND pm.deleted_at IS NULL
         ORDER BY t.track_id
         FOR UPDATE OF t",
        playlist.playlist_id,
    )
    .fetch_all(&mut **tx)
    .await?;

    let deleted_at = truncate_utc_micros(server_now);
    let row = sqlx::query!(
        "UPDATE playlists
         SET deleted_at = $2,
             deleted_by = $3,
             version = version + 1
         WHERE playlist_id = $1
         RETURNING playlist_id, name, name_edited_at, name_edited_by, version, deleted_at, deleted_by",
        playlist.playlist_id,
        deleted_at,
        device_id,
    )
    .fetch_one(&mut **tx)
    .await?;

    let updated = Playlist {
        playlist_id: row.playlist_id,
        name: row.name,
        name_edited_at: row.name_edited_at,
        name_edited_by: row.name_edited_by,
        version: row.version,
        deleted_at: row.deleted_at,
        deleted_by: row.deleted_by,
    };

    let tombstoned_memberships = sqlx::query!(
        "UPDATE playlist_memberships
         SET deleted_at = $2,
             deleted_by = $3,
             version = version + 1
         WHERE playlist_id = $1 AND deleted_at IS NULL
         RETURNING playlist_id, track_id, added_at, added_by, version, deleted_at, deleted_by",
        playlist.playlist_id,
        deleted_at,
        device_id,
    )
    .fetch_all(&mut **tx)
    .await?;

    let mut follow_ups = Vec::new();
    for m_row in tombstoned_memberships {
        let track_id = m_row.track_id;
        follow_ups.push(membership_follow_up(PlaylistMembership {
            playlist_id: m_row.playlist_id,
            track_id,
            added_at: m_row.added_at,
            added_by: m_row.added_by,
            version: m_row.version,
            deleted_at: m_row.deleted_at,
            deleted_by: m_row.deleted_by,
        })?);
        tombstone_track_if_orphan(
            tx,
            track_id,
            device_id,
            deleted_at,
            r2_keys_to_delete,
            &mut follow_ups,
        )
        .await?;
    }

    Ok(LwwOutcome::Applied {
        payload: serde_json::to_value(&updated)?,
        new_version: updated.version,
        op: MutationOp::Tombstone,
        conflicts: Vec::new(),
        follow_ups,
    })
}

pub(super) async fn apply_track_tombstone(
    tx: &mut Transaction<'_, Postgres>,
    device_id: Uuid,
    base_version: i64,
    server_now: DateTime<Utc>,
    track: &Track,
    r2_keys_to_delete: &mut Vec<String>,
) -> Result<LwwOutcome<serde_json::Value>, ServerError> {
    let existing = sqlx::query!(
        "SELECT version, deleted_at FROM tracks WHERE track_id = $1 FOR UPDATE",
        track.track_id,
    )
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| ServerError::not_found("track_not_found", "track does not exist"))?;

    if existing.deleted_at.is_some() {
        return Ok(LwwOutcome::kept(existing.version, None));
    }

    if existing.version != base_version {
        return Err(ServerError::conflict(
            "version_conflict",
            "track base_version mismatch",
        ));
    }

    let deleted_at = truncate_utc_micros(server_now);
    let (track_follow_up, follow_ups) = tombstone_live_track_and_memberships(
        tx,
        track.track_id,
        device_id,
        deleted_at,
        r2_keys_to_delete,
    )
    .await?
    .ok_or_else(|| ServerError::not_found("track_not_found", "track does not exist"))?;

    let new_version = track_follow_up
        .payload
        .get("version")
        .and_then(|v| v.as_i64())
        .unwrap_or(existing.version + 1);

    Ok(LwwOutcome::Applied {
        payload: track_follow_up.payload,
        new_version,
        op: MutationOp::Tombstone,
        conflicts: Vec::new(),
        follow_ups,
    })
}

pub(crate) async fn tombstone_live_track_and_memberships(
    tx: &mut Transaction<'_, Postgres>,
    track_id: Uuid,
    device_id: Uuid,
    deleted_at: DateTime<Utc>,
    r2_keys_to_delete: &mut Vec<String>,
) -> Result<Option<(CatalogFollowUp, Vec<CatalogFollowUp>)>, ServerError> {
    let Some(track_follow_up) =
        tombstone_track_if_live(tx, track_id, device_id, deleted_at, r2_keys_to_delete).await?
    else {
        return Ok(None);
    };

    let tombstoned_memberships = sqlx::query!(
        "UPDATE playlist_memberships
         SET deleted_at = $2,
             deleted_by = $3,
             version = version + 1
         WHERE track_id = $1 AND deleted_at IS NULL
         RETURNING playlist_id, track_id, added_at, added_by, version, deleted_at, deleted_by",
        track_id,
        deleted_at,
        device_id,
    )
    .fetch_all(&mut **tx)
    .await?;

    let mut follow_ups = Vec::with_capacity(tombstoned_memberships.len());
    for m_row in tombstoned_memberships {
        follow_ups.push(membership_follow_up(PlaylistMembership {
            playlist_id: m_row.playlist_id,
            track_id: m_row.track_id,
            added_at: m_row.added_at,
            added_by: m_row.added_by,
            version: m_row.version,
            deleted_at: m_row.deleted_at,
            deleted_by: m_row.deleted_by,
        })?);
    }

    Ok(Some((track_follow_up, follow_ups)))
}

fn membership_follow_up(membership: PlaylistMembership) -> Result<CatalogFollowUp, ServerError> {
    Ok(CatalogFollowUp {
        entity_type: CatalogEntityType::PlaylistMembership,
        entity_id: format!("{}:{}", membership.playlist_id, membership.track_id),
        op: MutationOp::Tombstone,
        payload: serde_json::to_value(&membership)?,
    })
}

async fn tombstone_track_if_orphan(
    tx: &mut Transaction<'_, Postgres>,
    track_id: Uuid,
    device_id: Uuid,
    deleted_at: DateTime<Utc>,
    r2_keys_to_delete: &mut Vec<String>,
    follow_ups: &mut Vec<CatalogFollowUp>,
) -> Result<(), ServerError> {
    let remaining_live: i64 = sqlx::query_scalar!(
        "SELECT COUNT(*) FROM playlist_memberships WHERE track_id = $1 AND deleted_at IS NULL",
        track_id,
    )
    .fetch_one(&mut **tx)
    .await?
    .unwrap_or(0);

    if remaining_live == 0
        && let Some(track_follow_up) =
            tombstone_track_if_live(tx, track_id, device_id, deleted_at, r2_keys_to_delete).await?
    {
        follow_ups.push(track_follow_up);
    }
    Ok(())
}

async fn tombstone_track_if_live(
    tx: &mut Transaction<'_, Postgres>,
    track_id: Uuid,
    device_id: Uuid,
    deleted_at: DateTime<Utc>,
    r2_keys_to_delete: &mut Vec<String>,
) -> Result<Option<CatalogFollowUp>, ServerError> {
    let Some(row) = sqlx::query!(
        "UPDATE tracks
         SET deleted_at = $2,
             deleted_by = $3,
             version = version + 1
         WHERE track_id = $1 AND deleted_at IS NULL
         RETURNING track_id, codec, stream_hash, byte_size, duration_ms,
                   sample_rate_hz, channels, bit_depth, canonical_filename,
                   filename_edited_at, filename_edited_by, blob_state, date_added,
                   version, deleted_at, deleted_by",
        track_id,
        deleted_at,
        device_id,
    )
    .fetch_optional(&mut **tx)
    .await?
    else {
        return Ok(None);
    };

    let track_id_str = track_id.to_string();
    sqlx::query!(
        "UPDATE blob_deliveries
         SET state = 'not_needed',
             updated_at = now()
         WHERE blob_kind = 'track'
           AND blob_id = $1
           AND (state = 'pending' OR device_id = $2)",
        track_id_str,
        device_id,
    )
    .execute(&mut **tx)
    .await?;

    if let Some(r2_key) = sqlx::query_scalar!(
        "DELETE FROM r2_staged_blobs
         WHERE blob_kind = 'track' AND blob_id = $1
         RETURNING r2_key",
        track_id_str,
    )
    .fetch_optional(&mut **tx)
    .await?
    {
        r2_keys_to_delete.push(r2_key);
    }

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

    Ok(Some(CatalogFollowUp {
        entity_type: CatalogEntityType::Track,
        entity_id: track_id_str,
        op: MutationOp::Tombstone,
        payload: serde_json::to_value(&track)?,
    }))
}
