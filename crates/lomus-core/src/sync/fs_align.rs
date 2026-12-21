use super::SyncDiskContext;
use super::reconcile::find_track_in_catalog_or_outbox;
use crate::audio::{
    EMBEDDED_TAG_FIELDS, EmbeddedTags, inspect_audio_file, write_tags_to_temp_and_verify_with_fs,
};
use crate::domain::{
    CatalogEntityType, LocalFileRecord, LocalTrashEntry, MutationOp, PendingFsOp,
    PendingFsOpPayload, Playlist, Track, TrackTag,
};
use crate::error::CoreError;
use crate::fs_ops::{
    can_rename_target, is_case_only_rename, rename_path_with_retry, retry_on_sharing_violation,
};
use crate::scanner::update_local_files_for_dir_rename;
use crate::store::{LocalStore, enqueue_pending_fs_op_tx, remove_local_trash_tx};
use chrono::Utc;
use rusqlite::{OptionalExtension, params};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io;
use std::path::Path;
use std::time::UNIX_EPOCH;
use uuid::Uuid;

enum SingleFileTagOutcome {
    Applied,
    Deferred { attempts: i64, error: String },
}

pub(super) fn drain_pending_fs_ops(ctx: &mut SyncDiskContext<'_>) -> Result<usize, CoreError> {
    let ops = ctx.store.list_pending_fs_ops()?;
    let mut drained = 0usize;

    for op in ops {
        match op.payload.clone() {
            PendingFsOpPayload::RenameDir { from_name, to_name } => {
                let from_path = ctx.library_root.join(&from_name);
                let to_path = ctx.library_root.join(&to_name);
                if !from_path.exists()
                    && to_path.exists()
                    && !is_case_only_rename(&from_path, &to_path)
                {
                    ctx.store.remove_pending_fs_op(op.op_id)?;
                    drained += 1;
                    continue;
                }
                let (res, attempts) =
                    rename_path_with_retry(ctx.fs_ops, &from_path, &to_path, true);
                match res {
                    Ok(()) => {
                        ctx.store.with_tx(|conn| {
                            update_local_files_for_dir_rename(conn, &from_name, &to_name)
                        })?;
                        ctx.store.remove_pending_fs_op(op.op_id)?;
                        drained += 1;
                    }
                    Err(err) if ctx.fs_ops.is_sharing_violation(&err) => {
                        ctx.store.record_pending_fs_op_error(
                            op.op_id,
                            attempts as i64,
                            &err.to_string(),
                        )?;
                        ctx.deferred_count += 1;
                        ctx.warnings.push(format!(
                            "Deferred playlist rename '{}' -> '{}' still locked ({err})",
                            from_name, to_name
                        ));
                    }
                    Err(err) => return Err(err.into()),
                }
            }
            PendingFsOpPayload::RenameFile {
                from_relative_path,
                to_relative_path,
                track_id,
            } => {
                let from_path = ctx.library_root.join(&from_relative_path);
                let to_path = ctx.library_root.join(&to_relative_path);
                if !from_path.exists()
                    && to_path.exists()
                    && !is_case_only_rename(&from_path, &to_path)
                {
                    ctx.store.remove_pending_fs_op(op.op_id)?;
                    drained += 1;
                    if let Some(tid) = track_id {
                        materialize_track_tags_on_disk(ctx, tid)?;
                    }
                    continue;
                }
                let (res, attempts) =
                    rename_path_with_retry(ctx.fs_ops, &from_path, &to_path, false);
                match res {
                    Ok(()) => {
                        let new_filename = to_path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or_default()
                            .to_string();
                        ctx.store.with_tx(|conn| {
                            conn.execute(
                                "UPDATE local_files
                                 SET relative_path = ?2, filename = ?3
                                 WHERE relative_path = ?1",
                                params![from_relative_path, to_relative_path, new_filename],
                            )?;
                            Ok(())
                        })?;
                        ctx.store.remove_pending_fs_op(op.op_id)?;
                        drained += 1;
                        if let Some(tid) = track_id {
                            materialize_track_tags_on_disk(ctx, tid)?;
                        }
                    }
                    Err(err) if ctx.fs_ops.is_sharing_violation(&err) => {
                        ctx.store.record_pending_fs_op_error(
                            op.op_id,
                            attempts as i64,
                            &err.to_string(),
                        )?;
                        ctx.deferred_count += 1;
                        ctx.warnings.push(format!(
                            "Deferred file rename '{}' -> '{}' still locked ({err})",
                            from_relative_path, to_relative_path
                        ));
                    }
                    Err(err) => return Err(err.into()),
                }
            }
            PendingFsOpPayload::WriteTags {
                relative_path,
                track_id,
            } => {
                if drain_write_tags_op(ctx, &op, &relative_path, track_id)? {
                    drained += 1;
                }
            }
            PendingFsOpPayload::DeleteFile { relative_path } => {
                if drain_delete_file_op(ctx, &op, &relative_path)? {
                    drained += 1;
                }
            }
            PendingFsOpPayload::MoveToTrash { .. } => {
                if drain_move_to_trash_op(ctx, &op)? {
                    drained += 1;
                }
            }
        }
    }

    // Retry any trashed Track whose resurrection restore was deferred due to a file lock.
    for trash_entry in ctx.store.list_local_trash()? {
        if restore_track_from_trash_if_needed(ctx, trash_entry.track_id)? {
            drained += 1;
        }
    }

    Ok(drained)
}

