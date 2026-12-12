use super::append_changelog;
use super::resurrect::make_resurrection_conflict;
use crate::error::ServerError;
use chrono::{DateTime, Duration, Utc};
use lomus_core::{
    CONFLICT_PRUNE_DAYS, CatalogEntityType, ConflictKind, ConflictResolution,
    DEFAULT_MAX_CLOCK_SKEW_SECS, MutationOp, SyncConflict, truncate_utc_micros,
};
use serde::Serialize;
use sqlx::{Postgres, Transaction};
use std::cmp::Ordering;
use uuid::Uuid;

pub(super) struct CatalogFollowUp {
    pub entity_type: CatalogEntityType,
    pub entity_id: String,
    pub op: MutationOp,
    pub payload: serde_json::Value,
}

pub(super) enum MutationOutcome<T> {
    Applied {
        payload: T,
        new_version: i64,
        op: MutationOp,
        conflicts: Vec<SyncConflict>,
        follow_ups: Vec<CatalogFollowUp>,
    },
    KeptExisting {
        existing_version: i64,
        conflicts: Vec<SyncConflict>,
        follow_ups: Vec<CatalogFollowUp>,
    },
}

impl<T: Serialize> MutationOutcome<T> {
    pub(super) fn kept(existing_version: i64, conflict: Option<SyncConflict>) -> Self {
        Self::KeptExisting {
            existing_version,
            conflicts: conflict.into_iter().collect(),
            follow_ups: Vec::new(),
        }
    }

    pub(super) fn into_json(self) -> Result<MutationOutcome<serde_json::Value>, ServerError> {
        match self {
            Self::Applied {
                payload,
                new_version,
                op,
                conflicts,
                follow_ups,
            } => Ok(MutationOutcome::Applied {
                payload: serde_json::to_value(&payload)?,
                new_version,
                op,
                conflicts,
                follow_ups,
            }),
            Self::KeptExisting {
                existing_version,
                conflicts,
                follow_ups,
            } => Ok(MutationOutcome::KeptExisting {
                existing_version,
                conflicts,
                follow_ups,
            }),
        }
    }
}

pub(super) fn clamp_edited_at(incoming: DateTime<Utc>, server_now: DateTime<Utc>) -> DateTime<Utc> {
    let min_ts = server_now - Duration::days(CONFLICT_PRUNE_DAYS);
    let max_ts = server_now + Duration::seconds(DEFAULT_MAX_CLOCK_SKEW_SECS);
    // Postgres TIMESTAMPTZ has microsecond precision; truncate before comparing so
    // equal-timestamp tie-breaking is never skewed by sub-microsecond nanoseconds.
    truncate_utc_micros(incoming.clamp(min_ts, max_ts))
}

pub(super) fn lww_incoming_wins(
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

#[derive(Clone)]
pub(super) struct LwwFieldState {
    pub(super) value: String,
    pub(super) edited_at: DateTime<Utc>,
    pub(super) device_id: Uuid,
}

impl LwwFieldState {
    fn into_side(self) -> LwwConflictSide {
        LwwConflictSide {
            value: Some(self.value),
            edited_at: self.edited_at,
            device_id: self.device_id,
        }
    }
}

pub(super) struct ExistingLwwState<'a> {
    pub(super) field: LwwFieldState,
    pub(super) version: i64,
    pub(super) deleted_at: Option<DateTime<Utc>>,
    pub(super) deleted_by: Option<Uuid>,
    pub(super) target: LwwConflictTarget<'a>,
}

pub(super) enum LwwUpsertDecision {
    Apply {
        target_field: LwwFieldState,
        was_tombstoned: bool,
        conflicts: Vec<SyncConflict>,
    },
    KeepExisting {
        conflict: Option<SyncConflict>,
    },
}

/// Evaluates LWW + edit-wins-over-delete resurrection for single-field entities
/// (**Playlist** `name` and **Track** `canonical_filename`).
pub(super) fn decide_lww_upsert(
    base_version: i64,
    incoming: LwwFieldState,
    existing: ExistingLwwState<'_>,
    server_now: DateTime<Utc>,
) -> LwwUpsertDecision {
    let was_tombstoned = existing.deleted_at.is_some();
    let value_changed = incoming.value != existing.field.value;
    if base_version == existing.version || was_tombstoned {
        let use_incoming = base_version == existing.version
            || !value_changed
            || lww_incoming_wins(
                incoming.edited_at,
                incoming.device_id,
                existing.field.edited_at,
                existing.field.device_id,
            );
        let target_field = if use_incoming {
            incoming.clone()
        } else {
            existing.field.clone()
        };
        let mut conflicts = Vec::new();
        if was_tombstoned {
            conflicts.push(make_resurrection_conflict(
                existing.target.clone(),
                target_field.clone().into_side(),
                existing.deleted_at,
                existing.deleted_by,
                server_now,
            ));
            if base_version != existing.version && value_changed {
                let (winner, loser) = if use_incoming {
                    (target_field.clone().into_side(), existing.field.into_side())
                } else {
                    (target_field.clone().into_side(), incoming.into_side())
                };
                conflicts.push(make_lww_conflict(
                    existing.target,
                    winner,
                    loser,
                    server_now,
                ));
            }
        }
        return LwwUpsertDecision::Apply {
            target_field,
            was_tombstoned,
            conflicts,
        };
    }

    if !value_changed {
        return LwwUpsertDecision::KeepExisting { conflict: None };
    }

    if lww_incoming_wins(
        incoming.edited_at,
        incoming.device_id,
        existing.field.edited_at,
        existing.field.device_id,
    ) {
        let conflict = make_lww_conflict(
            existing.target,
            incoming.clone().into_side(),
            existing.field.into_side(),
            server_now,
        );
        LwwUpsertDecision::Apply {
            target_field: incoming,
            was_tombstoned: false,
            conflicts: vec![conflict],
        }
    } else {
        let conflict = make_lww_conflict(
            existing.target,
            existing.field.into_side(),
            incoming.into_side(),
            server_now,
        );
        LwwUpsertDecision::KeepExisting {
            conflict: Some(conflict),
        }
    }
}

pub(super) struct LwwConflictSide {
    pub(super) value: Option<String>,
    pub(super) edited_at: DateTime<Utc>,
    pub(super) device_id: Uuid,
}

#[derive(Clone)]
pub(super) struct LwwConflictTarget<'a> {
    pub(super) entity_type: CatalogEntityType,
    pub(super) entity_id: String,
    pub(super) track_id: Option<Uuid>,
    pub(super) playlist_id: Option<Uuid>,
    pub(super) field_name: &'a str,
}

pub(super) fn make_lww_conflict(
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

pub(super) async fn insert_or_update_sync_conflict(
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

pub(super) async fn persist_conflict_and_changelog(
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
