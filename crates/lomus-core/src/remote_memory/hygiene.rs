use super::mutations::MutationExecError;
use super::{BlobKey, MemoryCatalogState, server_err};
use crate::audio::EMBEDDED_TAG_FIELDS;
use crate::domain::{
    BlobDeliveryState, BlobKind, CONFLICT_PRUNE_DAYS, CatalogEntityType, ConflictKind,
    ConflictResolution, DuplicateIgnore, MutationOp, PlaylistMembership, SyncConflict, Track,
    TrackTag, truncate_utc_micros, validate_track_tag_field,
};
use crate::error::CoreError;
use crate::protocol::{
    AppliedMutation, ConsolidateDuplicatesRequest, ConsolidateDuplicatesResponse,
    DeleteDuplicateIgnoreResponse, DuplicateIgnoreRequest, DuplicateIgnoreResponse,
    ResolveConflictRequest, ResolveConflictResponse, RestoreTrashedTrackResponse,
};
use crate::remote::conflict_error;
use chrono::{DateTime, Duration, Utc};
use std::collections::{BTreeMap, HashMap, HashSet};
use uuid::Uuid;

fn non_blank_trimmed(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|s| !s.is_empty())
}

fn parse_rating(raw: Option<&str>) -> Option<i64> {
    non_blank_trimmed(raw)?
        .parse::<i64>()
        .ok()
        .filter(|r| (1..=5).contains(r))
}

fn combine_notes(kept: Option<&str>, dropped: &[Option<&str>]) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    let mut seen_lines: HashSet<String> = HashSet::new();

    if let Some(k) = non_blank_trimmed(kept) {
        parts.push(k.to_string());
        for line in k.lines().map(str::trim).filter(|l| !l.is_empty()) {
            seen_lines.insert(line.to_string());
        }
    }
    for raw in dropped.iter().flatten() {
        let Some(trimmed) = non_blank_trimmed(Some(raw)) else {
            continue;
        };
        let mut new_lines = Vec::new();
        for line in trimmed.lines().map(str::trim).filter(|l| !l.is_empty()) {
            if seen_lines.insert(line.to_string()) {
                new_lines.push(line);
            }
        }
        if !new_lines.is_empty() {
            parts.push(new_lines.join("\n"));
        }
    }
    (!parts.is_empty()).then(|| parts.join("\n"))
}

impl MemoryCatalogState {
    fn prune_resolved_conflicts(&mut self, now: DateTime<Utc>) -> u64 {
        let cutoff = now - Duration::days(CONFLICT_PRUNE_DAYS);
        let before = self.sync_conflicts.len();
        self.sync_conflicts
            .retain(|_, c| c.resolved_at.is_none_or(|ts| ts >= cutoff));
        (before - self.sync_conflicts.len()) as u64
    }

    pub(super) fn resolve_conflict(
        &mut self,
        device_id: Uuid,
        conflict_id: Uuid,
        req: &ResolveConflictRequest,
    ) -> Result<ResolveConflictResponse, CoreError> {
        let server_now = truncate_utc_micros(Utc::now());
        let existing = self
            .sync_conflicts
            .get(&conflict_id)
            .cloned()
            .ok_or_else(|| server_err(404, "conflict_not_found", "sync conflict not found"))?;

        if existing.resolved_at.is_some() {
            if existing.resolution == Some(req.action) {
                let pruned_count = self.prune_resolved_conflicts(server_now);
                return Ok(ResolveConflictResponse {
                    conflict: existing,
                    applied_mutation: None,
                    pruned_count,
                });
            }
            return Err(conflict_error(
                "conflict_already_resolved",
                "sync conflict has already been resolved with a different action",
            ));
        }

        let applied_mutation = match req.action {
            ConflictResolution::AcceptWinner => None,
            ConflictResolution::RevertToOverwritten => {
                Some(self.publish_reverted_value(device_id, server_now, &existing)?)
            }
        };

        let updated_conflict = SyncConflict {
            resolved_at: Some(server_now),
            resolution: Some(req.action),
            resolved_by: Some(device_id),
            ..existing
        };
        self.sync_conflicts
            .insert(conflict_id, updated_conflict.clone());

        let conflict_payload = serde_json::to_value(&updated_conflict)?;
        self.append_changelog(
            CatalogEntityType::SyncConflict,
            &updated_conflict.conflict_id.to_string(),
            MutationOp::Upsert,
            &conflict_payload,
            device_id,
        );

        let pruned_count = self.prune_resolved_conflicts(server_now);
        Ok(ResolveConflictResponse {
            conflict: updated_conflict,
            applied_mutation,
            pruned_count,
        })
    }