enum DeleteFileOutcome {
    Removed,
    Deferred { attempts: i64, error: String },
}

fn delete_local_file_with_retry(
    ctx: &SyncDiskContext<'_>,
    relative_path: &str,
) -> Result<DeleteFileOutcome, CoreError> {
    let abs_path = ctx.library_root.join(relative_path);
    if !abs_path.exists() {
        ctx.store.remove_local_file_entry(relative_path)?;
        return Ok(DeleteFileOutcome::Removed);
    }

    let (res, attempts) =
        retry_on_sharing_violation(ctx.fs_ops, || ctx.fs_ops.remove_file(&abs_path));
    match res {
        Ok(()) => {
            ctx.store.remove_local_file_entry(relative_path)?;
            Ok(DeleteFileOutcome::Removed)
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            ctx.store.remove_local_file_entry(relative_path)?;
            Ok(DeleteFileOutcome::Removed)
        }
        Err(err) if ctx.fs_ops.is_sharing_violation(&err) => Ok(DeleteFileOutcome::Deferred {
            attempts: attempts as i64,
            error: err.to_string(),
        }),
        Err(err) => Err(err.into()),
    }
}

fn drain_delete_file_op(
    ctx: &mut SyncDiskContext<'_>,
    op: &PendingFsOp,
    relative_path: &str,
) -> Result<bool, CoreError> {
    match delete_local_file_with_retry(ctx, relative_path)? {
        DeleteFileOutcome::Removed => {
            ctx.store.remove_pending_fs_op(op.op_id)?;
            Ok(true)
        }
        DeleteFileOutcome::Deferred { attempts, error } => {
            ctx.store
                .record_pending_fs_op_error(op.op_id, attempts, &error)?;
            ctx.deferred_count += 1;
            ctx.warnings.push(format!(
                "Deferred file deletion '{relative_path}' still locked ({error})"
            ));
            Ok(false)
        }
    }
}

