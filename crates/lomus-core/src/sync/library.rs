use super::SyncDiskContext;
use super::fs_align::{delete_membership_local_file_with, trash_or_delete_track_files};
use super::push::update_track_tags_with;
use crate::blob_transfer::place_existing_track_into_missing_playlists;
use crate::domain::{
    BatchTrackUpdate, BatchTrackUpdateResult, CatalogEntityType, MutationOp, PendingFsOpPayload,
    Playlist, PlaylistMembership, RenamePlaylistResult, Track, truncate_utc_micros,
};
use crate::error::CoreError;
use crate::fs_ops::{FsOps, RealFsOps, is_case_only_rename, retry_on_sharing_violation};
use crate::sanitize::sanitize_playlist_name;
use crate::scanner::{enqueue_outbox, update_local_files_for_dir_rename};
use crate::store::{
    LocalStore, enqueue_pending_fs_op_tx, upsert_local_membership, upsert_local_playlist,
};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use uuid::Uuid;

/// Creates a new **Playlist** directory on disk (with cross-OS sanitization) and queues
/// an outbox mutation for sync.
pub fn create_playlist(store: &LocalStore, raw_name: &str) -> Result<Playlist, CoreError> {
    let device_id = store.get_device_id()?.ok_or(CoreError::NotInitialized)?;
    let library_root = store.get_library_root()?.ok_or(CoreError::NotInitialized)?;
    create_playlist_with(store, device_id, &library_root, &RealFsOps, raw_name)
}

pub(super) fn create_playlist_with(
    store: &LocalStore,
    device_id: Uuid,
    library_root: &Path,
    fs_ops: &dyn FsOps,
    raw_name: &str,
) -> Result<Playlist, CoreError> {
    let clean_name = validate_playlist_input(raw_name)?;
    let snapshot = store.effective_library_snapshot()?;
    if let Some(existing) = snapshot
        .playlists
        .iter()
        .find(|p| p.name.to_lowercase() == clean_name.to_lowercase())
    {
        return Err(CoreError::Conflict(format!(
            "Playlist '{}' already exists",
            existing.name
        )));
    }

    let now = truncate_utc_micros(Utc::now());
    let playlist = Playlist {
        playlist_id: Uuid::new_v4(),
        name: clean_name,
        name_edited_at: now,
        name_edited_by: device_id,
        version: 0,
        deleted_at: None,
        deleted_by: None,
    };

    fs_ops.create_dir_all(&library_root.join(&playlist.name))?;

    store.with_tx(|conn| {
        upsert_or_coalesce_outbox(
            conn,
            CatalogEntityType::Playlist,
            &playlist.playlist_id.to_string(),
            MutationOp::Upsert,
            0,
            serde_json::to_value(&playlist)?,
            now,
        )
    })?;

    Ok(playlist)
}

/// Renames an active **Playlist** (with cross-OS sanitization + LWW timestamp), updates the
/// local folder (deferring to `pending_fs_ops` on sharing violations), and queues sync outbox.
pub fn rename_playlist(
    store: &LocalStore,
    playlist_id: Uuid,
    raw_new_name: &str,
    fs_ops: &dyn FsOps,
) -> Result<RenamePlaylistResult, CoreError> {
    let device_id = store.get_device_id()?.ok_or(CoreError::NotInitialized)?;
    let library_root = store.get_library_root()?.ok_or(CoreError::NotInitialized)?;
    let mut ctx = SyncDiskContext {
        store,
        library_root: &library_root,
        fs_ops,
        deferred_count: 0,
        warnings: Vec::new(),
    };
    rename_playlist_with(&mut ctx, device_id, playlist_id, raw_new_name)
}