    fn publish_reverted_value(
        &mut self,
        device_id: Uuid,
        server_now: DateTime<Utc>,
        conflict: &SyncConflict,
    ) -> Result<AppliedMutation, CoreError> {
        if conflict.conflict_kind == ConflictKind::Resurrection {
            return Err(server_err(
                400,
                "unsupported_resolution",
                "resurrection notices cannot be reverted via conflict resolution",
            ));
        }
        let losing_value = conflict.losing_value.as_deref();
        match conflict.entity_type {
            CatalogEntityType::TrackTag => {
                let tid = conflict.track_id.ok_or_else(|| {
                    server_err(
                        400,
                        "invalid_conflict",
                        "track_tag conflict missing track_id",
                    )
                })?;
                if let Err(msg) = validate_track_tag_field(&conflict.field_name, losing_value) {
                    return Err(server_err(400, "invalid_tag_field", &msg));
                }
                let key = (tid, conflict.field_name.clone());
                let next_version = self.track_tags.get(&key).map_or(1, |t| t.version + 1);
                let out = TrackTag {
                    track_id: tid,
                    field_name: conflict.field_name.clone(),
                    field_value: losing_value.map(str::to_string),
                    edited_at: server_now,
                    edited_by: device_id,
                    version: next_version,
                };
                self.track_tags.insert(key, out.clone());
                if conflict.field_name == "cover_art_hash"
                    && let Some(art_hash) = losing_value
                {
                    let active_devices: Vec<Uuid> = self
                        .devices
                        .values()
                        .filter(|d| d.revoked_at.is_none())
                        .map(|d| d.device_id)
                        .collect();
                    for dev_id in active_devices {
                        self.blob_deliveries
                            .entry((BlobKey::new(BlobKind::CoverArt, art_hash), dev_id))
                            .or_insert(BlobDeliveryState::Pending);
                    }
                }
                let payload = serde_json::to_value(&out)?;
                let seq = self.append_changelog(
                    CatalogEntityType::TrackTag,
                    &conflict.entity_id,
                    MutationOp::Upsert,
                    &payload,
                    device_id,
                );
                Ok(AppliedMutation {
                    entity_type: CatalogEntityType::TrackTag,
                    entity_id: conflict.entity_id.clone(),
                    seq,
                    new_version: out.version,
                })
            }
            CatalogEntityType::Track => {
                let tid = conflict.track_id.ok_or_else(|| {
                    server_err(400, "invalid_conflict", "track conflict missing track_id")
                })?;
                let filename = losing_value.ok_or_else(|| {
                    server_err(
                        400,
                        "invalid_conflict",
                        "cannot revert canonical_filename to NULL",
                    )
                })?;
                self.check_track_case_collision(tid, filename)
                    .map_err(MutationExecError::into_core_error)?;
                let track = self
                    .tracks
                    .get_mut(&tid)
                    .ok_or_else(|| server_err(404, "track_not_found", "track not found"))?;
                track.canonical_filename = filename.to_string();
                track.filename_edited_at = server_now;
                track.filename_edited_by = device_id;
                track.version += 1;
                let out = track.clone();
                self.append_reverted_entity(
                    CatalogEntityType::Track,
                    &conflict.entity_id,
                    &out,
                    out.version,
                    device_id,
                )
            }
            CatalogEntityType::Playlist => {
                let pid = conflict.playlist_id.ok_or_else(|| {
                    server_err(
                        400,
                        "invalid_conflict",
                        "playlist conflict missing playlist_id",
                    )
                })?;
                let name = losing_value.ok_or_else(|| {
                    server_err(
                        400,
                        "invalid_conflict",
                        "cannot revert playlist name to NULL",
                    )
                })?;
                self.check_playlist_case_collision(pid, name)
                    .map_err(MutationExecError::into_core_error)?;
                let playlist = self
                    .playlists
                    .get_mut(&pid)
                    .ok_or_else(|| server_err(404, "playlist_not_found", "playlist not found"))?;
                playlist.name = name.to_string();
                playlist.name_edited_at = server_now;
                playlist.name_edited_by = device_id;
                playlist.version += 1;
                let out = playlist.clone();
                self.append_reverted_entity(
                    CatalogEntityType::Playlist,
                    &conflict.entity_id,
                    &out,
                    out.version,
                    device_id,
                )
            }
            _ => Err(server_err(
                400,
                "unsupported_conflict_entity",
                "cannot revert unsupported entity_type",
            )),
        }
    }