fn drain_move_to_trash_op(
    ctx: &mut SyncDiskContext<'_>,
    op: &PendingFsOp,
) -> Result<bool, CoreError> {
    let PendingFsOpPayload::MoveToTrash {
        from_relative_path,
        trash_relative_path,
        track_id,
        codec,
        stream_hash,
        byte_size,
    } = &op.payload
    else {
        return Ok(false);
    };

    // If the Track was resurrected while locked, cancel the stale trash move.
    if let Some(track) = ctx
        .store
        .list_tracks()?
        .into_iter()
        .find(|t| t.track_id == *track_id)
        && track.deleted_at.is_none()
    {
        ctx.store.remove_pending_fs_op(op.op_id)?;
        return Ok(true);
    }

    let from_abs = ctx.library_root.join(from_relative_path);
    let trash_abs = ctx.library_root.join(trash_relative_path);

    // If another playlist copy of this Track already succeeded moving into .lomus/trash/,
    // delete this secondary copy instead of overwriting the quarantined file.
    if ctx.store.get_local_trash_for_track(*track_id)?.is_some() {
        return match delete_local_file_with_retry(ctx, from_relative_path)? {
            DeleteFileOutcome::Removed => {
                ctx.store.remove_pending_fs_op(op.op_id)?;
                Ok(true)
            }
            DeleteFileOutcome::Deferred { attempts, error } => {
                ctx.store
                    .record_pending_fs_op_error(op.op_id, attempts, &error)?;
                ctx.deferred_count += 1;
                ctx.warnings.push(format!(
                    "Deferred deletion for duplicate locked file '{}' still locked ({error})",
                    from_relative_path
                ));
                Ok(false)
            }
        };
    }

    if !from_abs.exists() && trash_abs.exists() {
        ctx.store.record_local_trash(&LocalTrashEntry {
            trash_id: 0,
            track_id: *track_id,
            codec: codec.clone(),
            stream_hash: stream_hash.clone(),
            original_relative_path: from_relative_path.clone(),
            trash_relative_path: trash_relative_path.clone(),
            byte_size: *byte_size,
            trashed_at: Utc::now(),
        })?;
        ctx.store.remove_local_file_entry(from_relative_path)?;
        ctx.store.remove_pending_fs_op(op.op_id)?;
        return Ok(true);
    }
    if !from_abs.exists() {
        ctx.store.remove_local_file_entry(from_relative_path)?;
        ctx.store.remove_pending_fs_op(op.op_id)?;
        return Ok(true);
    }

    if let Some(parent) = trash_abs.parent() {
        fs::create_dir_all(parent)?;
    }

    let (res, attempts) = rename_path_with_retry(ctx.fs_ops, &from_abs, &trash_abs, false);
    match res {
        Ok(()) => {
            ctx.store.record_local_trash(&LocalTrashEntry {
                trash_id: 0,
                track_id: *track_id,
                codec: codec.clone(),
                stream_hash: stream_hash.clone(),
                original_relative_path: from_relative_path.clone(),
                trash_relative_path: trash_relative_path.clone(),
                byte_size: *byte_size,
                trashed_at: Utc::now(),
            })?;
            ctx.store.remove_local_file_entry(from_relative_path)?;
            ctx.store.remove_pending_fs_op(op.op_id)?;
            Ok(true)
        }
        Err(err) if ctx.fs_ops.is_sharing_violation(&err) => {
            ctx.store
                .record_pending_fs_op_error(op.op_id, attempts as i64, &err.to_string())?;
            ctx.deferred_count += 1;
            ctx.warnings.push(format!(
                "Deferred move to trash '{}' -> '{}' still locked ({err})",
                from_relative_path, trash_relative_path
            ));
            Ok(false)
        }
        Err(err) => Err(err.into()),
    }
}

fn drain_write_tags_op(
    ctx: &mut SyncDiskContext<'_>,
    op: &PendingFsOp,
    rel_path: &str,
    track_id: Uuid,
) -> Result<bool, CoreError> {
    let target_path = ctx.library_root.join(rel_path);
    if !target_path.exists() {
        ctx.store.remove_pending_fs_op(op.op_id)?;
        return Ok(true);
    }

    let Some(track) = ctx
        .store
        .list_tracks()?
        .into_iter()
        .find(|t| t.track_id == track_id)
    else {
        ctx.store.remove_pending_fs_op(op.op_id)?;
        return Ok(true);
    };

    match apply_track_tags_to_single_file(ctx, rel_path, &track)? {
        SingleFileTagOutcome::Applied => {
            ctx.store.remove_pending_fs_op(op.op_id)?;
            Ok(true)
        }
        SingleFileTagOutcome::Deferred { attempts, error } => {
            ctx.store
                .record_pending_fs_op_error(op.op_id, attempts, &error)?;
            ctx.deferred_count += 1;
            ctx.warnings.push(format!(
                "Deferred tag write for '{}' still locked ({error})",
                rel_path
            ));
            Ok(false)
        }
    }
}

