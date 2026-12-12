use super::rename::finish_file_rename;
use super::tags::{
    SingleFileTagOutcome, apply_track_tags_to_single_file, materialize_track_tags_on_disk,
};
use super::trash::{finish_move_to_trash, restore_track_from_trash_if_needed};
use crate::domain::{LocalTrashEntry, PendingFsOp, PendingFsOpPayload};
use crate::error::CoreError;
use crate::fs_ops::{is_case_only_rename, rename_path_with_retry, retry_on_sharing_violation};
use crate::scanner::update_local_files_for_dir_rename;
use crate::sync::SyncDiskContext;
use chrono::Utc;
use std::fs;
use std::io;
use uuid::Uuid;

pub(in crate::sync) fn drain_pending_fs_ops(
    ctx: &mut SyncDiskContext<'_>,
) -> Result<usize, CoreError> {
    let ops = ctx.store.list_pending_fs_ops()?;
    let mut drained = 0usize;

    for op in ops {
        match op.payload.clone() {
            PendingFsOpPayload::RenameDir { from_name, to_name } => {
                if drain_rename_dir_op(ctx, op.op_id, &from_name, &to_name)? {
                    drained += 1;
                }
            }
            PendingFsOpPayload::RenameFile {
                from_relative_path,
                to_relative_path,
                track_id,
            } => {
                if drain_rename_file_op(
                    ctx,
                    op.op_id,
                    &from_relative_path,
                    &to_relative_path,
                    track_id,
                )? {
                    drained += 1;
                }
            }
            PendingFsOpPayload::WriteTags {
                relative_path,
                track_id,
            } => {
                if drain_write_tags_op(ctx, op.op_id, &relative_path, track_id)? {
                    drained += 1;
                }
            }
            PendingFsOpPayload::DeleteFile { relative_path } => {
                if drain_delete_file_op(ctx, op.op_id, &relative_path)? {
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

fn drain_rename_dir_op(
    ctx: &mut SyncDiskContext<'_>,
    op_id: i64,
    from_name: &str,
    to_name: &str,
) -> Result<bool, CoreError> {
    let from_path = ctx.library_root.join(from_name);
    let to_path = ctx.library_root.join(to_name);
    if !from_path.exists() && to_path.exists() && !is_case_only_rename(&from_path, &to_path) {
        ctx.store.remove_pending_fs_op(op_id)?;
        return Ok(true);
    }
    let (res, attempts) = rename_path_with_retry(ctx.fs_ops, &from_path, &to_path, true);
    match res {
        Ok(()) => {
            ctx.store
                .with_tx(|conn| update_local_files_for_dir_rename(conn, from_name, to_name))?;
            ctx.store.remove_pending_fs_op(op_id)?;
            Ok(true)
        }
        Err(err) if ctx.fs_ops.is_sharing_violation(&err) => {
            ctx.record_retry_deferred(
                op_id,
                attempts as i64,
                &err.to_string(),
                format!(
                    "Deferred playlist rename '{from_name}' -> '{to_name}' still locked ({err})"
                ),
            )?;
            Ok(false)
        }
        Err(err) => Err(err.into()),
    }
}

fn drain_rename_file_op(
    ctx: &mut SyncDiskContext<'_>,
    op_id: i64,
    from_relative_path: &str,
    to_relative_path: &str,
    track_id: Option<Uuid>,
) -> Result<bool, CoreError> {
    let from_path = ctx.library_root.join(from_relative_path);
    let to_path = ctx.library_root.join(to_relative_path);
    if !from_path.exists() && to_path.exists() && !is_case_only_rename(&from_path, &to_path) {
        ctx.store.remove_pending_fs_op(op_id)?;
        if let Some(tid) = track_id {
            materialize_track_tags_on_disk(ctx, tid)?;
        }
        return Ok(true);
    }
    let (res, attempts) = rename_path_with_retry(ctx.fs_ops, &from_path, &to_path, false);
    match res {
        Ok(()) => {
            let new_filename = to_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            ctx.store.with_tx(|conn| {
                finish_file_rename(
                    conn,
                    from_relative_path,
                    to_relative_path,
                    new_filename,
                    None,
                )
            })?;
            ctx.store.remove_pending_fs_op(op_id)?;
            if let Some(tid) = track_id {
                materialize_track_tags_on_disk(ctx, tid)?;
            }
            Ok(true)
        }
        Err(err) if ctx.fs_ops.is_sharing_violation(&err) => {
            ctx.record_retry_deferred(
                op_id,
                attempts as i64,
                &err.to_string(),
                format!(
                    "Deferred file rename '{from_relative_path}' -> '{to_relative_path}' still locked ({err})"
                ),
            )?;
            Ok(false)
        }
        Err(err) => Err(err.into()),
    }
}

pub(super) enum DeleteFileOutcome {
    Removed,
    Deferred { attempts: i64, error: String },
}

pub(super) fn delete_local_file_with_retry(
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
    op_id: i64,
    relative_path: &str,
) -> Result<bool, CoreError> {
    match delete_local_file_with_retry(ctx, relative_path)? {
        DeleteFileOutcome::Removed => {
            ctx.store.remove_pending_fs_op(op_id)?;
            Ok(true)
        }
        DeleteFileOutcome::Deferred { attempts, error } => {
            ctx.record_retry_deferred(
                op_id,
                attempts,
                &error,
                format!("Deferred file deletion '{relative_path}' still locked ({error})"),
            )?;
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
    if ctx
        .store
        .get_track(*track_id)?
        .is_some_and(|track| track.deleted_at.is_none())
    {
        ctx.store.remove_pending_fs_op(op.op_id)?;
        return Ok(true);
    }

    let from_abs = ctx.library_root.join(from_relative_path);
    let trash_abs = ctx.library_root.join(trash_relative_path);

    // If another playlist file for this Track already moved into .lomus/trash/,
    // delete this duplicate local file instead of overwriting the quarantined file.
    if ctx.store.get_local_trash_for_track(*track_id)?.is_some() {
        return match delete_local_file_with_retry(ctx, from_relative_path)? {
            DeleteFileOutcome::Removed => {
                ctx.store.remove_pending_fs_op(op.op_id)?;
                Ok(true)
            }
            DeleteFileOutcome::Deferred { attempts, error } => {
                ctx.record_retry_deferred(
                    op.op_id,
                    attempts,
                    &error,
                    format!(
                        "Deferred deletion for duplicate locked file '{from_relative_path}' still locked ({error})"
                    ),
                )?;
                Ok(false)
            }
        };
    }

    let entry = LocalTrashEntry {
        trash_id: 0,
        track_id: *track_id,
        codec: codec.clone(),
        stream_hash: stream_hash.clone(),
        original_relative_path: from_relative_path.clone(),
        trash_relative_path: trash_relative_path.clone(),
        byte_size: *byte_size,
        trashed_at: Utc::now(),
    };

    if !from_abs.exists() && trash_abs.exists() {
        finish_move_to_trash(ctx.store, Some(op.op_id), &entry)?;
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
            finish_move_to_trash(ctx.store, Some(op.op_id), &entry)?;
            Ok(true)
        }
        Err(err) if ctx.fs_ops.is_sharing_violation(&err) => {
            ctx.record_retry_deferred(
                op.op_id,
                attempts as i64,
                &err.to_string(),
                format!(
                    "Deferred move to trash '{from_relative_path}' -> '{trash_relative_path}' still locked ({err})"
                ),
            )?;
            Ok(false)
        }
        Err(err) => Err(err.into()),
    }
}

fn drain_write_tags_op(
    ctx: &mut SyncDiskContext<'_>,
    op_id: i64,
    rel_path: &str,
    track_id: Uuid,
) -> Result<bool, CoreError> {
    let target_path = ctx.library_root.join(rel_path);
    if !target_path.exists() {
        ctx.store.remove_pending_fs_op(op_id)?;
        return Ok(true);
    }

    let Some(track) = ctx.store.get_track(track_id)? else {
        ctx.store.remove_pending_fs_op(op_id)?;
        return Ok(true);
    };

    match apply_track_tags_to_single_file(ctx, rel_path, &track)? {
        SingleFileTagOutcome::Applied => {
            ctx.store.remove_pending_fs_op(op_id)?;
            Ok(true)
        }
        SingleFileTagOutcome::Deferred { attempts, error } => {
            ctx.record_retry_deferred(
                op_id,
                attempts,
                &error,
                format!("Deferred tag write for '{rel_path}' still locked ({error})"),
            )?;
            Ok(false)
        }
    }
}
