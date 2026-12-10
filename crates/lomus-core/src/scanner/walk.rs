use super::state::{KnownCatalogState, LockedPaths};
use crate::audio::is_supported_audio_file;
use crate::domain::{PendingFsOpPayload, ScanSummary};
use crate::error::CoreError;
use crate::fs_ops::{FsOps, rename_path_with_retry};
use crate::sanitize::{disambiguate_playlist_name, sanitize_playlist_name};
use crate::store::enqueue_pending_fs_op_tx;
use chrono::Utc;
use rusqlite::{Connection, params};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use uuid::Uuid;

pub(super) struct ScannedEntry {
    pub(super) relative_path: String,
    pub(super) playlist_name: String,
    pub(super) filename: String,
    pub(super) file_path: PathBuf,
    pub(super) file_size: i64,
    pub(super) mtime_ns: i64,
}

pub(super) enum RenameOutcome {
    Renamed,
    Deferred,
}

pub(super) fn collect_and_sanitize_entries(
    conn: &Connection,
    library_root: &Path,
    fs_ops: &dyn FsOps,
    known: &mut KnownCatalogState,
    locked: &LockedPaths,
    summary: &mut ScanSummary,
) -> Result<Vec<ScannedEntry>, CoreError> {
    if !library_root.exists() {
        return Ok(Vec::new());
    }

    let mut raw_dirs: Vec<(String, PathBuf)> = Vec::new();
    for entry in fs::read_dir(library_root)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        if entry.file_type()?.is_dir() {
            raw_dirs.push((name, entry.path()));
        }
    }
    raw_dirs.sort_by(|a, b| a.0.cmp(&b.0));

    let mut claimed_playlists_ci: HashSet<String> = HashSet::new();
    let mut playlist_dirs: Vec<(String, PathBuf)> = Vec::new();

    for (dir_name, dir_path) in raw_dirs {
        if locked.dirs.contains(&dir_name) {
            continue;
        }

        let sanitized = sanitize_playlist_name(&dir_name);
        let sanitized_ci = sanitized.to_lowercase();

        let target_name = if known.outbox_colliding_playlists_ci.contains(&sanitized_ci) {
            sanitized
        } else if let Some((_, catalog_name)) = known.playlist_ids.get(&sanitized_ci) {
            if !claimed_playlists_ci.contains(&sanitized_ci) {
                catalog_name.clone()
            } else {
                let disambig = disambiguate_playlist_name(&sanitized, |cand| {
                    known.playlist_ids.contains_key(cand) || claimed_playlists_ci.contains(cand)
                });
                summary.warnings.push(format!(
                    "Disambiguated colliding playlist '{dir_name}' -> '{disambig}'"
                ));
                disambig
            }
        } else if claimed_playlists_ci.contains(&sanitized_ci) {
            let disambig = disambiguate_playlist_name(&sanitized, |cand| {
                known.playlist_ids.contains_key(cand) || claimed_playlists_ci.contains(cand)
            });
            summary.warnings.push(format!(
                "Disambiguated colliding playlist '{dir_name}' -> '{disambig}'"
            ));
            disambig
        } else {
            sanitized
        };

        let mut active_dir_name = dir_name.clone();
        let mut active_dir_path = dir_path.clone();

        if target_name != dir_name {
            let target_path = library_root.join(&target_name);
            let (res, attempts) = rename_path_with_retry(fs_ops, &dir_path, &target_path, true);
            match res {
                Ok(()) => {
                    update_local_files_for_dir_rename(conn, &dir_name, &target_name)?;
                    summary.sanitized_renames += 1;
                    active_dir_name = target_name.clone();
                    active_dir_path = target_path;
                }
                Err(err) if fs_ops.is_sharing_violation(&err) => {
                    let payload = PendingFsOpPayload::RenameDir {
                        from_name: dir_name.clone(),
                        to_name: target_name.clone(),
                    };
                    enqueue_pending_fs_op_tx(
                        conn,
                        &payload,
                        attempts as i64,
                        &err.to_string(),
                        &Utc::now().to_rfc3339(),
                    )?;
                    summary.deferred_fs_ops += 1;
                    summary.warnings.push(format!(
                        "Deferred locked playlist rename '{}' -> '{}' ({err})",
                        dir_name, target_name
                    ));
                    continue;
                }
                Err(err) => return Err(err.into()),
            }
        }

        claimed_playlists_ci.insert(active_dir_name.to_lowercase());
        playlist_dirs.push((active_dir_name, active_dir_path));
    }

    let mut results = Vec::new();
    for (playlist_name, playlist_path) in playlist_dirs {
        let mut files: Vec<(String, PathBuf)> = Vec::new();
        for entry in fs::read_dir(&playlist_path)? {
            let entry = entry?;
            let filename = entry.file_name().to_string_lossy().to_string();
            if filename.starts_with('.') || !entry.file_type()?.is_file() {
                continue;
            }
            if is_supported_audio_file(&entry.path()) {
                files.push((filename, entry.path()));
            }
        }
        files.sort_by(|a, b| a.0.cmp(&b.0));

        for (filename, file_path) in files {
            let relative_path = format!("{playlist_name}/{filename}");
            if locked.files.contains(&relative_path) {
                results.push(ScannedEntry {
                    relative_path,
                    playlist_name: playlist_name.clone(),
                    filename,
                    file_path,
                    file_size: 0,
                    mtime_ns: 0,
                });
                continue;
            }
            let (file_size, mtime_ns) = stat_file(&file_path)?;
            results.push(ScannedEntry {
                relative_path,
                playlist_name: playlist_name.clone(),
                filename,
                file_path,
                file_size,
                mtime_ns,
            });
        }
    }

    Ok(results)
}