fn apply_track_tags_to_single_file(
    ctx: &SyncDiskContext<'_>,
    rel_path: &str,
    track: &Track,
) -> Result<SingleFileTagOutcome, CoreError> {
    let target_path = ctx.library_root.join(rel_path);
    let desired_tags = build_desired_embedded_tags(ctx.store, track.track_id, &target_path)?;
    let desired_digest = desired_tags.digest();

    let tmp_path = match write_tags_to_temp_and_verify_with_fs(
        ctx.library_root,
        &target_path,
        &track.codec,
        &track.stream_hash,
        &desired_tags,
        ctx.fs_ops,
    ) {
        Ok(p) => p,
        Err(CoreError::Io(err)) if ctx.fs_ops.is_sharing_violation(&err) => {
            return Ok(SingleFileTagOutcome::Deferred {
                attempts: (ctx.fs_ops.retry_delays().len() + 1) as i64,
                error: err.to_string(),
            });
        }
        Err(err) => return Err(err),
    };

    let (res, attempts) = retry_on_sharing_violation(ctx.fs_ops, || {
        ctx.fs_ops.rename_file(&tmp_path, &target_path)
    });
    match res {
        Ok(()) => {
            update_local_file_stat_and_digest(ctx.store, rel_path, &target_path, &desired_digest)?;
            Ok(SingleFileTagOutcome::Applied)
        }
        Err(err) if ctx.fs_ops.is_sharing_violation(&err) => {
            let _ = fs::remove_file(&tmp_path);
            Ok(SingleFileTagOutcome::Deferred {
                attempts: attempts as i64,
                error: err.to_string(),
            })
        }
        Err(err) => {
            let _ = fs::remove_file(&tmp_path);
            Err(err.into())
        }
    }
}

pub(super) fn align_local_playlist_dir(
    ctx: &mut SyncDiskContext<'_>,
    playlist: &Playlist,
) -> Result<(), CoreError> {
    let pending_outbox_collides = ctx.store.pending_outbox()?.into_iter().any(|item| {
        item.entity_type == CatalogEntityType::Playlist
            && serde_json::from_value::<Playlist>(item.payload)
                .ok()
                .is_some_and(|p| {
                    p.playlist_id != playlist.playlist_id
                        && p.name.to_lowercase() == playlist.name.to_lowercase()
                })
    });
    if pending_outbox_collides {
        return Ok(());
    }

    let member_track_ids: HashSet<Uuid> = ctx
        .store
        .list_playlist_memberships()?
        .into_iter()
        .filter(|m| m.playlist_id == playlist.playlist_id && m.deleted_at.is_none())
        .map(|m| m.track_id)
        .collect();

    let playlist_name_ci = playlist.name.to_lowercase();
    let old_names: HashSet<String> = ctx
        .store
        .list_local_files()?
        .into_iter()
        .filter(|lf| {
            lf.playlist_name.to_lowercase() == playlist_name_ci
                && lf.playlist_name != playlist.name
                && lf
                    .track_id
                    .is_some_and(|tid| member_track_ids.contains(&tid))
        })
        .map(|lf| lf.playlist_name)
        .collect();

    for old_name in old_names {
        let from_path = ctx.library_root.join(&old_name);
        let to_path = ctx.library_root.join(&playlist.name);
        if !can_rename_target(&from_path, &to_path) {
            continue;
        }
        let (res, attempts) = rename_path_with_retry(ctx.fs_ops, &from_path, &to_path, true);
        match res {
            Ok(()) => {
                ctx.store.with_tx(|conn| {
                    update_local_files_for_dir_rename(conn, &old_name, &playlist.name)
                })?;
            }
            Err(err) if ctx.fs_ops.is_sharing_violation(&err) => {
                ctx.store.enqueue_pending_fs_op(
                    &PendingFsOpPayload::RenameDir {
                        from_name: old_name.clone(),
                        to_name: playlist.name.clone(),
                    },
                    attempts as i64,
                    &err.to_string(),
                )?;
                ctx.deferred_count += 1;
                ctx.warnings.push(format!(
                    "Deferred playlist rename '{}' -> '{}' ({err})",
                    old_name, playlist.name
                ));
            }
            Err(err) => return Err(err.into()),
        }
    }
    Ok(())
}