pub(super) fn rename_playlist_with(
    ctx: &mut SyncDiskContext<'_>,
    device_id: Uuid,
    playlist_id: Uuid,
    raw_new_name: &str,
) -> Result<RenamePlaylistResult, CoreError> {
    let clean_name = validate_playlist_input(raw_new_name)?;
    let snapshot = ctx.store.effective_library_snapshot()?;
    let existing = snapshot
        .playlists
        .iter()
        .find(|p| p.playlist_id == playlist_id)
        .cloned()
        .ok_or_else(|| CoreError::InvalidArgument(format!("playlist {playlist_id} not found")))?;

    if let Some(collision) = snapshot.playlists.iter().find(|p| {
        p.playlist_id != playlist_id && p.name.to_lowercase() == clean_name.to_lowercase()
    }) {
        return Err(CoreError::Conflict(format!(
            "Playlist '{}' already exists",
            collision.name
        )));
    }

    if existing.name == clean_name {
        return Ok(RenamePlaylistResult {
            playlist: existing,
            warnings: Vec::new(),
        });
    }

    let old_name = existing.name.clone();
    let now = truncate_utc_micros(Utc::now());
    let updated = Playlist {
        name: clean_name.clone(),
        name_edited_at: now,
        name_edited_by: device_id,
        ..existing
    };

    let from_dir = ctx.library_root.join(&old_name);
    let to_dir = ctx.library_root.join(&clean_name);
    let mut dir_renamed = false;

    if from_dir.exists() {
        let (res, attempts) =
            rename_dir_with_retry(ctx.fs_ops, ctx.library_root, &from_dir, &to_dir);
        match res {
            Ok(()) => {
                dir_renamed = true;
            }
            Err(err) if ctx.fs_ops.is_sharing_violation(&err) => {
                let err_msg = err.to_string();
                ctx.store.with_tx(|conn| {
                    enqueue_pending_fs_op_tx(
                        conn,
                        &PendingFsOpPayload::RenameDir {
                            from_name: old_name.clone(),
                            to_name: clean_name.clone(),
                        },
                        attempts as i64,
                        &err_msg,
                        &Utc::now().to_rfc3339(),
                    )
                })?;
                ctx.deferred_count += 1;
                ctx.warnings.push(format!(
                    "Deferred folder rename '{old_name}' -> '{clean_name}' ({err_msg})"
                ));
            }
            Err(err) => return Err(err.into()),
        }
    } else if !to_dir.exists() {
        ctx.fs_ops.create_dir_all(&to_dir)?;
    }

    ctx.store.with_tx(|conn| {
        if dir_renamed {
            update_local_files_for_dir_rename(conn, &old_name, &clean_name)?;
        }
        if let Some(base_version) = playlist_catalog_version(conn, playlist_id)?
            && base_version > 0
        {
            upsert_local_playlist(conn, &updated)?;
            upsert_or_coalesce_outbox(
                conn,
                CatalogEntityType::Playlist,
                &playlist_id.to_string(),
                MutationOp::Upsert,
                base_version,
                serde_json::to_value(&updated)?,
                now,
            )?;
        } else {
            upsert_or_coalesce_outbox(
                conn,
                CatalogEntityType::Playlist,
                &playlist_id.to_string(),
                MutationOp::Upsert,
                0,
                serde_json::to_value(&updated)?,
                now,
            )?;
        }
        Ok(())
    })?;

    Ok(RenamePlaylistResult {
        playlist: updated,
        warnings: std::mem::take(&mut ctx.warnings),
    })
}

/// Tombstones an active **Playlist** and cascades **Playlist Membership** removals,
/// preserving shared **Tracks** that remain in another **Playlist** while moving newly
/// orphaned **Tracks** into `<Library Root>/.lomus/trash/`.
pub fn tombstone_playlist(
    store: &LocalStore,
    playlist_id: Uuid,
    fs_ops: &dyn FsOps,
) -> Result<Vec<String>, CoreError> {
    let device_id = store.get_device_id()?.ok_or(CoreError::NotInitialized)?;
    let library_root = store.get_library_root()?.ok_or(CoreError::NotInitialized)?;
    let mut ctx = SyncDiskContext {
        store,
        library_root: &library_root,
        fs_ops,
        deferred_count: 0,
        warnings: Vec::new(),
    };
    tombstone_playlist_with(&mut ctx, device_id, playlist_id)
}

