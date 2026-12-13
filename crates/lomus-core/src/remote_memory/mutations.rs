use super::{
    BlobKey, CatalogFollowUp, IdempotencyRecord, MemoryCatalogState, server_err, to_follow_up,
};
use crate::domain::{
    BlobDeliveryState, BlobKind, CONFLICT_PRUNE_DAYS, CatalogEntityType, ConflictKind,
    CoverArtBlob, DEFAULT_MAX_CLOCK_SKEW_SECS, MutationOp, Playlist, PlaylistMembership,
    SyncConflict, Track, TrackTag, truncate_utc_micros, validate_track_tag_field,
};
use crate::error::CoreError;
use crate::protocol::{
    AppliedMutation, CatalogMutationsRequest, CatalogMutationsResponse, CollisionErrorDetails,
    MutationItem,
};
use crate::remote::{PushMutationsOutcome, conflict_error};
use chrono::{DateTime, Duration, Utc};
use std::cmp::Ordering;
use uuid::Uuid;

pub(super) enum LwwOutcome {
    Applied {
        payload: serde_json::Value,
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

pub(super) enum MutationExecError {
    Core(CoreError),
    CaseCollision {
        message: String,
        collision: CollisionErrorDetails,
    },
}

impl MutationExecError {
    pub(super) fn into_core_error(self) -> CoreError {
        match self {
            Self::Core(err) => err,
            Self::CaseCollision { message, .. } => conflict_error("case_collision", &message),
        }
    }
}

impl From<CoreError> for MutationExecError {
    fn from(err: CoreError) -> Self {
        Self::Core(err)
    }
}

impl From<serde_json::Error> for MutationExecError {
    fn from(err: serde_json::Error) -> Self {
        Self::Core(CoreError::from(err))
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

fn clamp_edited_at(incoming: DateTime<Utc>, server_now: DateTime<Utc>) -> DateTime<Utc> {
    let min_ts = server_now - Duration::days(CONFLICT_PRUNE_DAYS);
    let max_ts = server_now + Duration::seconds(DEFAULT_MAX_CLOCK_SKEW_SECS);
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

fn make_conflict(
    conflict_kind: ConflictKind,
    target: LwwConflictTarget<'_>,
    winner: LwwConflictSide,
    loser: LwwConflictSide,
    created_at: DateTime<Utc>,
) -> SyncConflict {
    SyncConflict {
        conflict_id: Uuid::new_v4(),
        conflict_kind,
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

fn make_lww_conflict(
    target: LwwConflictTarget<'_>,
    winner: LwwConflictSide,
    loser: LwwConflictSide,
    created_at: DateTime<Utc>,
) -> SyncConflict {
    make_conflict(
        ConflictKind::LwwCollision,
        target,
        winner,
        loser,
        created_at,
    )
}

fn make_resurrection_conflict(
    target: LwwConflictTarget<'_>,
    winner: LwwConflictSide,
    deleted_at: Option<DateTime<Utc>>,
    deleted_by: Option<Uuid>,
    created_at: DateTime<Utc>,
) -> SyncConflict {
    let fallback_device = deleted_by.unwrap_or(winner.device_id);
    make_conflict(
        ConflictKind::Resurrection,
        target,
        winner,
        LwwConflictSide {
            value: Some("tombstoned".to_string()),
            edited_at: deleted_at.unwrap_or(created_at),
            device_id: fallback_device,
        },
        created_at,
    )
}

struct ResurrectionConflictInput<'a> {
    target: LwwConflictTarget<'a>,
    winner: LwwConflictSide,
    existing: LwwConflictSide,
    incoming: LwwConflictSide,
    deleted_at: Option<DateTime<Utc>>,
    deleted_by: Option<Uuid>,
    lww_loser: Option<bool>,
    server_now: DateTime<Utc>,
}

fn push_named_resurrection_conflicts(
    conflicts: &mut Vec<SyncConflict>,
    input: ResurrectionConflictInput<'_>,
) {
    let res_winner = LwwConflictSide {
        value: input.winner.value.clone(),
        edited_at: input.winner.edited_at,
        device_id: input.winner.device_id,
    };
    let lww_target = LwwConflictTarget {
        entity_type: input.target.entity_type,
        entity_id: input.target.entity_id.clone(),
        track_id: input.target.track_id,
        playlist_id: input.target.playlist_id,
        field_name: input.target.field_name,
    };
    conflicts.push(make_resurrection_conflict(
        input.target,
        res_winner,
        input.deleted_at,
        input.deleted_by,
        input.server_now,
    ));
    if let Some(use_incoming) = input.lww_loser {
        let loser = if use_incoming {
            input.existing
        } else {
            input.incoming
        };
        conflicts.push(make_lww_conflict(
            lww_target,
            input.winner,
            loser,
            input.server_now,
        ));
    }
}

impl MemoryCatalogState {
    pub(super) fn push_catalog_mutations(
        &mut self,
        device_id: Uuid,
        req: &CatalogMutationsRequest,
    ) -> Result<PushMutationsOutcome, CoreError> {
        if req.mutations.is_empty() {
            return Err(server_err(
                400,
                "empty_mutations",
                "mutations list must not be empty",
            ));
        }

        if let Some(existing) = self.idempotency_keys.get(&req.idempotency_key) {
            if existing.device_id != device_id {
                return Err(conflict_error(
                    "idempotency_key_conflict",
                    "idempotency_key belongs to another device",
                ));
            }
            return Ok(PushMutationsOutcome::Applied(existing.response.clone()));
        }

        let mut staged = self.clone();
        let server_now = truncate_utc_micros(Utc::now());
        let mut applied = Vec::with_capacity(req.mutations.len());
        let mut latest_seq = 0i64;

        for item in &req.mutations {
            let outcome = match staged.apply_single_mutation(device_id, server_now, item) {
                Ok(outcome) => outcome,
                Err(MutationExecError::Core(err)) => return Err(err),
                Err(MutationExecError::CaseCollision { message, collision }) => {
                    return Ok(PushMutationsOutcome::CaseCollision {
                        message,
                        collision: Some(collision),
                    });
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
                    let mut max_seq = staged.append_changelog(
                        item.entity_type,
                        &item.entity_id,
                        op,
                        &payload,
                        device_id,
                    );
                    if let Some(follow_seq) = staged.append_follow_ups(&follow_ups, device_id) {
                        max_seq = max_seq.max(follow_seq);
                    }
                    for conflict in &conflicts {
                        let c_seq = staged.persist_conflict_and_changelog(conflict, device_id)?;
                        max_seq = max_seq.max(c_seq);
                    }
                    latest_seq = latest_seq.max(max_seq);
                    (max_seq, new_version)
                }
                LwwOutcome::KeptExisting {
                    existing_version,
                    conflicts,
                    follow_ups,
                } => {
                    let mut max_seq = staged
                        .append_follow_ups(&follow_ups, device_id)
                        .unwrap_or(0);
                    for conflict in &conflicts {
                        let c_seq = staged.persist_conflict_and_changelog(conflict, device_id)?;
                        max_seq = max_seq.max(c_seq);
                    }
                    if max_seq == 0 {
                        max_seq = staged.current_seq();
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

        let response = CatalogMutationsResponse {
            batch_seq: latest_seq,
            applied,
        };
        staged.idempotency_keys.insert(
            req.idempotency_key,
            IdempotencyRecord {
                device_id,
                response: response.clone(),
            },
        );
        staged.touch_device_sync(device_id);
        *self = staged;
        Ok(PushMutationsOutcome::Applied(response))
    }

    fn apply_single_mutation(
        &mut self,
        device_id: Uuid,
        server_now: DateTime<Utc>,
        item: &MutationItem,
    ) -> Result<LwwOutcome, MutationExecError> {
        match (item.op, item.entity_type) {
            (MutationOp::Upsert | MutationOp::Resurrect, CatalogEntityType::Playlist) => {
                let playlist: Playlist = serde_json::from_value(item.payload.clone())?;
                if playlist.playlist_id.to_string() != item.entity_id {
                    return Err(server_err(
                        400,
                        "entity_id_mismatch",
                        "playlist entity_id does not match payload.playlist_id",
                    )
                    .into());
                }
                self.apply_playlist_upsert(device_id, item.base_version, server_now, &playlist)
            }
            (MutationOp::Upsert | MutationOp::Resurrect, CatalogEntityType::Track) => {
                let track: Track = serde_json::from_value(item.payload.clone())?;
                if track.track_id.to_string() != item.entity_id {
                    return Err(server_err(
                        400,
                        "entity_id_mismatch",
                        "track entity_id does not match payload.track_id",
                    )
                    .into());
                }
                self.apply_track_upsert(device_id, item.base_version, server_now, &track)
            }
            (MutationOp::Upsert | MutationOp::Resurrect, CatalogEntityType::PlaylistMembership) => {
                let membership: PlaylistMembership = serde_json::from_value(item.payload.clone())?;
                if format!("{}:{}", membership.playlist_id, membership.track_id) != item.entity_id {
                    return Err(server_err(
                        400,
                        "entity_id_mismatch",
                        "playlist_membership entity_id must be '<playlist_id>:<track_id>'",
                    )
                    .into());
                }
                self.apply_membership_upsert(
                    device_id,
                    item.op,
                    item.base_version,
                    server_now,
                    &membership,
                )
            }
            (MutationOp::Upsert, CatalogEntityType::TrackTag) => {
                let tag: TrackTag = serde_json::from_value(item.payload.clone())?;
                if format!("{}:{}", tag.track_id, tag.field_name) != item.entity_id {
                    return Err(server_err(
                        400,
                        "entity_id_mismatch",
                        "track_tag entity_id must be '<track_id>:<field_name>'",
                    )
                    .into());
                }
                if let Err(msg) =
                    validate_track_tag_field(&tag.field_name, tag.field_value.as_deref())
                {
                    return Err(server_err(400, "invalid_tag_field", &msg).into());
                }
                self.apply_track_tag_upsert(device_id, item.base_version, server_now, &tag)
                    .map_err(Into::into)
            }
            (MutationOp::Upsert, CatalogEntityType::CoverArt) => {
                let art: CoverArtBlob = serde_json::from_value(item.payload.clone())?;
                if art.art_hash != item.entity_id {
                    return Err(server_err(
                        400,
                        "entity_id_mismatch",
                        "cover_art entity_id does not match payload.art_hash",
                    )
                    .into());
                }
                if art.byte_size <= 0 {
                    return Err(server_err(
                        400,
                        "invalid_cover_art",
                        "cover_art byte_size must be positive",
                    )
                    .into());
                }
                let updated = self.apply_cover_art_upsert(device_id, &art);
                Ok(LwwOutcome::Applied {
                    payload: serde_json::to_value(&updated)?,
                    new_version: 1,
                    op: MutationOp::Upsert,
                    conflicts: Vec::new(),
                    follow_ups: Vec::new(),
                })
            }
            (MutationOp::Upsert, CatalogEntityType::SyncConflict) => {
                let conflict: SyncConflict = serde_json::from_value(item.payload.clone())?;
                if conflict.conflict_id.to_string() != item.entity_id {
                    return Err(server_err(
                        400,
                        "entity_id_mismatch",
                        "sync_conflict entity_id does not match payload.conflict_id",
                    )
                    .into());
                }
                let persisted = self.insert_or_update_sync_conflict(&conflict);
                Ok(LwwOutcome::Applied {
                    payload: serde_json::to_value(&persisted)?,
                    new_version: 1,
                    op: MutationOp::Upsert,
                    conflicts: Vec::new(),
                    follow_ups: Vec::new(),
                })
            }
            (MutationOp::Tombstone, CatalogEntityType::PlaylistMembership) => {
                let membership: PlaylistMembership = serde_json::from_value(item.payload.clone())?;
                if format!("{}:{}", membership.playlist_id, membership.track_id) != item.entity_id {
                    return Err(server_err(
                        400,
                        "entity_id_mismatch",
                        "playlist_membership entity_id must be '<playlist_id>:<track_id>'",
                    )
                    .into());
                }
                self.apply_membership_tombstone(
                    device_id,
                    item.base_version,
                    server_now,
                    &membership,
                )
                .map_err(Into::into)
            }
            (MutationOp::Tombstone, CatalogEntityType::Playlist) => {
                let playlist: Playlist = serde_json::from_value(item.payload.clone())?;
                if playlist.playlist_id.to_string() != item.entity_id {
                    return Err(server_err(
                        400,
                        "entity_id_mismatch",
                        "playlist entity_id does not match payload.playlist_id",
                    )
                    .into());
                }
                self.apply_playlist_tombstone(device_id, item.base_version, server_now, &playlist)
                    .map_err(Into::into)
            }
            (MutationOp::Tombstone, CatalogEntityType::Track) => {
                let track: Track = serde_json::from_value(item.payload.clone())?;
                if track.track_id.to_string() != item.entity_id {
                    return Err(server_err(
                        400,
                        "entity_id_mismatch",
                        "track entity_id does not match payload.track_id",
                    )
                    .into());
                }
                self.apply_track_tombstone(device_id, item.base_version, server_now, &track)
                    .map_err(Into::into)
            }
            (MutationOp::Upsert, CatalogEntityType::DuplicateIgnore) => Err(server_err(
                400,
                "unsupported_op",
                "duplicate_ignores are managed via /hygiene/duplicate-ignores",
            )
            .into()),
            (MutationOp::Tombstone | MutationOp::Resurrect, _) => Err(server_err(
                400,
                "unsupported_op",
                "operation is only supported for playlist, track, and playlist_membership",
            )
            .into()),
        }
    }

    pub(super) fn check_playlist_case_collision(
        &self,
        playlist_id: Uuid,
        name: &str,
    ) -> Result<(), MutationExecError> {
        let lower = name.to_lowercase();
        let colliding = self.playlists.values().any(|p| {
            p.deleted_at.is_none() && p.playlist_id != playlist_id && p.name.to_lowercase() == lower
        });
        if colliding {
            return Err(MutationExecError::CaseCollision {
                message: format!("playlist name '{name}' collides case-insensitively"),
                collision: CollisionErrorDetails {
                    entity_type: CatalogEntityType::Playlist,
                    entity_id: playlist_id.to_string(),
                    colliding_name: name.to_string(),
                },
            });
        }
        Ok(())
    }

    pub(super) fn check_track_case_collision(
        &self,
        track_id: Uuid,
        canonical_filename: &str,
    ) -> Result<(), MutationExecError> {
        let lower = canonical_filename.to_lowercase();
        let colliding = self.tracks.values().any(|t| {
            t.deleted_at.is_none()
                && t.track_id != track_id
                && t.canonical_filename.to_lowercase() == lower
        });
        if colliding {
            return Err(MutationExecError::CaseCollision {
                message: format!(
                    "canonical_filename '{canonical_filename}' collides case-insensitively"
                ),
                collision: CollisionErrorDetails {
                    entity_type: CatalogEntityType::Track,
                    entity_id: track_id.to_string(),
                    colliding_name: canonical_filename.to_string(),
                },
            });
        }
        Ok(())
    }

    fn apply_playlist_upsert(
        &mut self,
        device_id: Uuid,
        base_version: i64,
        server_now: DateTime<Utc>,
        playlist: &Playlist,
    ) -> Result<LwwOutcome, MutationExecError> {
        let clamped_ts = clamp_edited_at(playlist.name_edited_at, server_now);

        let Some(existing) = self.playlists.get(&playlist.playlist_id).cloned() else {
            if base_version != 0 {
                return Err(
                    conflict_error("version_conflict", "playlist base_version mismatch").into(),
                );
            }
            self.check_playlist_case_collision(playlist.playlist_id, &playlist.name)?;
            let created = Playlist {
                playlist_id: playlist.playlist_id,
                name: playlist.name.clone(),
                name_edited_at: clamped_ts,
                name_edited_by: device_id,
                version: 1,
                deleted_at: None,
                deleted_by: None,
            };
            self.playlists.insert(created.playlist_id, created.clone());
            return Ok(LwwOutcome::Applied {
                payload: serde_json::to_value(&created)?,
                new_version: created.version,
                op: MutationOp::Upsert,
                conflicts: Vec::new(),
                follow_ups: Vec::new(),
            });
        };

        let was_tombstoned = existing.deleted_at.is_some();
        let name_edited = playlist.name != existing.name;
        let use_incoming = base_version == existing.version
            || (was_tombstoned && !name_edited)
            || lww_incoming_wins(
                clamped_ts,
                device_id,
                existing.name_edited_at,
                existing.name_edited_by,
            );

        if base_version == existing.version || was_tombstoned {
            let (target_name, target_ts, target_by) = if use_incoming {
                (playlist.name.clone(), clamped_ts, device_id)
            } else {
                (
                    existing.name.clone(),
                    existing.name_edited_at,
                    existing.name_edited_by,
                )
            };
            self.check_playlist_case_collision(playlist.playlist_id, &target_name)?;

            let updated = Playlist {
                playlist_id: existing.playlist_id,
                name: target_name,
                name_edited_at: target_ts,
                name_edited_by: target_by,
                version: existing.version + 1,
                deleted_at: None,
                deleted_by: None,
            };
            self.playlists.insert(updated.playlist_id, updated.clone());

            let mut conflicts = Vec::new();
            if was_tombstoned {
                push_named_resurrection_conflicts(
                    &mut conflicts,
                    ResurrectionConflictInput {
                        target: LwwConflictTarget {
                            entity_type: CatalogEntityType::Playlist,
                            entity_id: updated.playlist_id.to_string(),
                            track_id: None,
                            playlist_id: Some(updated.playlist_id),
                            field_name: "name",
                        },
                        winner: LwwConflictSide {
                            value: Some(updated.name.clone()),
                            edited_at: updated.name_edited_at,
                            device_id: updated.name_edited_by,
                        },
                        existing: LwwConflictSide {
                            value: Some(existing.name),
                            edited_at: existing.name_edited_at,
                            device_id: existing.name_edited_by,
                        },
                        incoming: LwwConflictSide {
                            value: Some(playlist.name.clone()),
                            edited_at: clamped_ts,
                            device_id,
                        },
                        deleted_at: existing.deleted_at,
                        deleted_by: existing.deleted_by,
                        lww_loser: (base_version != existing.version && name_edited)
                            .then_some(use_incoming),
                        server_now,
                    },
                );
            }

            return Ok(LwwOutcome::Applied {
                payload: serde_json::to_value(&updated)?,
                new_version: updated.version,
                op: if was_tombstoned {
                    MutationOp::Resurrect
                } else {
                    MutationOp::Upsert
                },
                conflicts,
                follow_ups: Vec::new(),
            });
        }

        if !name_edited {
            return Ok(LwwOutcome::KeptExisting {
                existing_version: existing.version,
                conflicts: Vec::new(),
                follow_ups: Vec::new(),
            });
        }

        let target = LwwConflictTarget {
            entity_type: CatalogEntityType::Playlist,
            entity_id: existing.playlist_id.to_string(),
            track_id: None,
            playlist_id: Some(existing.playlist_id),
            field_name: "name",
        };
        if use_incoming {
            self.check_playlist_case_collision(playlist.playlist_id, &playlist.name)?;
            let updated = Playlist {
                playlist_id: existing.playlist_id,
                name: playlist.name.clone(),
                name_edited_at: clamped_ts,
                name_edited_by: device_id,
                version: existing.version + 1,
                deleted_at: None,
                deleted_by: None,
            };
            self.playlists.insert(updated.playlist_id, updated.clone());
            let conflict = make_lww_conflict(
                target,
                LwwConflictSide {
                    value: Some(updated.name.clone()),
                    edited_at: updated.name_edited_at,
                    device_id: updated.name_edited_by,
                },
                LwwConflictSide {
                    value: Some(existing.name),
                    edited_at: existing.name_edited_at,
                    device_id: existing.name_edited_by,
                },
                server_now,
            );
            Ok(LwwOutcome::Applied {
                payload: serde_json::to_value(&updated)?,
                new_version: updated.version,
                op: MutationOp::Upsert,
                conflicts: vec![conflict],
                follow_ups: Vec::new(),
            })
        } else {
            let conflict = make_lww_conflict(
                target,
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
                conflicts: vec![conflict],
                follow_ups: Vec::new(),
            })
        }
    }

    fn apply_track_upsert(
        &mut self,
        device_id: Uuid,
        base_version: i64,
        server_now: DateTime<Utc>,
        track: &Track,
    ) -> Result<LwwOutcome, MutationExecError> {
        let clamped_ts = clamp_edited_at(track.filename_edited_at, server_now);

        let Some(existing) = self.tracks.get(&track.track_id).cloned() else {
            if base_version != 0 {
                return Err(
                    conflict_error("version_conflict", "track base_version mismatch").into(),
                );
            }
            self.check_track_case_collision(track.track_id, &track.canonical_filename)?;
            let created = Track {
                canonical_filename: track.canonical_filename.clone(),
                filename_edited_at: clamped_ts,
                filename_edited_by: device_id,
                version: 1,
                deleted_at: None,
                deleted_by: None,
                ..track.clone()
            };
            self.tracks.insert(created.track_id, created.clone());
            self.record_blob_deliveries_for_upsert(
                BlobKind::Track,
                &created.track_id.to_string(),
                device_id,
            );
            return Ok(LwwOutcome::Applied {
                payload: serde_json::to_value(&created)?,
                new_version: created.version,
                op: MutationOp::Upsert,
                conflicts: Vec::new(),
                follow_ups: Vec::new(),
            });
        };

        let was_tombstoned = existing.deleted_at.is_some();
        let filename_edited = track.canonical_filename != existing.canonical_filename;
        let next_blob_state = if existing.blob_state == "delivered" {
            "delivered".to_string()
        } else {
            track.blob_state.clone()
        };
        let use_incoming = base_version == existing.version
            || (was_tombstoned && !filename_edited)
            || lww_incoming_wins(
                clamped_ts,
                device_id,
                existing.filename_edited_at,
                existing.filename_edited_by,
            );

        if base_version == existing.version || was_tombstoned {
            let (target_filename, target_ts, target_by) = if use_incoming {
                (track.canonical_filename.clone(), clamped_ts, device_id)
            } else {
                (
                    existing.canonical_filename.clone(),
                    existing.filename_edited_at,
                    existing.filename_edited_by,
                )
            };
            self.check_track_case_collision(track.track_id, &target_filename)?;

            let updated = Track {
                canonical_filename: target_filename,
                filename_edited_at: target_ts,
                filename_edited_by: target_by,
                blob_state: next_blob_state,
                version: existing.version + 1,
                deleted_at: None,
                deleted_by: None,
                ..existing.clone()
            };
            self.tracks.insert(updated.track_id, updated.clone());

            let mut follow_ups = Vec::new();
            let mut conflicts = Vec::new();
            if was_tombstoned {
                self.restore_track_deliveries_on_resurrection(updated.track_id, device_id);
                self.ensure_track_has_live_membership(updated.track_id, &mut follow_ups)?;
                push_named_resurrection_conflicts(
                    &mut conflicts,
                    ResurrectionConflictInput {
                        target: LwwConflictTarget {
                            entity_type: CatalogEntityType::Track,
                            entity_id: updated.track_id.to_string(),
                            track_id: Some(updated.track_id),
                            playlist_id: None,
                            field_name: "canonical_filename",
                        },
                        winner: LwwConflictSide {
                            value: Some(updated.canonical_filename.clone()),
                            edited_at: updated.filename_edited_at,
                            device_id: updated.filename_edited_by,
                        },
                        existing: LwwConflictSide {
                            value: Some(existing.canonical_filename),
                            edited_at: existing.filename_edited_at,
                            device_id: existing.filename_edited_by,
                        },
                        incoming: LwwConflictSide {
                            value: Some(track.canonical_filename.clone()),
                            edited_at: clamped_ts,
                            device_id,
                        },
                        deleted_at: existing.deleted_at,
                        deleted_by: existing.deleted_by,
                        lww_loser: (base_version != existing.version && filename_edited)
                            .then_some(use_incoming),
                        server_now,
                    },
                );
            }
            self.record_blob_deliveries_for_upsert(
                BlobKind::Track,
                &updated.track_id.to_string(),
                device_id,
            );
            return Ok(LwwOutcome::Applied {
                payload: serde_json::to_value(&updated)?,
                new_version: updated.version,
                op: if was_tombstoned {
                    MutationOp::Resurrect
                } else {
                    MutationOp::Upsert
                },
                conflicts,
                follow_ups,
            });
        }

        if !filename_edited {
            self.record_blob_deliveries_for_upsert(
                BlobKind::Track,
                &existing.track_id.to_string(),
                device_id,
            );
            return Ok(LwwOutcome::KeptExisting {
                existing_version: existing.version,
                conflicts: Vec::new(),
                follow_ups: Vec::new(),
            });
        }

        let target = LwwConflictTarget {
            entity_type: CatalogEntityType::Track,
            entity_id: existing.track_id.to_string(),
            track_id: Some(existing.track_id),
            playlist_id: None,
            field_name: "canonical_filename",
        };
        if use_incoming {
            self.check_track_case_collision(track.track_id, &track.canonical_filename)?;
            let updated = Track {
                canonical_filename: track.canonical_filename.clone(),
                filename_edited_at: clamped_ts,
                filename_edited_by: device_id,
                blob_state: next_blob_state,
                version: existing.version + 1,
                deleted_at: None,
                deleted_by: None,
                ..existing.clone()
            };
            self.tracks.insert(updated.track_id, updated.clone());
            self.record_blob_deliveries_for_upsert(
                BlobKind::Track,
                &updated.track_id.to_string(),
                device_id,
            );
            let conflict = make_lww_conflict(
                target,
                LwwConflictSide {
                    value: Some(updated.canonical_filename.clone()),
                    edited_at: updated.filename_edited_at,
                    device_id: updated.filename_edited_by,
                },
                LwwConflictSide {
                    value: Some(existing.canonical_filename),
                    edited_at: existing.filename_edited_at,
                    device_id: existing.filename_edited_by,
                },
                server_now,
            );
            Ok(LwwOutcome::Applied {
                payload: serde_json::to_value(&updated)?,
                new_version: updated.version,
                op: MutationOp::Upsert,
                conflicts: vec![conflict],
                follow_ups: Vec::new(),
            })
        } else {
            self.record_blob_deliveries_for_upsert(
                BlobKind::Track,
                &existing.track_id.to_string(),
                device_id,
            );
            let conflict = make_lww_conflict(
                target,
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
                conflicts: vec![conflict],
                follow_ups: Vec::new(),
            })
        }
    }

    fn apply_membership_upsert(
        &mut self,
        device_id: Uuid,
        item_op: MutationOp,
        base_version: i64,
        server_now: DateTime<Utc>,
        membership: &PlaylistMembership,
    ) -> Result<LwwOutcome, MutationExecError> {
        let parent_playlist = self
            .playlists
            .get(&membership.playlist_id)
            .cloned()
            .ok_or_else(|| server_err(404, "playlist_not_found", "playlist does not exist"))?;
        let parent_track = self
            .tracks
            .get(&membership.track_id)
            .cloned()
            .ok_or_else(|| server_err(404, "track_not_found", "track does not exist"))?;

        let clamped_ts = clamp_edited_at(membership.added_at, server_now);
        let key = (membership.playlist_id, membership.track_id);

        if let Some(existing) = self.memberships.get(&key).cloned() {
            if existing.deleted_at.is_none() {
                if base_version == 0 && item_op == MutationOp::Upsert {
                    return Ok(LwwOutcome::KeptExisting {
                        existing_version: existing.version,
                        conflicts: Vec::new(),
                        follow_ups: Vec::new(),
                    });
                }
                if base_version != existing.version && item_op != MutationOp::Resurrect {
                    return Err(conflict_error(
                        "version_conflict",
                        "playlist_membership base_version mismatch",
                    )
                    .into());
                }
                let updated = PlaylistMembership {
                    playlist_id: existing.playlist_id,
                    track_id: existing.track_id,
                    added_at: clamped_ts,
                    added_by: device_id,
                    version: existing.version + 1,
                    deleted_at: None,
                    deleted_by: None,
                };
                self.memberships.insert(key, updated.clone());
                return Ok(LwwOutcome::Applied {
                    payload: serde_json::to_value(&updated)?,
                    new_version: updated.version,
                    op: MutationOp::Upsert,
                    conflicts: Vec::new(),
                    follow_ups: Vec::new(),
                });
            }

            if base_version != 0 && base_version > existing.version {
                return Err(conflict_error(
                    "version_conflict",
                    "playlist_membership base_version mismatch",
                )
                .into());
            }

            let updated = PlaylistMembership {
                playlist_id: existing.playlist_id,
                track_id: existing.track_id,
                added_at: clamped_ts,
                added_by: device_id,
                version: existing.version + 1,
                deleted_at: None,
                deleted_by: None,
            };
            self.memberships.insert(key, updated.clone());

            let mut follow_ups = Vec::new();
            if parent_playlist.deleted_at.is_some() {
                self.resurrect_playlist_if_tombstoned(membership.playlist_id, &mut follow_ups)?;
            }
            if parent_track.deleted_at.is_some() {
                self.resurrect_track_if_tombstoned(
                    membership.track_id,
                    device_id,
                    &mut follow_ups,
                )?;
            }

            let conflict = make_resurrection_conflict(
                LwwConflictTarget {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{}:{}", updated.playlist_id, updated.track_id),
                    track_id: Some(updated.track_id),
                    playlist_id: Some(updated.playlist_id),
                    field_name: "membership",
                },
                LwwConflictSide {
                    value: Some("present".to_string()),
                    edited_at: updated.added_at,
                    device_id: updated.added_by,
                },
                existing.deleted_at,
                existing.deleted_by,
                server_now,
            );
            return Ok(LwwOutcome::Applied {
                payload: serde_json::to_value(&updated)?,
                new_version: updated.version,
                op: MutationOp::Resurrect,
                conflicts: vec![conflict],
                follow_ups,
            });
        }

        if base_version != 0 {
            return Err(conflict_error(
                "version_conflict",
                "playlist_membership base_version mismatch",
            )
            .into());
        }

        let created = PlaylistMembership {
            playlist_id: membership.playlist_id,
            track_id: membership.track_id,
            added_at: clamped_ts,
            added_by: device_id,
            version: 1,
            deleted_at: None,
            deleted_by: None,
        };
        self.memberships.insert(key, created.clone());

        let mut follow_ups = Vec::new();
        let playlist_resurrected = if parent_playlist.deleted_at.is_some() {
            self.resurrect_playlist_if_tombstoned(membership.playlist_id, &mut follow_ups)?;
            true
        } else {
            false
        };
        let conflict = if parent_track.deleted_at.is_some() {
            self.resurrect_track_if_tombstoned(membership.track_id, device_id, &mut follow_ups)?;
            Some(make_resurrection_conflict(
                LwwConflictTarget {
                    entity_type: CatalogEntityType::Track,
                    entity_id: created.track_id.to_string(),
                    track_id: Some(created.track_id),
                    playlist_id: Some(created.playlist_id),
                    field_name: "membership",
                },
                LwwConflictSide {
                    value: Some("present".to_string()),
                    edited_at: created.added_at,
                    device_id: created.added_by,
                },
                parent_track.deleted_at,
                parent_track.deleted_by,
                server_now,
            ))
        } else if playlist_resurrected {
            Some(make_resurrection_conflict(
                LwwConflictTarget {
                    entity_type: CatalogEntityType::Playlist,
                    entity_id: created.playlist_id.to_string(),
                    track_id: Some(created.track_id),
                    playlist_id: Some(created.playlist_id),
                    field_name: "membership",
                },
                LwwConflictSide {
                    value: Some("present".to_string()),
                    edited_at: created.added_at,
                    device_id: created.added_by,
                },
                parent_playlist.deleted_at,
                parent_playlist.deleted_by,
                server_now,
            ))
        } else {
            None
        };

        Ok(LwwOutcome::Applied {
            payload: serde_json::to_value(&created)?,
            new_version: created.version,
            op: MutationOp::Upsert,
            conflicts: conflict.into_iter().collect(),
            follow_ups,
        })
    }

    fn apply_track_tag_upsert(
        &mut self,
        device_id: Uuid,
        base_version: i64,
        server_now: DateTime<Utc>,
        tag: &TrackTag,
    ) -> Result<LwwOutcome, CoreError> {
        let parent_track = self
            .tracks
            .get(&tag.track_id)
            .cloned()
            .ok_or_else(|| server_err(404, "track_not_found", "track does not exist"))?;

        let clamped_ts = clamp_edited_at(tag.edited_at, server_now);
        let key = (tag.track_id, tag.field_name.clone());

        let existing = self.track_tags.get(&key).cloned();
        if existing.is_none() && base_version != 0 {
            return Err(conflict_error(
                "version_conflict",
                "track_tag base_version mismatch",
            ));
        }

        let (apply_change, lww_loser, kept_version) = match &existing {
            None => (true, None, 0),
            Some(ex) if base_version == ex.version => (true, None, ex.version),
            Some(ex) if tag.field_value == ex.field_value => (false, None, ex.version),
            Some(ex) => {
                let incoming_wins =
                    lww_incoming_wins(clamped_ts, device_id, ex.edited_at, ex.edited_by);
                if incoming_wins {
                    (
                        true,
                        Some(LwwConflictSide {
                            value: ex.field_value.clone(),
                            edited_at: ex.edited_at,
                            device_id: ex.edited_by,
                        }),
                        ex.version,
                    )
                } else {
                    (
                        false,
                        Some(LwwConflictSide {
                            value: tag.field_value.clone(),
                            edited_at: clamped_ts,
                            device_id,
                        }),
                        ex.version,
                    )
                }
            }
        };

        let active_tag = if apply_change {
            let next_tag = TrackTag {
                track_id: tag.track_id,
                field_name: tag.field_name.clone(),
                field_value: tag.field_value.clone(),
                edited_at: clamped_ts,
                edited_by: device_id,
                version: kept_version + 1,
            };
            self.track_tags.insert(key, next_tag.clone());
            next_tag
        } else {
            existing.expect("apply_change is false only when existing is Some")
        };

        let mut follow_ups = Vec::new();
        let mut conflicts = Vec::new();
        if parent_track.deleted_at.is_some() {
            conflicts.push(self.resurrect_parent_track_for_tag(
                &active_tag,
                device_id,
                parent_track.deleted_at,
                parent_track.deleted_by,
                server_now,
                &mut follow_ups,
            )?);
        }
        if let Some(loser) = lww_loser {
            conflicts.push(make_lww_conflict(
                LwwConflictTarget {
                    entity_type: CatalogEntityType::TrackTag,
                    entity_id: format!("{}:{}", active_tag.track_id, active_tag.field_name),
                    track_id: Some(active_tag.track_id),
                    playlist_id: None,
                    field_name: &active_tag.field_name,
                },
                LwwConflictSide {
                    value: active_tag.field_value.clone(),
                    edited_at: active_tag.edited_at,
                    device_id: active_tag.edited_by,
                },
                loser,
                server_now,
            ));
        }

        if apply_change {
            Ok(LwwOutcome::Applied {
                payload: serde_json::to_value(&active_tag)?,
                new_version: active_tag.version,
                op: MutationOp::Upsert,
                conflicts,
                follow_ups,
            })
        } else {
            Ok(LwwOutcome::KeptExisting {
                existing_version: active_tag.version,
                conflicts,
                follow_ups,
            })
        }
    }

    fn apply_cover_art_upsert(&mut self, device_id: Uuid, art: &CoverArtBlob) -> CoverArtBlob {
        let out = match self.cover_art_blobs.get_mut(&art.art_hash) {
            Some(existing) => {
                existing.mime_type = art.mime_type.clone();
                existing.byte_size = art.byte_size;
                existing.clone()
            }
            None => {
                let inserted = CoverArtBlob {
                    art_hash: art.art_hash.clone(),
                    mime_type: art.mime_type.clone(),
                    byte_size: art.byte_size,
                    r2_key: art.r2_key.clone(),
                    created_at: truncate_utc_micros(Utc::now()),
                };
                self.cover_art_blobs
                    .insert(inserted.art_hash.clone(), inserted.clone());
                inserted
            }
        };
        self.record_blob_deliveries_for_upsert(BlobKind::CoverArt, &out.art_hash, device_id);
        out
    }

    fn insert_or_update_sync_conflict(&mut self, conflict: &SyncConflict) -> SyncConflict {
        let entry = self
            .sync_conflicts
            .entry(conflict.conflict_id)
            .and_modify(|existing| {
                if conflict.resolved_at.is_some() {
                    existing.resolved_at = conflict.resolved_at;
                }
                if conflict.resolution.is_some() {
                    existing.resolution = conflict.resolution;
                }
                if conflict.resolved_by.is_some() {
                    existing.resolved_by = conflict.resolved_by;
                }
            })
            .or_insert_with(|| conflict.clone());
        entry.clone()
    }

    fn persist_conflict_and_changelog(
        &mut self,
        conflict: &SyncConflict,
        origin_device_id: Uuid,
    ) -> Result<i64, CoreError> {
        let persisted = self.insert_or_update_sync_conflict(conflict);
        let payload = serde_json::to_value(&persisted)?;
        Ok(self.append_changelog(
            CatalogEntityType::SyncConflict,
            &persisted.conflict_id.to_string(),
            MutationOp::Upsert,
            &payload,
            origin_device_id,
        ))
    }

    fn apply_membership_tombstone(
        &mut self,
        device_id: Uuid,
        base_version: i64,
        server_now: DateTime<Utc>,
        membership: &PlaylistMembership,
    ) -> Result<LwwOutcome, CoreError> {
        let key = (membership.playlist_id, membership.track_id);
        let existing = self.memberships.get(&key).cloned().ok_or_else(|| {
            server_err(
                404,
                "membership_not_found",
                "playlist_membership does not exist",
            )
        })?;

        if existing.deleted_at.is_some() {
            return Ok(LwwOutcome::KeptExisting {
                existing_version: existing.version,
                conflicts: Vec::new(),
                follow_ups: Vec::new(),
            });
        }
        if existing.version != base_version {
            return Err(conflict_error(
                "version_conflict",
                "playlist_membership base_version mismatch",
            ));
        }

        let deleted_at = truncate_utc_micros(server_now);
        let updated = PlaylistMembership {
            deleted_at: Some(deleted_at),
            deleted_by: Some(device_id),
            version: existing.version + 1,
            ..existing
        };
        self.memberships.insert(key, updated.clone());

        let mut follow_ups = Vec::new();
        self.tombstone_track_if_orphan(
            membership.track_id,
            device_id,
            deleted_at,
            &mut follow_ups,
        )?;

        Ok(LwwOutcome::Applied {
            payload: serde_json::to_value(&updated)?,
            new_version: updated.version,
            op: MutationOp::Tombstone,
            conflicts: Vec::new(),
            follow_ups,
        })
    }

    fn apply_playlist_tombstone(
        &mut self,
        device_id: Uuid,
        base_version: i64,
        server_now: DateTime<Utc>,
        playlist: &Playlist,
    ) -> Result<LwwOutcome, CoreError> {
        let existing = self
            .playlists
            .get(&playlist.playlist_id)
            .cloned()
            .ok_or_else(|| server_err(404, "playlist_not_found", "playlist does not exist"))?;

        if existing.deleted_at.is_some() {
            return Ok(LwwOutcome::KeptExisting {
                existing_version: existing.version,
                conflicts: Vec::new(),
                follow_ups: Vec::new(),
            });
        }
        if existing.version != base_version {
            return Err(conflict_error(
                "version_conflict",
                "playlist base_version mismatch",
            ));
        }

        let deleted_at = truncate_utc_micros(server_now);
        let updated = Playlist {
            deleted_at: Some(deleted_at),
            deleted_by: Some(device_id),
            version: existing.version + 1,
            ..existing
        };
        self.playlists.insert(updated.playlist_id, updated.clone());

        let tombstoned_members = self.tombstone_memberships_where(device_id, deleted_at, |m| {
            m.playlist_id == updated.playlist_id && m.deleted_at.is_none()
        });
        let mut follow_ups = Vec::with_capacity(tombstoned_members.len());
        for snapshot in tombstoned_members {
            let track_id = snapshot.track_id;
            follow_ups.push(to_follow_up(
                CatalogEntityType::PlaylistMembership,
                format!("{}:{}", snapshot.playlist_id, track_id),
                MutationOp::Tombstone,
                &snapshot,
            )?);
            self.tombstone_track_if_orphan(track_id, device_id, deleted_at, &mut follow_ups)?;
        }

        Ok(LwwOutcome::Applied {
            payload: serde_json::to_value(&updated)?,
            new_version: updated.version,
            op: MutationOp::Tombstone,
            conflicts: Vec::new(),
            follow_ups,
        })
    }

    fn apply_track_tombstone(
        &mut self,
        device_id: Uuid,
        base_version: i64,
        server_now: DateTime<Utc>,
        track: &Track,
    ) -> Result<LwwOutcome, CoreError> {
        let existing = self
            .tracks
            .get(&track.track_id)
            .cloned()
            .ok_or_else(|| server_err(404, "track_not_found", "track does not exist"))?;

        if existing.deleted_at.is_some() {
            return Ok(LwwOutcome::KeptExisting {
                existing_version: existing.version,
                conflicts: Vec::new(),
                follow_ups: Vec::new(),
            });
        }
        if existing.version != base_version {
            return Err(conflict_error(
                "version_conflict",
                "track base_version mismatch",
            ));
        }

        let deleted_at = truncate_utc_micros(server_now);
        let (track_follow, follow_ups) = self
            .tombstone_live_track_and_memberships(track.track_id, device_id, deleted_at)?
            .ok_or_else(|| server_err(404, "track_not_found", "track does not exist"))?;

        let new_version = track_follow
            .payload
            .get("version")
            .and_then(|v| v.as_i64())
            .unwrap_or(existing.version + 1);

        Ok(LwwOutcome::Applied {
            payload: track_follow.payload,
            new_version,
            op: MutationOp::Tombstone,
            conflicts: Vec::new(),
            follow_ups,
        })
    }

    fn tombstone_memberships_where(
        &mut self,
        device_id: Uuid,
        deleted_at: DateTime<Utc>,
        predicate: impl Fn(&PlaylistMembership) -> bool,
    ) -> Vec<PlaylistMembership> {
        let mut member_keys: Vec<(Uuid, Uuid)> = self
            .memberships
            .values()
            .filter(|m| predicate(m))
            .map(|m| (m.playlist_id, m.track_id))
            .collect();
        member_keys.sort();

        let mut snapshots = Vec::with_capacity(member_keys.len());
        for key in member_keys {
            if let Some(m) = self.memberships.get_mut(&key) {
                m.deleted_at = Some(deleted_at);
                m.deleted_by = Some(device_id);
                m.version += 1;
                snapshots.push(m.clone());
            }
        }
        snapshots
    }

    fn tombstone_track_if_live(
        &mut self,
        track_id: Uuid,
        device_id: Uuid,
        deleted_at: DateTime<Utc>,
    ) -> Result<Option<CatalogFollowUp>, CoreError> {
        let Some(track) = self.tracks.get_mut(&track_id) else {
            return Ok(None);
        };
        if track.deleted_at.is_some() {
            return Ok(None);
        }
        track.deleted_at = Some(deleted_at);
        track.deleted_by = Some(device_id);
        track.version += 1;
        let updated = track.clone();

        let track_id_str = track_id.to_string();
        for ((key, dev_id), state) in &mut self.blob_deliveries {
            if key.kind == BlobKind::Track
                && key.id == track_id_str
                && (*state == BlobDeliveryState::Pending || *dev_id == device_id)
            {
                *state = BlobDeliveryState::NotNeeded;
            }
        }
        self.r2_staged_blobs
            .remove(&BlobKey::new(BlobKind::Track, track_id_str));

        Ok(Some(to_follow_up(
            CatalogEntityType::Track,
            updated.track_id.to_string(),
            MutationOp::Tombstone,
            &updated,
        )?))
    }

    fn tombstone_track_if_orphan(
        &mut self,
        track_id: Uuid,
        device_id: Uuid,
        deleted_at: DateTime<Utc>,
        follow_ups: &mut Vec<CatalogFollowUp>,
    ) -> Result<(), CoreError> {
        let live_remaining = self
            .memberships
            .values()
            .filter(|m| m.track_id == track_id && m.deleted_at.is_none())
            .count();
        if live_remaining == 0
            && let Some(follow_up) =
                self.tombstone_track_if_live(track_id, device_id, deleted_at)?
        {
            follow_ups.push(follow_up);
        }
        Ok(())
    }

    pub(super) fn tombstone_live_track_and_memberships(
        &mut self,
        track_id: Uuid,
        device_id: Uuid,
        deleted_at: DateTime<Utc>,
    ) -> Result<Option<(CatalogFollowUp, Vec<CatalogFollowUp>)>, CoreError> {
        let Some(track_follow) = self.tombstone_track_if_live(track_id, device_id, deleted_at)?
        else {
            return Ok(None);
        };

        let tombstoned_members = self.tombstone_memberships_where(device_id, deleted_at, |m| {
            m.track_id == track_id && m.deleted_at.is_none()
        });
        let mut follow_ups = Vec::with_capacity(tombstoned_members.len());
        for snapshot in tombstoned_members {
            follow_ups.push(to_follow_up(
                CatalogEntityType::PlaylistMembership,
                format!("{}:{}", snapshot.playlist_id, snapshot.track_id),
                MutationOp::Tombstone,
                &snapshot,
            )?);
        }
        Ok(Some((track_follow, follow_ups)))
    }

    fn record_blob_deliveries_for_upsert(
        &mut self,
        kind: BlobKind,
        blob_id: &str,
        origin_device_id: Uuid,
    ) {
        self.blob_deliveries.insert(
            (BlobKey::new(kind, blob_id), origin_device_id),
            BlobDeliveryState::Delivered,
        );
        let active_others: Vec<Uuid> = self
            .devices
            .values()
            .filter(|d| d.revoked_at.is_none() && d.device_id != origin_device_id)
            .map(|d| d.device_id)
            .collect();
        for dev_id in active_others {
            self.blob_deliveries
                .entry((BlobKey::new(kind, blob_id), dev_id))
                .or_insert(BlobDeliveryState::Pending);
        }
    }

    pub(super) fn restore_track_deliveries_on_resurrection(
        &mut self,
        track_id: Uuid,
        origin_device_id: Uuid,
    ) {
        let track_id_str = track_id.to_string();
        for ((key, dev_id), state) in &mut self.blob_deliveries {
            if key.kind == BlobKind::Track
                && key.id == track_id_str
                && (*state == BlobDeliveryState::NotNeeded
                    || (*state == BlobDeliveryState::Delivered && *dev_id != origin_device_id))
            {
                *state = BlobDeliveryState::Pending;
            }
        }
        let active_devices: Vec<Uuid> = self
            .devices
            .values()
            .filter(|d| d.revoked_at.is_none())
            .map(|d| d.device_id)
            .collect();
        for dev_id in active_devices {
            self.blob_deliveries
                .entry((BlobKey::new(BlobKind::Track, &track_id_str), dev_id))
                .or_insert(BlobDeliveryState::Pending);
        }
    }

    fn resurrect_playlist_if_tombstoned(
        &mut self,
        playlist_id: Uuid,
        follow_ups: &mut Vec<CatalogFollowUp>,
    ) -> Result<(), MutationExecError> {
        let Some(existing) = self.playlists.get(&playlist_id).cloned() else {
            return Ok(());
        };
        if existing.deleted_at.is_none() {
            return Ok(());
        }
        self.check_playlist_case_collision(playlist_id, &existing.name)?;
        let updated = Playlist {
            deleted_at: None,
            deleted_by: None,
            version: existing.version + 1,
            ..existing
        };
        self.playlists.insert(playlist_id, updated.clone());
        follow_ups.push(to_follow_up(
            CatalogEntityType::Playlist,
            updated.playlist_id.to_string(),
            MutationOp::Resurrect,
            &updated,
        )?);
        Ok(())
    }

    fn resurrect_track_if_tombstoned(
        &mut self,
        track_id: Uuid,
        origin_device_id: Uuid,
        follow_ups: &mut Vec<CatalogFollowUp>,
    ) -> Result<Option<Track>, MutationExecError> {
        let Some(existing) = self.tracks.get(&track_id).cloned() else {
            return Ok(None);
        };
        if existing.deleted_at.is_none() {
            return Ok(None);
        }
        self.check_track_case_collision(track_id, &existing.canonical_filename)?;
        let updated = Track {
            deleted_at: None,
            deleted_by: None,
            version: existing.version + 1,
            ..existing
        };
        self.tracks.insert(track_id, updated.clone());
        self.restore_track_deliveries_on_resurrection(track_id, origin_device_id);
        follow_ups.push(to_follow_up(
            CatalogEntityType::Track,
            updated.track_id.to_string(),
            MutationOp::Resurrect,
            &updated,
        )?);
        Ok(Some(updated))
    }

    fn ensure_track_has_live_membership(
        &mut self,
        track_id: Uuid,
        follow_ups: &mut Vec<CatalogFollowUp>,
    ) -> Result<(), MutationExecError> {
        let has_live = self
            .memberships
            .values()
            .any(|m| m.track_id == track_id && m.deleted_at.is_none());
        if has_live {
            return Ok(());
        }
        let latest = self
            .memberships
            .values()
            .filter(|m| m.track_id == track_id && m.deleted_at.is_some())
            .max_by_key(|m| (m.deleted_at, m.version))
            .cloned();
        let Some(latest) = latest else {
            return Ok(());
        };
        self.resurrect_playlist_if_tombstoned(latest.playlist_id, follow_ups)?;
        let key = (latest.playlist_id, latest.track_id);
        if let Some(m) = self.memberships.get_mut(&key) {
            m.deleted_at = None;
            m.deleted_by = None;
            m.version += 1;
            let snapshot = m.clone();
            follow_ups.push(to_follow_up(
                CatalogEntityType::PlaylistMembership,
                format!("{}:{}", snapshot.playlist_id, snapshot.track_id),
                MutationOp::Resurrect,
                &snapshot,
            )?);
        }
        Ok(())
    }

    fn resurrect_parent_track_for_tag(
        &mut self,
        tag: &TrackTag,
        origin_device_id: Uuid,
        deleted_at: Option<DateTime<Utc>>,
        deleted_by: Option<Uuid>,
        server_now: DateTime<Utc>,
        follow_ups: &mut Vec<CatalogFollowUp>,
    ) -> Result<SyncConflict, CoreError> {
        self.resurrect_track_if_tombstoned(tag.track_id, origin_device_id, follow_ups)
            .map_err(MutationExecError::into_core_error)?;
        self.ensure_track_has_live_membership(tag.track_id, follow_ups)
            .map_err(MutationExecError::into_core_error)?;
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
}