pub(super) fn rename_file_or_defer(
    conn: &Connection,
    fs_ops: &dyn FsOps,
    entry: &ScannedEntry,
    target_path: &Path,
    target_filename: &str,
    track_id: Option<Uuid>,
    summary: &mut ScanSummary,
) -> Result<RenameOutcome, CoreError> {
    let to_rel = format!("{}/{}", entry.playlist_name, target_filename);
    let (res, attempts) = rename_path_with_retry(fs_ops, &entry.file_path, target_path, false);
    match res {
        Ok(()) => {
            conn.execute(
                "UPDATE local_files
                 SET relative_path = ?2, filename = ?3
                 WHERE relative_path = ?1",
                params![entry.relative_path, to_rel, target_filename],
            )?;
            summary.sanitized_renames += 1;
            Ok(RenameOutcome::Renamed)
        }
        Err(err) if fs_ops.is_sharing_violation(&err) => {
            let payload = PendingFsOpPayload::RenameFile {
                from_relative_path: entry.relative_path.clone(),
                to_relative_path: to_rel.clone(),
                track_id,
            };
            enqueue_pending_fs_op_tx(
                conn,
                &payload,
                attempts as i64,
                &err.to_string(),
                &Utc::now().to_rfc3339(),
            )?;
            summary.deferred_fs_ops += 1;
            summary.warnings.push(format!(
                "Deferred locked file rename '{}' -> '{}' ({err})",
                entry.relative_path, to_rel
            ));
            Ok(RenameOutcome::Deferred)
        }
        Err(err) => Err(err.into()),
    }
}

pub(crate) fn update_local_files_for_dir_rename(
    conn: &Connection,
    from_name: &str,
    to_name: &str,
) -> Result<(), CoreError> {
    let mut stmt =
        conn.prepare("SELECT relative_path, filename FROM local_files WHERE playlist_name = ?1")?;
    let rows = stmt.query_map(params![from_name], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut pairs = Vec::new();
    for row in rows {
        pairs.push(row?);
    }
    drop(stmt);

    let mut update = conn.prepare(
        "UPDATE local_files
         SET relative_path = ?2, playlist_name = ?3
         WHERE relative_path = ?1",
    )?;
    for (old_rel, filename) in pairs {
        let new_rel = format!("{to_name}/{filename}");
        update.execute(params![old_rel, new_rel, to_name])?;
    }
    Ok(())
}

fn stat_file(path: &Path) -> Result<(i64, i64), CoreError> {
    let meta = fs::metadata(path)?;
    let file_size = meta.len() as i64;
    let mtime_ns = meta
        .modified()?
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0);
    Ok((file_size, mtime_ns))
}

pub(super) fn refresh_stat(entry: &mut ScannedEntry) -> Result<(), CoreError> {
    let (file_size, mtime_ns) = stat_file(&entry.file_path)?;
    entry.file_size = file_size;
    entry.mtime_ns = mtime_ns;
    Ok(())
}
