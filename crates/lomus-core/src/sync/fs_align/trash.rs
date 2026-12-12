use super::pending_ops::{DeleteFileOutcome, delete_local_file_with_retry};
use crate::audio::inspect_audio_file;
use crate::domain::{LocalFileRecord, LocalTrashEntry, PendingFsOpPayload, Playlist, Track};
use crate::error::CoreError;
use crate::fs_ops::{read_file_stat, rename_path_with_retry, retry_on_sharing_violation};
use crate::store::{LocalStore, remove_local_trash_tx, upsert_local_file_tx};
use crate::sync::SyncDiskContext;
use chrono::Utc;
use rusqlite::OptionalExtension;
use std::collections::HashMap;
use std::fs;
use uuid::Uuid;

pub(super) fn finish_move_to_trash(
    store: &LocalStore,
    pending_op_id: Option<i64>,
    entry: &LocalTrashEntry,
) -> Result<(), CoreError> {
    store.record_local_trash(entry)?;
    store.remove_local_file_entry(&entry.original_relative_path)?;
    if let Some(op_id) = pending_op_id {
        store.remove_pending_fs_op(op_id)?;
    }
    Ok(())
}

pub(in crate::sync) fn trash_or_delete_track_files(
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
        let abs_path = ctx.library_root.join(&lf.relative_path);
        if !abs_path.exists() {
            ctx.store.remove_local_file_entry(&lf.relative_path)?;
            continue;
        }

        if !moved_to_trash {
            let trash_rel = format!(".lomus/trash/{}_{}", track.track_id, lf.filename);
            let trash_abs = ctx.library_root.join(&trash_rel);
            if let Some(parent) = trash_abs.parent() {
                fs::create_dir_all(parent)?;
            }
            let (res, attempts) = rename_path_with_retry(ctx.fs_ops, &abs_path, &trash_abs, false);
            match res {
                Ok(()) => {
                    finish_move_to_trash(
                        ctx.store,
                        None,
                        &LocalTrashEntry {
                            trash_id: 0,
                            track_id: track.track_id,
                            codec: track.codec.clone(),
                            stream_hash: track.stream_hash.clone(),
                            original_relative_path: lf.relative_path.clone(),
                            trash_relative_path: trash_rel,
                            byte_size: lf.file_size,
                            trashed_at: Utc::now(),
                        },
                    )?;
                    moved_to_trash = true;
                }
                Err(err) if ctx.fs_ops.is_sharing_violation(&err) => {
                    ctx.defer_op(
                        &PendingFsOpPayload::MoveToTrash {
                            from_relative_path: lf.relative_path.clone(),
                            trash_relative_path: trash_rel,
                            track_id: track.track_id,
                            codec: track.codec.clone(),
                            stream_hash: track.stream_hash.clone(),
                            byte_size: lf.file_size,
                        },
                        attempts as i64,
                        &err.to_string(),
                        format!(
                            "Deferred move to trash for locked file '{}': {err}",
                            lf.relative_path
                        ),
                    )?;
                }
                Err(err) => return Err(err.into()),
            }
        } else {
            remove_or_defer_local_file(ctx, &lf.relative_path)?;
        }
    }

    Ok(())
}

pub(in crate::sync) fn delete_membership_local_file(
    ctx: &mut SyncDiskContext<'_>,
    playlist_id: Uuid,
    track_id: Uuid,
) -> Result<(), CoreError> {
    let Some(playlist) = ctx.store.get_playlist(playlist_id)? else {
        return Ok(());
    };
    let Some(track) = ctx.store.get_track(track_id)? else {
        return Ok(());
    };

    if track.deleted_at.is_some() {
        return trash_or_delete_track_files(ctx, &track);
    }

    let playlist_name_ci = playlist.name.to_lowercase();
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

fn remove_or_defer_local_file(
    ctx: &mut SyncDiskContext<'_>,
    relative_path: &str,
) -> Result<(), CoreError> {
    if let DeleteFileOutcome::Deferred { attempts, error } =
        delete_local_file_with_retry(ctx, relative_path)?
    {
        ctx.defer_op(
            &PendingFsOpPayload::DeleteFile {
                relative_path: relative_path.to_string(),
            },
            attempts,
            &error,
            format!("Deferred deletion for locked file '{relative_path}': {error}"),
        )?;
    }
    Ok(())
}

/// Restores a resurrected **Track** from `<Library Root>/.lomus/trash/` into a live **Playlist**.
pub(in crate::sync) fn restore_track_from_trash_if_needed(
    ctx: &mut SyncDiskContext<'_>,
    track_id: Uuid,
) -> Result<bool, CoreError> {
    let Some(trash_entry) = ctx.store.get_local_trash_for_track(track_id)? else {
        return Ok(false);
    };
    let Some(track) = ctx
        .store
        .get_track(track_id)?
        .filter(|t| t.deleted_at.is_none())
    else {
        return Ok(false);
    };

    let playlists: HashMap<Uuid, Playlist> = ctx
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
            ctx.note_deferred(format!(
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
                ctx.note_deferred(format!(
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
                ctx.note_deferred(format!(
                    "Deferred restore from trash '{}' -> '{}': {err}",
                    trash_entry.trash_relative_path, dest_rel
                ));
                return Ok(false);
            }
            Err(err) => return Err(err.into()),
        }
    }

    let (file_size, mtime_ns) = read_file_stat(&dest_abs)?;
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
        upsert_local_file_tx(
            conn,
            &LocalFileRecord {
                relative_path: dest_rel,
                playlist_name: target_playlist.name.clone(),
                filename: track.canonical_filename,
                file_size,
                mtime_ns,
                codec: track.codec,
                stream_hash: track.stream_hash,
                track_id: Some(track.track_id),
                last_tags_digest: tags_digest,
                last_seen_scan_id: scan_id,
            },
        )?;
        remove_local_trash_tx(conn, track_id)?;
        Ok(())
    })?;
    Ok(true)
}