pub(super) fn tombstone_playlist_with(
    ctx: &mut SyncDiskContext<'_>,
    device_id: Uuid,
    playlist_id: Uuid,
) -> Result<Vec<String>, CoreError> {
    let snapshot = ctx.store.effective_library_snapshot()?;
    let Some(playlist) = snapshot
        .playlists
        .iter()
        .find(|p| p.playlist_id == playlist_id)
        .cloned()
    else {
        return Ok(Vec::new());
    };

    let tracks_by_id: HashMap<Uuid, Track> = snapshot
        .tracks
        .iter()
        .map(|t| (t.track_id, t.clone()))
        .collect();

    let mut active_membership_counts: HashMap<Uuid, usize> = HashMap::new();
    let mut playlist_memberships = Vec::new();
    for m in &snapshot.memberships {
        *active_membership_counts.entry(m.track_id).or_insert(0) += 1;
        if m.playlist_id == playlist_id {
            playlist_memberships.push(m.clone());
        }
    }

    let now = truncate_utc_micros(Utc::now());
    let mut orphaned_tracks = Vec::new();

    for m in &playlist_memberships {
        let Some(track) = tracks_by_id.get(&m.track_id) else {
            continue;
        };
        let remaining = active_membership_counts
            .get(&m.track_id)
            .copied()
            .unwrap_or(0)
            .saturating_sub(1);
        if remaining == 0 {
            trash_or_delete_track_files(ctx, track)?;
            orphaned_tracks.push(track.clone());
        } else {
            delete_membership_local_file_with(ctx, &playlist.name, track)?;
        }
    }

    ctx.store.with_tx(|conn| {
        for m in &playlist_memberships {
            tombstone_or_cancel_membership_tx(conn, m, device_id, now)?;
        }
        for track in &orphaned_tracks {
            tombstone_or_cancel_track_tx(conn, track, device_id, now)?;
        }
        tombstone_or_cancel_playlist_tx(conn, &playlist, device_id, now)?;
        Ok(())
    })?;

    // Best-effort cleanup of empty playlist directory.
    let _ = fs::remove_dir(ctx.library_root.join(&playlist.name));

    Ok(std::mem::take(&mut ctx.warnings))
}

/// Applies a uniform [`BatchTrackUpdate`] (Playlist Memberships, Tags/Ratings, and/or Tombstone)
/// across the selected `track_ids`.
pub fn batch_update_tracks(
    store: &LocalStore,
    track_ids: &[Uuid],
    update: &BatchTrackUpdate<'_>,
    fs_ops: &dyn FsOps,
) -> Result<BatchTrackUpdateResult, CoreError> {
    let device_id = store.get_device_id()?.ok_or(CoreError::NotInitialized)?;
    let library_root = store.get_library_root()?.ok_or(CoreError::NotInitialized)?;
    let mut ctx = SyncDiskContext {
        store,
        library_root: &library_root,
        fs_ops,
        deferred_count: 0,
        warnings: Vec::new(),
    };
    batch_update_tracks_with(&mut ctx, device_id, track_ids, update)
}

