use crate::error::ServerError;
use crate::routes::catalog::lww::{
    LwwConflictSide, LwwConflictTarget, MutationOutcome, clamp_edited_at,
};
use crate::routes::catalog::resurrect::{
    make_resurrection_conflict, resurrect_playlist_if_tombstoned, resurrect_track_if_tombstoned,
};
use crate::routes::catalog::rows::PlaylistMembershipRow;
use chrono::{DateTime, Utc};
use lomus_core::{CatalogEntityType, MutationOp, PlaylistMembership};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

pub(super) async fn apply_membership_upsert(
    tx: &mut Transaction<'_, Postgres>,
    device_id: Uuid,
    item_op: MutationOp,
    base_version: i64,
    server_now: DateTime<Utc>,
    membership: &PlaylistMembership,
) -> Result<MutationOutcome<serde_json::Value>, ServerError> {
    // Canonical lock order: playlists -> tracks -> playlist_memberships.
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

    if let Some(existing) = sqlx::query_as!(
        PlaylistMembershipRow,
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
                return Ok(MutationOutcome::kept(existing.version, None));
            }
            if base_version != existing.version && item_op != MutationOp::Resurrect {
                return Err(ServerError::conflict(
                    "version_conflict",
                    "playlist_membership base_version mismatch",
                ));
            }
            let row = sqlx::query_as!(
                PlaylistMembershipRow,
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

            let out: PlaylistMembership = row.into();
            return Ok(MutationOutcome::Applied {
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

        let row = sqlx::query_as!(
            PlaylistMembershipRow,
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

        let out: PlaylistMembership = row.into();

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

        return Ok(MutationOutcome::Applied {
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

    let row = sqlx::query_as!(
        PlaylistMembershipRow,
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

    let out: PlaylistMembership = row.into();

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

    Ok(MutationOutcome::Applied {
        payload: serde_json::to_value(&out)?,
        new_version: out.version,
        op: MutationOp::Upsert,
        conflicts: conflict.into_iter().collect(),
        follow_ups,
    })
}
