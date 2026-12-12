use crate::error::ServerError;
use crate::routes::catalog::lww::{
    CatalogFollowUp, LwwConflictSide, LwwConflictTarget, MutationOutcome, clamp_edited_at,
    lww_incoming_wins, make_lww_conflict,
};
use crate::routes::catalog::resurrect::{
    ensure_track_has_live_membership, make_resurrection_conflict, resurrect_track_if_tombstoned,
};
use crate::routes::catalog::rows::TrackTagRow;
use chrono::{DateTime, Utc};
use lomus_core::{CatalogEntityType, MutationOp, SyncConflict, TrackTag};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

pub(super) async fn apply_track_tag_upsert(
    tx: &mut Transaction<'_, Postgres>,
    device_id: Uuid,
    base_version: i64,
    server_now: DateTime<Utc>,
    tag: &TrackTag,
) -> Result<MutationOutcome<TrackTag>, ServerError> {
    let parent_track = sqlx::query!(
        "SELECT track_id, deleted_at, deleted_by FROM tracks WHERE track_id = $1 FOR UPDATE",
        tag.track_id,
    )
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| ServerError::not_found("track_not_found", "track does not exist"))?;

    let clamped_ts = clamp_edited_at(tag.edited_at, server_now);

    let existing = sqlx::query_as!(
        TrackTagRow,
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
        let row = sqlx::query_as!(
            TrackTagRow,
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

        let out: TrackTag = row.into();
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
        return Ok(MutationOutcome::Applied {
            payload: out,
            new_version,
            op: MutationOp::Upsert,
            conflicts,
            follow_ups,
        });
    };

    if base_version == existing.version {
        let row = sqlx::query_as!(
            TrackTagRow,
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

        let out: TrackTag = row.into();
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
        return Ok(MutationOutcome::Applied {
            payload: out,
            new_version,
            op: MutationOp::Upsert,
            conflicts,
            follow_ups,
        });
    }

    if tag.field_value == existing.field_value {
        if parent_track.deleted_at.is_some() {
            let existing_version = existing.version;
            let existing_tag: TrackTag = existing.into();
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
            return Ok(MutationOutcome::KeptExisting {
                existing_version,
                conflicts: vec![conflict],
                follow_ups,
            });
        }
        return Ok(MutationOutcome::kept(existing.version, None));
    }

    let entity_id = format!("{}:{}", tag.track_id, tag.field_name);
    if lww_incoming_wins(
        clamped_ts,
        device_id,
        existing.edited_at,
        existing.edited_by,
    ) {
        let row = sqlx::query_as!(
            TrackTagRow,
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

        let out: TrackTag = row.into();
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
        Ok(MutationOutcome::Applied {
            payload: out,
            new_version,
            op: MutationOp::Upsert,
            conflicts,
            follow_ups,
        })
    } else if parent_track.deleted_at.is_some() {
        let existing_tag: TrackTag = existing.into();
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
        Ok(MutationOutcome::KeptExisting {
            existing_version: existing_tag.version,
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
        Ok(MutationOutcome::kept(existing.version, Some(conflict)))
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