pub(super) fn align_local_track_filenames(
    ctx: &mut SyncDiskContext<'_>,
    track_id: Uuid,
) -> Result<(), CoreError> {
    let Some(track) = find_track_in_catalog_or_outbox(ctx.store, track_id)? else {
        return Ok(());
    };

    let matching_files: Vec<_> = ctx
        .store
        .list_local_files()?
        .into_iter()
        .filter(|lf| {
            lf.codec == track.codec
                && lf.stream_hash == track.stream_hash
                && lf.filename != track.canonical_filename
        })
        .collect();

    if matching_files.is_empty() {
        return Ok(());
    }

    struct CompletedRename {
        from_rel: String,
        to_rel: String,
        from_path: std::path::PathBuf,
        to_path: std::path::PathBuf,
    }
    struct DeferredRename {
        from_rel: String,
        to_rel: String,
        attempts: i64,
        error: String,
    }

    let mut completed = Vec::new();
    let mut deferred = Vec::new();

    for lf in matching_files {
        let from_path = ctx.library_root.join(&lf.relative_path);
        let to_rel = format!("{}/{}", lf.playlist_name, track.canonical_filename);
        let to_path = ctx.library_root.join(&to_rel);
        if !can_rename_target(&from_path, &to_path) {
            continue;
        }
        let (res, attempts) = rename_path_with_retry(ctx.fs_ops, &from_path, &to_path, false);
        match res {
            Ok(()) => completed.push(CompletedRename {
                from_rel: lf.relative_path,
                to_rel,
                from_path,
                to_path,
            }),
            Err(err) if ctx.fs_ops.is_sharing_violation(&err) => deferred.push(DeferredRename {
                from_rel: lf.relative_path,
                to_rel,
                attempts: attempts as i64,
                error: err.to_string(),
            }),
            Err(err) => {
                // Roll back already-renamed Playlist copies on unexpected hard I/O error.
                for item in completed.into_iter().rev() {
                    let _ =
                        rename_path_with_retry(ctx.fs_ops, &item.to_path, &item.from_path, false);
                }
                return Err(err.into());
            }
        }
    }

    if !completed.is_empty() || !deferred.is_empty() {
        ctx.store.with_tx(|conn| {
            let track_in_catalog: bool = conn
                .query_row(
                    "SELECT 1 FROM tracks WHERE track_id = ?1",
                    params![track_id.to_string()],
                    |_| Ok(true),
                )
                .optional()?
                .unwrap_or(false);
            for item in &completed {
                if track_in_catalog {
                    conn.execute(
                        "UPDATE local_files
                         SET relative_path = ?2, filename = ?3, track_id = ?4
                         WHERE relative_path = ?1",
                        params![
                            item.from_rel,
                            item.to_rel,
                            track.canonical_filename,
                            track_id.to_string()
                        ],
                    )?;
                } else {
                    conn.execute(
                        "UPDATE local_files
                         SET relative_path = ?2, filename = ?3
                         WHERE relative_path = ?1",
                        params![item.from_rel, item.to_rel, track.canonical_filename],
                    )?;
                }
            }
            for item in &deferred {
                enqueue_pending_fs_op_tx(
                    conn,
                    &PendingFsOpPayload::RenameFile {
                        from_relative_path: item.from_rel.clone(),
                        to_relative_path: item.to_rel.clone(),
                        track_id: Some(track_id),
                    },
                    item.attempts,
                    &item.error,
                    &Utc::now().to_rfc3339(),
                )?;
            }
            Ok(())
        })?;
        for item in deferred {
            ctx.deferred_count += 1;
            ctx.warnings.push(format!(
                "Deferred filename sync '{}' -> '{}' ({})",
                item.from_rel, item.to_rel, item.error
            ));
        }
    }
    Ok(())
}

pub(crate) fn materialize_track_tags_on_disk(
    ctx: &mut SyncDiskContext<'_>,
    track_id: Uuid,
) -> Result<(), CoreError> {
    let Some(track) = find_track_in_catalog_or_outbox(ctx.store, track_id)? else {
        return Ok(());
    };

    let locked_paths: HashSet<String> = ctx
        .store
        .list_pending_fs_ops()?
        .into_iter()
        .filter_map(|op| match op.payload {
            PendingFsOpPayload::WriteTags { relative_path, .. }
            | PendingFsOpPayload::DeleteFile { relative_path, .. } => Some(relative_path),
            PendingFsOpPayload::RenameFile {
                from_relative_path, ..
            }
            | PendingFsOpPayload::MoveToTrash {
                from_relative_path, ..
            } => Some(from_relative_path),
            PendingFsOpPayload::RenameDir { .. } => None,
        })
        .collect();

    let local_copies: Vec<_> = ctx
        .store
        .list_local_files()?
        .into_iter()
        .filter(|lf| lf.codec == track.codec && lf.stream_hash == track.stream_hash)
        .collect();

    for lf in local_copies {
        if locked_paths.contains(&lf.relative_path) {
            continue;
        }
        let target_path = ctx.library_root.join(&lf.relative_path);
        if !target_path.exists() {
            continue;
        }

        let desired_tags = build_desired_embedded_tags(ctx.store, track_id, &target_path)?;
        if lf.last_tags_digest == desired_tags.digest() {
            continue;
        }

        if let SingleFileTagOutcome::Deferred { attempts, error } =
            apply_track_tags_to_single_file(ctx, &lf.relative_path, &track)?
        {
            ctx.store.enqueue_pending_fs_op(
                &PendingFsOpPayload::WriteTags {
                    relative_path: lf.relative_path.clone(),
                    track_id,
                },
                attempts,
                &error,
            )?;
            ctx.deferred_count += 1;
            ctx.warnings.push(format!(
                "Deferred tag write for locked file '{}' ({error})",
                lf.relative_path
            ));
        }
    }

    Ok(())
}