    fn append_reverted_entity<T: serde::Serialize>(
        &mut self,
        entity_type: CatalogEntityType,
        entity_id: &str,
        entity: &T,
        new_version: i64,
        device_id: Uuid,
    ) -> Result<AppliedMutation, CoreError> {
        let payload = serde_json::to_value(entity)?;
        let seq = self.append_changelog(
            entity_type,
            entity_id,
            MutationOp::Upsert,
            &payload,
            device_id,
        );
        Ok(AppliedMutation {
            entity_type,
            entity_id: entity_id.to_string(),
            seq,
            new_version,
        })
    }

    pub(super) fn ignore_duplicate_pair(
        &mut self,
        device_id: Uuid,
        req: &DuplicateIgnoreRequest,
    ) -> Result<DuplicateIgnoreResponse, CoreError> {
        let (track_a_id, track_b_id) =
            DuplicateIgnore::canonical_pair(req.track_a_id, req.track_b_id)?;
        let both_live = self
            .tracks
            .get(&track_a_id)
            .is_some_and(|t| t.deleted_at.is_none())
            && self
                .tracks
                .get(&track_b_id)
                .is_some_and(|t| t.deleted_at.is_none());
        if !both_live {
            return Err(server_err(
                404,
                "track_not_found",
                "both tracks in a duplicate_ignore pair must exist and be active",
            ));
        }

        let key = (track_a_id, track_b_id);
        if let Some(existing) = self.duplicate_ignores.get(&key).cloned() {
            return Ok(DuplicateIgnoreResponse {
                ignore: existing,
                seq: self.current_seq(),
            });
        }

        let ignore = DuplicateIgnore {
            track_a_id,
            track_b_id,
            created_at: truncate_utc_micros(Utc::now()),
        };
        self.duplicate_ignores.insert(key, ignore.clone());
        let payload = serde_json::to_value(&ignore)?;
        let seq = self.append_changelog(
            CatalogEntityType::DuplicateIgnore,
            &format!("{track_a_id}:{track_b_id}"),
            MutationOp::Upsert,
            &payload,
            device_id,
        );
        Ok(DuplicateIgnoreResponse { ignore, seq })
    }

    pub(super) fn remove_duplicate_ignore(
        &mut self,
        device_id: Uuid,
        req: &DuplicateIgnoreRequest,
    ) -> Result<DeleteDuplicateIgnoreResponse, CoreError> {
        let (track_a_id, track_b_id) =
            DuplicateIgnore::canonical_pair(req.track_a_id, req.track_b_id)?;
        let removed = self.duplicate_ignores.remove(&(track_a_id, track_b_id));
        let (removed_flag, seq) = if let Some(ignore) = removed {
            let payload = serde_json::to_value(&ignore)?;
            let seq = self.append_changelog(
                CatalogEntityType::DuplicateIgnore,
                &format!("{track_a_id}:{track_b_id}"),
                MutationOp::Tombstone,
                &payload,
                device_id,
            );
            (true, Some(seq))
        } else {
            (false, None)
        };
        Ok(DeleteDuplicateIgnoreResponse {
            track_a_id,
            track_b_id,
            removed: removed_flag,
            seq,
        })
    }

