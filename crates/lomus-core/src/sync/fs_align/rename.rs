use crate::domain::{CatalogEntityType, PendingFsOpPayload, Playlist};
use crate::error::CoreError;
use crate::fs_ops::{can_rename_target, rename_path_with_retry};
use crate::scanner::update_local_files_for_dir_rename;
use crate::store::{enqueue_pending_fs_op_tx, track_exists_tx};
use crate::sync::SyncDiskContext;
use crate::sync::reconcile::find_track_in_catalog_or_outbox;
use chrono::Utc;
use rusqlite::{Connection, params};
use std::collections::HashSet;
use std::path::PathBuf;
use uuid::Uuid;

pub(super) fn finish_file_rename(
    conn: &Connection,
    from_rel: &str,
    to_rel: &str,
    new_filename: &str,
    fk_track_id: Option<Uuid>,
) -> Result<(), CoreError> {
    if let Some(tid) = fk_track_id {
        conn.execute(
            "UPDATE local_files
             SET relative_path = ?2, filename = ?3, track_id = ?4
             WHERE relative_path = ?1",
            params![from_rel, to_rel, new_filename, tid.to_string()],
        )?;
    } else {
        conn.execute(
            "UPDATE local_files
             SET relative_path = ?2, filename = ?3
             WHERE relative_path = ?1",
            params![from_rel, to_rel, new_filename],
        )?;
    }
    Ok(())
}

pub(in crate::sync) fn align_local_playlist_dir(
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
                ctx.defer_op(
                    &PendingFsOpPayload::RenameDir {
                        from_name: old_name.clone(),
                        to_name: playlist.name.clone(),
                    },
                    attempts as i64,
                    &err.to_string(),
                    format!(
                        "Deferred playlist rename '{old_name}' -> '{}' ({err})",
                        playlist.name
                    ),
                )?;
            }
            Err(err) => return Err(err.into()),
        }
    }
    Ok(())
}

pub(in crate::sync) fn align_local_track_filenames(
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
        from_path: PathBuf,
        to_path: PathBuf,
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
                // Roll back already-renamed Playlist files on unexpected hard I/O error.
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
            let fk_track_id = track_exists_tx(conn, track_id)?.then_some(track_id);
            for item in &completed {
                finish_file_rename(
                    conn,
                    &item.from_rel,
                    &item.to_rel,
                    &track.canonical_filename,
                    fk_track_id,
                )?;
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
            ctx.note_deferred(format!(
                "Deferred filename sync '{}' -> '{}' ({})",
                item.from_rel, item.to_rel, item.error
            ));
        }
    }
    Ok(())
}