fn build_desired_embedded_tags(
    store: &LocalStore,
    track_id: Uuid,
    existing_file_path: &Path,
) -> Result<EmbeddedTags, CoreError> {
    let tags = store.effective_track_tags(track_id)?;
    let mut map: BTreeMap<String, Option<String>> = BTreeMap::new();
    for t in tags {
        if EMBEDDED_TAG_FIELDS.contains(&t.field_name.as_str()) {
            map.insert(t.field_name, t.field_value);
        }
    }
    for item in store.pending_outbox()? {
        if item.entity_type == CatalogEntityType::TrackTag
            && item.op == MutationOp::Upsert
            && let Ok(tag) = serde_json::from_value::<TrackTag>(item.payload)
            && tag.track_id == track_id
            && EMBEDDED_TAG_FIELDS.contains(&tag.field_name.as_str())
        {
            map.insert(tag.field_name, tag.field_value);
        }
    }

    let cover_art = match map.get("cover_art_hash").and_then(|v| v.as_deref()) {
        Some(art_hash) => {
            if let Some(cached) = store.load_cached_cover_art(art_hash)? {
                Some(cached)
            } else if let Some(embedded) =
                crate::audio::extract_embedded_cover_art(existing_file_path, art_hash)
                    .ok()
                    .flatten()
            {
                Some(embedded)
            } else if let Some(library_root) = store.get_library_root()?
                && let Some(from_other_local_file) =
                    store.load_local_cover_art(&library_root, art_hash)?
            {
                Some(from_other_local_file)
            } else {
                // Preserve any existing embedded cover art on disk until Phase 5 downloads the new art bytes.
                inspect_audio_file(existing_file_path)
                    .ok()
                    .and_then(|insp| insp.tags.cover_art)
            }
        }
        None => None,
    };

    Ok(EmbeddedTags::from_field_map(&map, cover_art))
}

fn update_local_file_stat_and_digest(
    store: &LocalStore,
    relative_path: &str,
    path: &Path,
    tags_digest: &str,
) -> Result<(), CoreError> {
    let meta = fs::metadata(path)?;
    let file_size = meta.len() as i64;
    let mtime_ns = meta
        .modified()?
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0);
    store.with_tx(|conn| {
        conn.execute(
            "UPDATE local_files
             SET file_size = ?2, mtime_ns = ?3, last_tags_digest = ?4
             WHERE relative_path = ?1",
            params![relative_path, file_size, mtime_ns, tags_digest],
        )?;
        Ok(())
    })
}

pub(super) fn move_or_defer_file_to_trash(
    ctx: &mut SyncDiskContext<'_>,
    track: &Track,
    relative_path: &str,
    filename: &str,
    byte_size: i64,
) -> Result<bool, CoreError> {
    let abs_path = ctx.library_root.join(relative_path);
    if !abs_path.exists() {
        ctx.store.remove_local_file_entry(relative_path)?;
        return Ok(false);
    }

    let trash_rel = format!(".lomus/trash/{}_{}", track.track_id, filename);
    let trash_abs = ctx.library_root.join(&trash_rel);
    if let Some(parent) = trash_abs.parent() {
        fs::create_dir_all(parent)?;
    }
    let (res, attempts) = rename_path_with_retry(ctx.fs_ops, &abs_path, &trash_abs, false);
    match res {
        Ok(()) => {
            ctx.store.record_local_trash(&LocalTrashEntry {
                trash_id: 0,
                track_id: track.track_id,
                codec: track.codec.clone(),
                stream_hash: track.stream_hash.clone(),
                original_relative_path: relative_path.to_string(),
                trash_relative_path: trash_rel,
                byte_size,
                trashed_at: Utc::now(),
            })?;
            ctx.store.remove_local_file_entry(relative_path)?;
            Ok(true)
        }
        Err(err) if ctx.fs_ops.is_sharing_violation(&err) => {
            ctx.store.enqueue_pending_fs_op(
                &PendingFsOpPayload::MoveToTrash {
                    from_relative_path: relative_path.to_string(),
                    trash_relative_path: trash_rel,
                    track_id: track.track_id,
                    codec: track.codec.clone(),
                    stream_hash: track.stream_hash.clone(),
                    byte_size,
                },
                attempts as i64,
                &err.to_string(),
            )?;
            ctx.deferred_count += 1;
            ctx.warnings.push(format!(
                "Deferred move to trash for locked file '{relative_path}': {err}"
            ));
            Ok(false)
        }
        Err(err) => Err(err.into()),
    }
}