pub(super) fn batch_update_tracks_with(
    ctx: &mut SyncDiskContext<'_>,
    device_id: Uuid,
    track_ids: &[Uuid],
    update: &BatchTrackUpdate<'_>,
) -> Result<BatchTrackUpdateResult, CoreError> {
    let mut unique_ids = Vec::with_capacity(track_ids.len());
    let mut seen_ids = HashSet::with_capacity(track_ids.len());
    for &id in track_ids {
        if seen_ids.insert(id) {
            unique_ids.push(id);
        }
    }
    if unique_ids.is_empty() {
        return Ok(BatchTrackUpdateResult::default());
    }

    let snapshot = ctx.store.effective_library_snapshot()?;
    let playlists_by_id: HashMap<Uuid, Playlist> = snapshot
        .playlists
        .iter()
        .map(|p| (p.playlist_id, p.clone()))
        .collect();
    let tracks_by_id: HashMap<Uuid, Track> = snapshot
        .tracks
        .iter()
        .map(|t| (t.track_id, t.clone()))
        .collect();

    let mut memberships_by_track: HashMap<Uuid, HashMap<Uuid, PlaylistMembership>> = HashMap::new();
    for m in &snapshot.memberships {
        memberships_by_track
            .entry(m.track_id)
            .or_default()
            .insert(m.playlist_id, m.clone());
    }

    let mut tracks_updated = 0usize;
    let add_set: HashSet<Uuid> = update.add_playlist_ids.iter().copied().collect();

    for track_id in unique_ids {
        let Some(track) = tracks_by_id.get(&track_id).cloned() else {
            continue;
        };

        if update.tombstone {
            trash_or_delete_track_files(ctx, &track)?;
            let now = truncate_utc_micros(Utc::now());
            let track_memberships: Vec<PlaylistMembership> = memberships_by_track
                .get(&track_id)
                .map(|m| m.values().cloned().collect())
                .unwrap_or_default();
            ctx.store.with_tx(|conn| {
                for m in &track_memberships {
                    tombstone_or_cancel_membership_tx(conn, m, device_id, now)?;
                }
                tombstone_or_cancel_track_tx(conn, &track, device_id, now)?;
                Ok(())
            })?;
            tracks_updated += 1;
            continue;
        }

        if !update.tag_updates.is_empty() {
            let tag_warnings =
                update_track_tags_with(ctx, device_id, track_id, update.tag_updates, None)?;
            ctx.warnings.extend(tag_warnings);
        }

        let current_memberships = memberships_by_track.entry(track_id).or_default().clone();
        let to_add: Vec<&Playlist> = update
            .add_playlist_ids
            .iter()
            .filter(|pid| !current_memberships.contains_key(pid))
            .filter_map(|pid| playlists_by_id.get(pid))
            .collect();
        let to_remove: Vec<(&Playlist, &PlaylistMembership)> = update
            .remove_playlist_ids
            .iter()
            .filter(|pid| !add_set.contains(pid))
            .filter_map(|pid| {
                let p = playlists_by_id.get(pid)?;
                let m = current_memberships.get(pid)?;
                Some((p, m))
            })
            .collect();

        if !to_add.is_empty() {
            let target_names: Vec<String> = to_add.iter().map(|p| p.name.clone()).collect();
            if let Some(existing_abs) =
                find_existing_local_track_path(ctx.store, ctx.library_root, &track)?
            {
                place_existing_track_into_missing_playlists(
                    ctx,
                    &track,
                    &existing_abs,
                    &target_names,
                )?;
            }
            let now = truncate_utc_micros(Utc::now());
            ctx.store.with_tx(|conn| {
                for p in &to_add {
                    upsert_or_resurrect_membership_tx(
                        conn,
                        p.playlist_id,
                        track_id,
                        device_id,
                        now,
                    )?;
                }
                Ok(())
            })?;
        }

        if !to_remove.is_empty() {
            let final_count = current_memberships.len() + to_add.len() - to_remove.len();
            let now = truncate_utc_micros(Utc::now());
            if final_count == 0 {
                trash_or_delete_track_files(ctx, &track)?;
                ctx.store.with_tx(|conn| {
                    for (_, m) in &to_remove {
                        tombstone_or_cancel_membership_tx(conn, m, device_id, now)?;
                    }
                    tombstone_or_cancel_track_tx(conn, &track, device_id, now)?;
                    Ok(())
                })?;
            } else {
                for (playlist, _) in &to_remove {
                    delete_membership_local_file_with(ctx, &playlist.name, &track)?;
                }
                ctx.store.with_tx(|conn| {
                    for (_, m) in &to_remove {
                        tombstone_or_cancel_membership_tx(conn, m, device_id, now)?;
                    }
                    Ok(())
                })?;
            }
        }

        if !update.tag_updates.is_empty() || !to_add.is_empty() || !to_remove.is_empty() {
            tracks_updated += 1;
        }
    }

    Ok(BatchTrackUpdateResult {
        tracks_updated,
        warnings: std::mem::take(&mut ctx.warnings),
    })
}

fn validate_playlist_input(raw_name: &str) -> Result<String, CoreError> {
    let trimmed = raw_name.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return Err(CoreError::InvalidArgument(
            "Playlist name cannot be empty".to_string(),
        ));
    }
    let clean = sanitize_playlist_name(trimmed);
    if clean.is_empty() || clean == "." || clean == ".." {
        return Err(CoreError::InvalidArgument(
            "Playlist name cannot be empty".to_string(),
        ));
    }
    Ok(clean)
}

fn rename_dir_with_retry(
    fs_ops: &dyn FsOps,
    library_root: &Path,
    from: &Path,
    to: &Path,
) -> (std::io::Result<()>, usize) {
    if !is_case_only_rename(from, to) {
        return retry_on_sharing_violation(fs_ops, || fs_ops.rename_dir(from, to));
    }
    let tmp_dir = library_root
        .join(".lomus")
        .join("tmp")
        .join(format!("dir_rename_{}", Uuid::new_v4()));
    if let Some(parent) = tmp_dir.parent()
        && let Err(err) = fs_ops.create_dir_all(parent)
    {
        return (Err(err), 1);
    }
    let (res, attempts) = retry_on_sharing_violation(fs_ops, || fs_ops.rename_dir(from, &tmp_dir));
    if res.is_err() {
        return (res, attempts);
    }
    let (res2, attempts2) = retry_on_sharing_violation(fs_ops, || fs_ops.rename_dir(&tmp_dir, to));
    if res2.is_err() {
        let _ = RealFsOps.rename_dir(&tmp_dir, from);
    }
    (res2, attempts + attempts2)
}