    pub(super) fn consolidate_duplicates(
        &mut self,
        device_id: Uuid,
        req: &ConsolidateDuplicatesRequest,
    ) -> Result<ConsolidateDuplicatesResponse, CoreError> {
        if req.dropped_track_ids.is_empty() {
            return Err(server_err(
                400,
                "invalid_consolidation",
                "dropped_track_ids must contain at least one track_id",
            ));
        }
        let mut dropped_ids = Vec::with_capacity(req.dropped_track_ids.len());
        let mut seen = HashSet::new();
        for &id in &req.dropped_track_ids {
            if id == req.kept_track_id {
                return Err(server_err(
                    400,
                    "invalid_consolidation",
                    "kept_track_id cannot appear in dropped_track_ids",
                ));
            }
            if seen.insert(id) {
                dropped_ids.push(id);
            }
        }

        let mut all_ids = Vec::with_capacity(1 + dropped_ids.len());
        all_ids.push(req.kept_track_id);
        all_ids.extend_from_slice(&dropped_ids);

        for &tid in &all_ids {
            let live = self
                .tracks
                .get(&tid)
                .is_some_and(|t| t.deleted_at.is_none());
            if !live {
                return Err(server_err(
                    404,
                    "track_not_found",
                    "all consolidated tracks must exist and be active",
                ));
            }
        }

        let server_now = truncate_utc_micros(Utc::now());
        let mut kept_track = self
            .tracks
            .get(&req.kept_track_id)
            .cloned()
            .expect("checked");
        let earliest_date_added = all_ids
            .iter()
            .filter_map(|id| self.tracks.get(id).map(|t| t.date_added))
            .min()
            .unwrap_or(kept_track.date_added);

        let mut last_seq: Option<i64> = None;
        if earliest_date_added < kept_track.date_added {
            kept_track.date_added = earliest_date_added;
            kept_track.version += 1;
            self.tracks.insert(kept_track.track_id, kept_track.clone());
            let payload = serde_json::to_value(&kept_track)?;
            last_seq = Some(self.append_changelog(
                CatalogEntityType::Track,
                &kept_track.track_id.to_string(),
                MutationOp::Upsert,
                &payload,
                device_id,
            ));
        }

        let live_playlists: HashSet<Uuid> = self
            .playlists
            .values()
            .filter(|p| p.deleted_at.is_none())
            .map(|p| p.playlist_id)
            .collect();
        let kept_playlists: HashSet<Uuid> = self
            .memberships
            .values()
            .filter(|m| m.track_id == req.kept_track_id && m.deleted_at.is_none())
            .map(|m| m.playlist_id)
            .collect();

        let dropped_set: HashSet<Uuid> = dropped_ids.iter().copied().collect();
        let mut to_merge: BTreeMap<Uuid, DateTime<Utc>> = BTreeMap::new();
        for m in self.memberships.values() {
            if dropped_set.contains(&m.track_id)
                && m.deleted_at.is_none()
                && live_playlists.contains(&m.playlist_id)
                && !kept_playlists.contains(&m.playlist_id)
            {
                to_merge
                    .entry(m.playlist_id)
                    .and_modify(|ts| {
                        if m.added_at < *ts {
                            *ts = m.added_at;
                        }
                    })
                    .or_insert(m.added_at);
            }
        }

        let mut merged_playlist_ids = Vec::with_capacity(to_merge.len());
        for (playlist_id, added_at) in to_merge {
            let key = (playlist_id, req.kept_track_id);
            let next_ver = self.memberships.get(&key).map_or(1, |m| m.version + 1);
            let membership = PlaylistMembership {
                playlist_id,
                track_id: req.kept_track_id,
                added_at,
                added_by: device_id,
                version: next_ver,
                deleted_at: None,
                deleted_by: None,
            };
            self.memberships.insert(key, membership.clone());
            let payload = serde_json::to_value(&membership)?;
            last_seq = Some(self.append_changelog(
                CatalogEntityType::PlaylistMembership,
                &format!("{}:{}", membership.playlist_id, membership.track_id),
                MutationOp::Upsert,
                &payload,
                device_id,
            ));
            merged_playlist_ids.push(playlist_id);
        }

        let tag_snapshot: HashMap<(Uuid, String), Option<String>> = self
            .track_tags
            .iter()
            .filter(|((tid, _), _)| all_ids.contains(tid))
            .map(|(k, v)| (k.clone(), v.field_value.clone()))
            .collect();
        let get_tag = |tid: Uuid, field: &str| -> Option<&str> {
            tag_snapshot
                .get(&(tid, field.to_string()))
                .and_then(|v| v.as_deref())
        };

        let mut backfilled_fields = Vec::new();
        for &field in EMBEDDED_TAG_FIELDS {
            if non_blank_trimmed(get_tag(req.kept_track_id, field)).is_some() {
                continue;
            }
            if let Some(val) = dropped_ids
                .iter()
                .find_map(|&drop_id| non_blank_trimmed(get_tag(drop_id, field)).map(str::to_string))
            {
                let seq = self.upsert_consolidated_tag(
                    req.kept_track_id,
                    field,
                    &val,
                    server_now,
                    device_id,
                )?;
                last_seq = Some(seq);
                backfilled_fields.push(field.to_string());
            }
        }

        let kept_rating = parse_rating(get_tag(req.kept_track_id, "rating"));
        let max_rating = std::iter::once(kept_rating)
            .chain(
                dropped_ids
                    .iter()
                    .map(|&id| parse_rating(get_tag(id, "rating"))),
            )
            .flatten()
            .max();
        if let Some(best_rating) = max_rating
            && kept_rating != Some(best_rating)
        {
            let seq = self.upsert_consolidated_tag(
                req.kept_track_id,
                "rating",
                &best_rating.to_string(),
                server_now,
                device_id,
            )?;
            last_seq = Some(seq);
            backfilled_fields.push("rating".to_string());
        }

        let kept_notes = get_tag(req.kept_track_id, "notes");
        let dropped_notes: Vec<Option<&str>> =
            dropped_ids.iter().map(|&id| get_tag(id, "notes")).collect();
        if let Some(combined) = combine_notes(kept_notes, &dropped_notes)
            && non_blank_trimmed(kept_notes) != Some(combined.as_str())
        {
            let seq = self.upsert_consolidated_tag(
                req.kept_track_id,
                "notes",
                &combined,
                server_now,
                device_id,
            )?;
            last_seq = Some(seq);
            backfilled_fields.push("notes".to_string());
        }

        let mut tombstoned_track_ids = Vec::with_capacity(dropped_ids.len());
        for drop_id in dropped_ids {
            if let Some((track_follow, mem_follows)) =
                self.tombstone_live_track_and_memberships(drop_id, device_id, server_now)?
            {
                let mut seq = self.append_changelog(
                    track_follow.entity_type,
                    &track_follow.entity_id,
                    track_follow.op,
                    &track_follow.payload,
                    device_id,
                );
                if let Some(f_seq) = self.append_follow_ups(&mem_follows, device_id) {
                    seq = seq.max(f_seq);
                }
                last_seq = Some(seq);
                tombstoned_track_ids.push(drop_id);
            }
        }

        let seq = last_seq.unwrap_or_else(|| self.current_seq());
        Ok(ConsolidateDuplicatesResponse {
            kept_track,
            merged_playlist_ids,
            backfilled_fields,
            tombstoned_track_ids,
            seq,
        })
    }