pub(super) fn trash_or_delete_track_files(
    ctx: &mut SyncDiskContext<'_>,
    track: &Track,
) -> Result<(), CoreError> {
    let local_files: Vec<LocalFileRecord> = ctx
        .store
        .list_local_files()?
        .into_iter()
        .filter(|lf| {
            lf.track_id == Some(track.track_id)
                || (lf.codec == track.codec && lf.stream_hash == track.stream_hash)
        })
        .collect();

    if local_files.is_empty() {
        return Ok(());
    }

    let mut moved_to_trash = ctx
        .store
        .get_local_trash_for_track(track.track_id)?
        .is_some();

    for lf in local_files {
        if !moved_to_trash {
            if move_or_defer_file_to_trash(
                ctx,
                track,
                &lf.relative_path,
                &lf.filename,
                lf.file_size,
            )? {
                moved_to_trash = true;
            }
        } else {
            remove_or_defer_local_file(ctx, &lf.relative_path)?;
        }
    }

    Ok(())
}

pub(super) fn delete_membership_local_file(
    ctx: &mut SyncDiskContext<'_>,
    playlist_id: Uuid,
    track_id: Uuid,
) -> Result<(), CoreError> {
    let Some(playlist) = ctx
        .store
        .list_playlists()?
        .into_iter()
        .find(|p| p.playlist_id == playlist_id)
    else {
        return Ok(());
    };
    let Some(track) = ctx
        .store
        .list_tracks()?
        .into_iter()
        .find(|t| t.track_id == track_id)
    else {
        return Ok(());
    };

    if track.deleted_at.is_some() {
        return trash_or_delete_track_files(ctx, &track);
    }

    delete_membership_local_file_with(ctx, &playlist.name, &track)
}

pub(super) fn delete_membership_local_file_with(
    ctx: &mut SyncDiskContext<'_>,
    playlist_name: &str,
    track: &Track,
) -> Result<(), CoreError> {
    let playlist_name_ci = playlist_name.to_lowercase();
    let membership_files: Vec<LocalFileRecord> = ctx
        .store
        .list_local_files()?
        .into_iter()
        .filter(|lf| {
            lf.playlist_name.to_lowercase() == playlist_name_ci
                && (lf.track_id == Some(track.track_id)
                    || (lf.codec == track.codec && lf.stream_hash == track.stream_hash))
        })
        .collect();

    for lf in membership_files {
        remove_or_defer_local_file(ctx, &lf.relative_path)?;
    }

    Ok(())
}

pub(super) fn remove_or_defer_local_file(
    ctx: &mut SyncDiskContext<'_>,
    relative_path: &str,
) -> Result<(), CoreError> {
    if let DeleteFileOutcome::Deferred { attempts, error } =
        delete_local_file_with_retry(ctx, relative_path)?
    {
        ctx.store.enqueue_pending_fs_op(
            &PendingFsOpPayload::DeleteFile {
                relative_path: relative_path.to_string(),
            },
            attempts,
            &error,
        )?;
        ctx.deferred_count += 1;
        ctx.warnings.push(format!(
            "Deferred deletion for locked file '{relative_path}': {error}"
        ));
    }
    Ok(())
}