fn find_existing_local_track_path(
    store: &LocalStore,
    library_root: &Path,
    track: &Track,
) -> Result<Option<std::path::PathBuf>, CoreError> {
    for lf in store.list_local_files()? {
        if lf.track_id == Some(track.track_id)
            || (lf.codec == track.codec && lf.stream_hash == track.stream_hash)
        {
            let candidate = library_root.join(&lf.relative_path);
            if candidate.exists() {
                return Ok(Some(candidate));
            }
        }
    }
    Ok(None)
}

fn playlist_catalog_version(
    conn: &Connection,
    playlist_id: Uuid,
) -> Result<Option<i64>, CoreError> {
    conn.query_row(
        "SELECT version FROM playlists WHERE playlist_id = ?1",
        params![playlist_id.to_string()],
        |r| r.get(0),
    )
    .optional()
    .map_err(Into::into)
}

fn track_catalog_version(conn: &Connection, track_id: Uuid) -> Result<Option<i64>, CoreError> {
    conn.query_row(
        "SELECT version FROM tracks WHERE track_id = ?1",
        params![track_id.to_string()],
        |r| r.get(0),
    )
    .optional()
    .map_err(Into::into)
}

fn membership_catalog_row(
    conn: &Connection,
    playlist_id: Uuid,
    track_id: Uuid,
) -> Result<Option<(i64, bool)>, CoreError> {
    conn.query_row(
        "SELECT version, deleted_at IS NOT NULL FROM playlist_memberships
         WHERE playlist_id = ?1 AND track_id = ?2",
        params![playlist_id.to_string(), track_id.to_string()],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
    .map_err(Into::into)
}

fn upsert_or_resurrect_membership_tx(
    conn: &Connection,
    playlist_id: Uuid,
    track_id: Uuid,
    device_id: Uuid,
    now: DateTime<Utc>,
) -> Result<(), CoreError> {
    let entity_id = format!("{playlist_id}:{track_id}");
    let (op, base_version) = match membership_catalog_row(conn, playlist_id, track_id)? {
        Some((v, true)) => (MutationOp::Resurrect, v),
        Some((v, false)) => (MutationOp::Upsert, v),
        None => (MutationOp::Upsert, 0),
    };
    let membership = PlaylistMembership {
        playlist_id,
        track_id,
        added_at: now,
        added_by: device_id,
        version: base_version,
        deleted_at: None,
        deleted_by: None,
    };

    if base_version > 0
        && playlist_catalog_version(conn, playlist_id)?.is_some_and(|v| v > 0)
        && track_catalog_version(conn, track_id)?.is_some_and(|v| v > 0)
    {
        upsert_local_membership(conn, &membership)?;
    }

    upsert_or_coalesce_outbox(
        conn,
        CatalogEntityType::PlaylistMembership,
        &entity_id,
        op,
        base_version,
        serde_json::to_value(&membership)?,
        now,
    )
}

fn tombstone_or_cancel_membership_tx(
    conn: &Connection,
    membership: &PlaylistMembership,
    device_id: Uuid,
    now: DateTime<Utc>,
) -> Result<(), CoreError> {
    let entity_id = format!("{}:{}", membership.playlist_id, membership.track_id);
    if let Some((base_version, _)) =
        membership_catalog_row(conn, membership.playlist_id, membership.track_id)?
        && base_version > 0
    {
        let mut tomb = membership.clone();
        tomb.deleted_at = Some(now);
        tomb.deleted_by = Some(device_id);
        tomb.version = base_version;
        upsert_local_membership(conn, &tomb)?;
        upsert_or_coalesce_outbox(
            conn,
            CatalogEntityType::PlaylistMembership,
            &entity_id,
            MutationOp::Tombstone,
            base_version,
            serde_json::to_value(&tomb)?,
            now,
        )?;
    } else {
        conn.execute(
            "DELETE FROM playlist_memberships
             WHERE playlist_id = ?1 AND track_id = ?2 AND version = 0",
            params![
                membership.playlist_id.to_string(),
                membership.track_id.to_string()
            ],
        )?;
        delete_outbox_entity(conn, CatalogEntityType::PlaylistMembership, &entity_id)?;
    }
    Ok(())
}

fn tombstone_or_cancel_track_tx(
    conn: &Connection,
    track: &Track,
    device_id: Uuid,
    now: DateTime<Utc>,
) -> Result<(), CoreError> {
    let entity_id = track.track_id.to_string();
    if let Some(base_version) = track_catalog_version(conn, track.track_id)?
        && base_version > 0
    {
        conn.execute(
            "UPDATE tracks
             SET deleted_at = ?2, deleted_by = ?3
             WHERE track_id = ?1",
            params![entity_id, now.to_rfc3339(), device_id.to_string()],
        )?;
        let mut tomb = track.clone();
        tomb.deleted_at = Some(now);
        tomb.deleted_by = Some(device_id);
        tomb.version = base_version;
        upsert_or_coalesce_outbox(
            conn,
            CatalogEntityType::Track,
            &entity_id,
            MutationOp::Tombstone,
            base_version,
            serde_json::to_value(&tomb)?,
            now,
        )?;
    } else {
        delete_outbox_entity(conn, CatalogEntityType::Track, &entity_id)?;
        conn.execute(
            "DELETE FROM sync_outbox
             WHERE entity_type = ?1 AND entity_id LIKE ?2",
            params![
                CatalogEntityType::TrackTag.as_str(),
                format!("{entity_id}:%")
            ],
        )?;
    }
    Ok(())
}

fn tombstone_or_cancel_playlist_tx(
    conn: &Connection,
    playlist: &Playlist,
    device_id: Uuid,
    now: DateTime<Utc>,
) -> Result<(), CoreError> {
    let entity_id = playlist.playlist_id.to_string();
    if let Some(base_version) = playlist_catalog_version(conn, playlist.playlist_id)?
        && base_version > 0
    {
        conn.execute(
            "UPDATE playlists
             SET deleted_at = ?2, deleted_by = ?3
             WHERE playlist_id = ?1",
            params![entity_id, now.to_rfc3339(), device_id.to_string()],
        )?;
        let mut tomb = playlist.clone();
        tomb.deleted_at = Some(now);
        tomb.deleted_by = Some(device_id);
        tomb.version = base_version;
        upsert_or_coalesce_outbox(
            conn,
            CatalogEntityType::Playlist,
            &entity_id,
            MutationOp::Tombstone,
            base_version,
            serde_json::to_value(&tomb)?,
            now,
        )?;
    } else {
        delete_outbox_entity(conn, CatalogEntityType::Playlist, &entity_id)?;
    }
    Ok(())
}

fn upsert_or_coalesce_outbox(
    conn: &Connection,
    entity_type: CatalogEntityType,
    entity_id: &str,
    op: MutationOp,
    base_version: i64,
    payload: serde_json::Value,
    now: DateTime<Utc>,
) -> Result<(), CoreError> {
    let existing_id: Option<i64> = conn
        .query_row(
            "SELECT outbox_id FROM sync_outbox
             WHERE entity_type = ?1 AND entity_id = ?2
             ORDER BY outbox_id DESC
             LIMIT 1",
            params![entity_type.as_str(), entity_id],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(outbox_id) = existing_id {
        conn.execute(
            "UPDATE sync_outbox
             SET op = ?2,
                 base_version = ?3,
                 payload_json = ?4,
                 created_at = ?5
             WHERE outbox_id = ?1",
            params![
                outbox_id,
                op.as_str(),
                base_version,
                serde_json::to_string(&payload)?,
                now.to_rfc3339(),
            ],
        )?;
        Ok(())
    } else {
        enqueue_outbox(conn, entity_type, entity_id, op, base_version, payload, now)
    }
}

fn delete_outbox_entity(
    conn: &Connection,
    entity_type: CatalogEntityType,
    entity_id: &str,
) -> Result<(), CoreError> {
    conn.execute(
        "DELETE FROM sync_outbox WHERE entity_type = ?1 AND entity_id = ?2",
        params![entity_type.as_str(), entity_id],
    )?;
    Ok(())
}