    fn upsert_consolidated_tag(
        &mut self,
        track_id: Uuid,
        field_name: &str,
        field_value: &str,
        server_now: DateTime<Utc>,
        device_id: Uuid,
    ) -> Result<i64, CoreError> {
        let key = (track_id, field_name.to_string());
        let next_ver = self.track_tags.get(&key).map_or(1, |t| t.version + 1);
        let tag = TrackTag {
            track_id,
            field_name: field_name.to_string(),
            field_value: Some(field_value.to_string()),
            edited_at: server_now,
            edited_by: device_id,
            version: next_ver,
        };
        self.track_tags.insert(key, tag.clone());
        let payload = serde_json::to_value(&tag)?;
        Ok(self.append_changelog(
            CatalogEntityType::TrackTag,
            &format!("{track_id}:{field_name}"),
            MutationOp::Upsert,
            &payload,
            device_id,
        ))
    }

    pub(super) fn restore_trashed_track(
        &mut self,
        device_id: Uuid,
        track_id: Uuid,
    ) -> Result<RestoreTrashedTrackResponse, CoreError> {
        let existing = self
            .tracks
            .get(&track_id)
            .cloned()
            .ok_or_else(|| server_err(404, "track_not_found", "track does not exist"))?;

        let Some(tombstone_deleted_at) = existing.deleted_at else {
            return Ok(RestoreTrashedTrackResponse {
                track: existing,
                restored_playlist_ids: Vec::new(),
                seq: self.current_seq(),
            });
        };

        self.check_track_case_collision(track_id, &existing.canonical_filename)
            .map_err(MutationExecError::into_core_error)?;

        let restored_track = Track {
            deleted_at: None,
            deleted_by: None,
            version: existing.version + 1,
            ..existing
        };
        self.tracks.insert(track_id, restored_track.clone());
        self.restore_track_deliveries_on_resurrection(track_id, device_id);

        let track_payload = serde_json::to_value(&restored_track)?;
        let mut last_seq = self.append_changelog(
            CatalogEntityType::Track,
            &track_id.to_string(),
            MutationOp::Resurrect,
            &track_payload,
            device_id,
        );

        let live_playlists: HashSet<Uuid> = self
            .playlists
            .values()
            .filter(|p| p.deleted_at.is_none())
            .map(|p| p.playlist_id)
            .collect();

        let mut candidates: Vec<PlaylistMembership> = self
            .memberships
            .values()
            .filter(|m| m.track_id == track_id && m.deleted_at.is_some())
            .cloned()
            .collect();
        candidates.sort_by(|a, b| {
            b.deleted_at
                .cmp(&a.deleted_at)
                .then_with(|| a.playlist_id.cmp(&b.playlist_id))
        });

        let matching_ts: Vec<Uuid> = candidates
            .iter()
            .filter(|m| {
                m.deleted_at == Some(tombstone_deleted_at)
                    && live_playlists.contains(&m.playlist_id)
            })
            .map(|m| m.playlist_id)
            .collect();

        let to_restore_ids: Vec<Uuid> = if !matching_ts.is_empty() {
            matching_ts
        } else {
            candidates
                .iter()
                .filter(|m| live_playlists.contains(&m.playlist_id))
                .map(|m| m.playlist_id)
                .take(1)
                .collect()
        };

        let mut restored_playlist_ids = Vec::with_capacity(to_restore_ids.len());
        for playlist_id in to_restore_ids {
            if let Some(m) = self.memberships.get_mut(&(playlist_id, track_id)) {
                m.deleted_at = None;
                m.deleted_by = None;
                m.version += 1;
                let snapshot = m.clone();
                let payload = serde_json::to_value(&snapshot)?;
                last_seq = self.append_changelog(
                    CatalogEntityType::PlaylistMembership,
                    &format!("{playlist_id}:{track_id}"),
                    MutationOp::Resurrect,
                    &payload,
                    device_id,
                );
                restored_playlist_ids.push(playlist_id);
            }
        }

        Ok(RestoreTrashedTrackResponse {
            track: restored_track,
            restored_playlist_ids,
            seq: last_seq,
        })
    }
}