/// Restores a resurrected **Track** from `<Library Root>/.lomus/trash/` into a live **Playlist**.
pub(super) fn restore_track_from_trash_if_needed(
    ctx: &mut SyncDiskContext<'_>,
    track_id: Uuid,
) -> Result<bool, CoreError> {
    let Some(trash_entry) = ctx.store.get_local_trash_for_track(track_id)? else {
        return Ok(false);
    };
    let Some(track) = ctx
        .store
        .list_tracks()?
        .into_iter()
        .find(|t| t.track_id == track_id && t.deleted_at.is_none())
    else {
        return Ok(false);
    };

    let playlists: std::collections::HashMap<Uuid, Playlist> = ctx
        .store
        .list_playlists()?
        .into_iter()
        .filter(|p| p.deleted_at.is_none())
        .map(|p| (p.playlist_id, p))
        .collect();
    let live_playlists: Vec<&Playlist> = ctx
        .store
        .list_playlist_memberships()?
        .into_iter()
        .filter(|m| m.track_id == track_id && m.deleted_at.is_none())
        .filter_map(|m| playlists.get(&m.playlist_id))
        .collect();

    let original_playlist = trash_entry
        .original_relative_path
        .split('/')
        .next()
        .unwrap_or("");
    let original_playlist_ci = original_playlist.to_lowercase();
    let Some(target_playlist) = live_playlists
        .iter()
        .copied()
        .find(|p| p.name.to_lowercase() == original_playlist_ci)
        .or_else(|| live_playlists.first().copied())
    else {
        return Ok(false);
    };

    let trash_abs = ctx.library_root.join(&trash_entry.trash_relative_path);
    if !trash_abs.exists() {
        ctx.store.remove_local_trash_for_track(track_id)?;
        return Ok(false);
    }

    let dest_rel = format!("{}/{}", target_playlist.name, track.canonical_filename);
    let dest_abs = ctx.library_root.join(&dest_rel);
    if let Some(parent) = dest_abs.parent() {
        fs::create_dir_all(parent)?;
    }

    if dest_abs.exists() {
        let same_stream = inspect_audio_file(&dest_abs)
            .is_ok_and(|info| info.codec == track.codec && info.stream_hash == track.stream_hash);
        if !same_stream {
            ctx.deferred_count += 1;
            ctx.warnings.push(format!(
                "Deferred restore from trash '{}': destination '{}' already exists with different content",
                trash_entry.trash_relative_path, dest_rel
            ));
            return Ok(false);
        }
        let (rm_res, _) =
            retry_on_sharing_violation(ctx.fs_ops, || ctx.fs_ops.remove_file(&trash_abs));
        match rm_res {
            Ok(()) => {}
            Err(err) if ctx.fs_ops.is_sharing_violation(&err) => {
                ctx.deferred_count += 1;
                ctx.warnings.push(format!(
                    "Deferred cleanup of redundant trash '{}' -> '{}': {err}",
                    trash_entry.trash_relative_path, dest_rel
                ));
                return Ok(false);
            }
            Err(err) => return Err(err.into()),
        }
    } else {
        let (res, _) = rename_path_with_retry(ctx.fs_ops, &trash_abs, &dest_abs, false);
        match res {
            Ok(()) => {}
            Err(err) if ctx.fs_ops.is_sharing_violation(&err) => {
                ctx.deferred_count += 1;
                ctx.warnings.push(format!(
                    "Deferred restore from trash '{}' -> '{}': {err}",
                    trash_entry.trash_relative_path, dest_rel
                ));
                return Ok(false);
            }
            Err(err) => return Err(err.into()),
        }
    }

    let meta = fs::metadata(&dest_abs)?;
    let file_size = meta.len() as i64;
    let mtime_ns = meta
        .modified()?
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0);
    let tags_digest = inspect_audio_file(&dest_abs)
        .map(|info| info.tags.digest())
        .unwrap_or_default();

    ctx.store.with_tx(|conn| {
        let scan_id: i64 = conn
            .query_row(
                "SELECT value FROM local_state WHERE key = 'scan_counter'",
                [],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0);
        conn.execute(
            "INSERT INTO local_files (
                relative_path, playlist_name, filename, file_size, mtime_ns,
                codec, stream_hash, track_id, last_tags_digest, last_seen_scan_id
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(relative_path) DO UPDATE SET
                playlist_name = excluded.playlist_name,
                filename = excluded.filename,
                file_size = excluded.file_size,
                mtime_ns = excluded.mtime_ns,
                codec = excluded.codec,
                stream_hash = excluded.stream_hash,
                track_id = excluded.track_id,
                last_tags_digest = excluded.last_tags_digest,
                last_seen_scan_id = excluded.last_seen_scan_id",
            params![
                dest_rel,
                target_playlist.name,
                track.canonical_filename,
                file_size,
                mtime_ns,
                track.codec,
                track.stream_hash,
                track.track_id.to_string(),
                tags_digest,
                scan_id,
            ],
        )?;
        remove_local_trash_tx(conn, track_id)?;
        Ok(())
    })?;
    Ok(true)
}
