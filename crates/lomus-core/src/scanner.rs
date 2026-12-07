use crate::audio::{
    EMBEDDED_TAG_FIELDS, EmbeddedTags, inspect_audio_file, is_supported_audio_file,
};
use crate::domain::{
    CatalogEntityType, CoverArtBlob, MutationOp, PendingFsOpKind, Playlist, PlaylistMembership,
    ScanSummary, Track, TrackTag,
};
use crate::error::CoreError;
use crate::fs_ops::{FsOps, RealFsOps, retry_on_sharing_violation};
use crate::sanitize::{
    disambiguate_canonical_filename, disambiguate_playlist_name, sanitize_canonical_filename,
    sanitize_playlist_name,
};
use crate::store::{
    LocalStore, enqueue_pending_fs_op_tx, get_kv, read_pending_outbox, set_kv,
    upsert_local_cover_art,
};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use uuid::Uuid;

struct TrackIdentityEntry {
    track_id: Uuid,
    canonical_filename: String,
    in_catalog: bool,
}

type TrackIdentityMap = HashMap<(String, String), TrackIdentityEntry>;

struct KnownCatalogState {
    playlist_ids: HashMap<String, (Uuid, String)>,
    outbox_colliding_playlists_ci: HashSet<String>,
    track_ids: TrackIdentityMap,
    active_filenames_ci: HashSet<String>,
    membership_keys: HashSet<(Uuid, Uuid)>,
    track_tags: HashMap<(Uuid, String), (Option<String>, i64)>,
    cover_arts: HashSet<String>,
}

struct ScannedEntry {
    relative_path: String,
    playlist_name: String,
    filename: String,
    file_path: PathBuf,
    file_size: i64,
    mtime_ns: i64,
}

/// Scans `<Library Root>/<Playlist>/<Track>` audio entries and enqueues pending mutations.
pub fn scan_library(store: &LocalStore, library_root: &Path) -> Result<ScanSummary, CoreError> {
    scan_library_with_fs(store, library_root, &RealFsOps)
}

/// Scans `<Library Root>/<Playlist>/<Track>` audio entries using the provided [`FsOps`] adapter.
pub fn scan_library_with_fs(
    store: &LocalStore,
    library_root: &Path,
    fs_ops: &dyn FsOps,
) -> Result<ScanSummary, CoreError> {
    let device_id = store.get_device_id()?.ok_or(CoreError::NotInitialized)?;

    store.with_tx(|conn| {
        let next_scan_id = get_kv(conn, "scan_counter")?
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0)
            + 1;
        set_kv(conn, "scan_counter", &next_scan_id.to_string())?;

        let mut known = load_known_state(conn)?;
        let locked_paths = load_locked_paths(conn)?;
        let mut summary = ScanSummary::default();

        let entries = collect_and_sanitize_entries(
            conn,
            library_root,
            fs_ops,
            &mut known,
            &locked_paths,
            &mut summary,
        )?;

        for mut entry in entries {
            summary.scanned_files += 1;

            if locked_paths.contains(&entry.relative_path) {
                summary.skipped_cached += 1;
                continue;
            }

            if is_cached_unchanged(conn, &entry)? {
                conn.execute(
                    "UPDATE local_files SET last_seen_scan_id = ?1 WHERE relative_path = ?2",
                    params![next_scan_id, entry.relative_path],
                )?;
                summary.skipped_cached += 1;
                continue;
            }

            let info = inspect_audio_file(&entry.file_path)?;
            summary.hashed_files += 1;
            let now = Utc::now();

            let playlist_key = entry.playlist_name.to_lowercase();
            let playlist_id = if let Some(&(id, _)) = known.playlist_ids.get(&playlist_key) {
                id
            } else {
                let id = Uuid::new_v4();
                let playlist = Playlist {
                    playlist_id: id,
                    name: entry.playlist_name.clone(),
                    name_edited_at: now,
                    name_edited_by: device_id,
                    version: 0,
                    deleted_at: None,
                    deleted_by: None,
                };
                enqueue_outbox(
                    conn,
                    CatalogEntityType::Playlist,
                    &id.to_string(),
                    MutationOp::Upsert,
                    0,
                    serde_json::to_value(&playlist)?,
                    now,
                )?;
                known
                    .playlist_ids
                    .insert(playlist_key, (id, entry.playlist_name.clone()));
                summary.enqueued_mutations += 1;
                id
            };

            let track_key = (info.codec.clone(), info.stream_hash.clone());
            let prev_local_digest = get_local_tags_digest(conn, &entry.relative_path)?;

            let (track_id, track_in_catalog) = if let Some(existing) =
                known.track_ids.get(&track_key)
            {
                let id = existing.track_id;
                let in_cat = existing.in_catalog;
                let target_name = existing.canonical_filename.clone();
                if entry.filename != target_name {
                    let target_path = library_root.join(&entry.playlist_name).join(&target_name);
                    if !target_path.exists() {
                        if let Err(()) = rename_file_or_defer(
                            conn,
                            fs_ops,
                            &entry,
                            &target_path,
                            &target_name,
                            Some(id),
                            &mut summary,
                        )? {
                            continue;
                        }
                        entry.filename = target_name;
                        entry.relative_path = format!("{}/{}", entry.playlist_name, entry.filename);
                        entry.file_path = target_path;
                        refresh_stat(&mut entry)?;
                    }
                }
                (id, in_cat)
            } else {
                let sanitized = sanitize_canonical_filename(&entry.filename);
                let final_filename = if known
                    .active_filenames_ci
                    .contains(&sanitized.to_lowercase())
                {
                    let disambig = disambiguate_canonical_filename(&sanitized, |cand| {
                        known.active_filenames_ci.contains(cand)
                    });
                    summary.warnings.push(format!(
                        "Disambiguated colliding filename '{}' -> '{}'",
                        entry.filename, disambig
                    ));
                    disambig
                } else {
                    sanitized
                };

                if final_filename != entry.filename {
                    let target_path = library_root
                        .join(&entry.playlist_name)
                        .join(&final_filename);
                    if let Err(()) = rename_file_or_defer(
                        conn,
                        fs_ops,
                        &entry,
                        &target_path,
                        &final_filename,
                        None,
                        &mut summary,
                    )? {
                        continue;
                    }
                    entry.filename = final_filename.clone();
                    entry.relative_path = format!("{}/{}", entry.playlist_name, entry.filename);
                    entry.file_path = target_path;
                    refresh_stat(&mut entry)?;
                }

                let id = Uuid::new_v4();
                let track = Track {
                    track_id: id,
                    codec: info.codec.clone(),
                    stream_hash: info.stream_hash.clone(),
                    byte_size: entry.file_size,
                    duration_ms: info.duration_ms,
                    sample_rate_hz: info.sample_rate_hz,
                    channels: info.channels,
                    bit_depth: info.bit_depth,
                    canonical_filename: entry.filename.clone(),
                    filename_edited_at: now,
                    filename_edited_by: device_id,
                    blob_state: "pending".to_string(),
                    date_added: now,
                    version: 0,
                    deleted_at: None,
                    deleted_by: None,
                };
                enqueue_outbox(
                    conn,
                    CatalogEntityType::Track,
                    &id.to_string(),
                    MutationOp::Upsert,
                    0,
                    serde_json::to_value(&track)?,
                    now,
                )?;
                known
                    .active_filenames_ci
                    .insert(entry.filename.to_lowercase());
                known.track_ids.insert(
                    track_key,
                    TrackIdentityEntry {
                        track_id: id,
                        canonical_filename: entry.filename.clone(),
                        in_catalog: false,
                    },
                );
                summary.enqueued_mutations += 1;

                // Enqueue initial non-empty embedded tags + Cover Art metadata for the new Track.
                enqueue_tag_diffs(
                    conn,
                    library_root,
                    id,
                    device_id,
                    &info.tags,
                    false,
                    &mut known,
                    &mut summary,
                    now,
                )?;

                (id, false)
            };

            // If an existing Track's file changed on disk and its normalized tag digest changed,
            // adopt external tag edits (Picard, Mp3tag, Kid3, Audacious, PowerAmp) with zero audio transfer.
            if prev_local_digest
                .as_deref()
                .is_some_and(|prev| prev != info.tags_digest)
            {
                let adopted = enqueue_tag_diffs(
                    conn,
                    library_root,
                    track_id,
                    device_id,
                    &info.tags,
                    true,
                    &mut known,
                    &mut summary,
                    now,
                )?;
                summary.adopted_tag_edits += adopted;
            }

            if known.membership_keys.insert((playlist_id, track_id)) {
                let membership = PlaylistMembership {
                    playlist_id,
                    track_id,
                    added_at: now,
                    added_by: device_id,
                    version: 0,
                    deleted_at: None,
                    deleted_by: None,
                };
                enqueue_outbox(
                    conn,
                    CatalogEntityType::PlaylistMembership,
                    &format!("{playlist_id}:{track_id}"),
                    MutationOp::Upsert,
                    0,
                    serde_json::to_value(&membership)?,
                    now,
                )?;
                summary.enqueued_mutations += 1;
            }

            let fk_track_id = track_in_catalog.then(|| track_id.to_string());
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
                    entry.relative_path,
                    entry.playlist_name,
                    entry.filename,
                    entry.file_size,
                    entry.mtime_ns,
                    info.codec,
                    info.stream_hash,
                    fk_track_id,
                    info.tags_digest,
                    next_scan_id,
                ],
            )?;
        }

        Ok(summary)
    })
}

fn collect_and_sanitize_entries(
    conn: &Connection,
    library_root: &Path,
    fs_ops: &dyn FsOps,
    known: &mut KnownCatalogState,
    locked_paths: &HashSet<String>,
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
        let sanitized = sanitize_playlist_name(&dir_name);
        let sanitized_ci = sanitized.to_lowercase();

        // Determine the cross-OS safe Playlist name for this directory.
        let target_name = if known.outbox_colliding_playlists_ci.contains(&sanitized_ci) {
            // Pending outbox owns a colliding Playlist with a different ID; leave for 409 disambiguation.
            sanitized
        } else if let Some((_, catalog_name)) = known.playlist_ids.get(&sanitized_ci) {
            if !claimed_playlists_ci.contains(&sanitized_ci) {
                // Directory corresponds to an existing Catalog Playlist (align case if needed).
                catalog_name.clone()
            } else {
                // Another directory on case-sensitive Linux already claimed this case-insensitive name.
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
            let (res, attempts) =
                retry_on_sharing_violation(fs_ops, || fs_ops.rename_dir(&dir_path, &target_path));
            match res {
                Ok(()) => {
                    update_local_files_for_dir_rename(conn, &dir_name, &target_name)?;
                    summary.sanitized_renames += 1;
                    active_dir_name = target_name.clone();
                    active_dir_path = target_path;
                }
                Err(err) if fs_ops.is_sharing_violation(&err) => {
                    let payload = serde_json::json!({
                        "from_name": dir_name,
                        "to_name": target_name,
                    });
                    enqueue_pending_fs_op_tx(
                        conn,
                        PendingFsOpKind::RenameDir,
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
            if locked_paths.contains(&relative_path) {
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

fn rename_file_or_defer(
    conn: &Connection,
    fs_ops: &dyn FsOps,
    entry: &ScannedEntry,
    target_path: &Path,
    target_filename: &str,
    track_id: Option<Uuid>,
    summary: &mut ScanSummary,
) -> Result<Result<(), ()>, CoreError> {
    let to_rel = format!("{}/{}", entry.playlist_name, target_filename);
    let (res, attempts) =
        retry_on_sharing_violation(fs_ops, || fs_ops.rename_file(&entry.file_path, target_path));
    match res {
        Ok(()) => {
            conn.execute(
                "UPDATE local_files
                 SET relative_path = ?2, filename = ?3
                 WHERE relative_path = ?1",
                params![entry.relative_path, to_rel, target_filename],
            )?;
            summary.sanitized_renames += 1;
            Ok(Ok(()))
        }
        Err(err) if fs_ops.is_sharing_violation(&err) => {
            let payload = serde_json::json!({
                "from_relative_path": entry.relative_path,
                "to_relative_path": to_rel,
                "track_id": track_id.map(|id| id.to_string()),
            });
            enqueue_pending_fs_op_tx(
                conn,
                PendingFsOpKind::RenameFile,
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
            Ok(Err(()))
        }
        Err(err) => Err(err.into()),
    }
}

#[allow(clippy::too_many_arguments)]
fn enqueue_tag_diffs(
    conn: &Connection,
    library_root: &Path,
    track_id: Uuid,
    device_id: Uuid,
    tags: &EmbeddedTags,
    adopt_clears: bool,
    known: &mut KnownCatalogState,
    summary: &mut ScanSummary,
    now: DateTime<Utc>,
) -> Result<usize, CoreError> {
    let mut enqueued = 0usize;

    if let Some(art) = &tags.cover_art
        && known.cover_arts.insert(art.art_hash.clone())
    {
        cache_cover_art_tx(
            conn,
            library_root,
            &art.art_hash,
            &art.mime_type,
            &art.bytes,
        )?;
        let art_blob = CoverArtBlob {
            art_hash: art.art_hash.clone(),
            mime_type: art.mime_type.clone(),
            byte_size: art.bytes.len() as i64,
            r2_key: None,
            created_at: now,
        };
        enqueue_outbox(
            conn,
            CatalogEntityType::CoverArt,
            &art.art_hash,
            MutationOp::Upsert,
            0,
            serde_json::to_value(&art_blob)?,
            now,
        )?;
        summary.enqueued_mutations += 1;
    }

    for (field_name, new_val) in tags.to_field_pairs() {
        debug_assert!(EMBEDDED_TAG_FIELDS.contains(&field_name));
        let key = (track_id, field_name.to_string());
        let existing = known.track_tags.get(&key).cloned();
        let (existing_val, base_version) = existing.unwrap_or((None, 0));

        if existing_val == new_val {
            continue;
        }
        if !adopt_clears && new_val.is_none() {
            continue;
        }

        let payload = TrackTag {
            track_id,
            field_name: field_name.to_string(),
            field_value: new_val.clone(),
            edited_at: now,
            edited_by: device_id,
            version: base_version,
        };
        enqueue_outbox(
            conn,
            CatalogEntityType::TrackTag,
            &format!("{track_id}:{field_name}"),
            MutationOp::Upsert,
            base_version,
            serde_json::to_value(&payload)?,
            now,
        )?;
        known.track_tags.insert(key, (new_val, base_version));
        summary.enqueued_mutations += 1;
        enqueued += 1;
    }

    Ok(enqueued)
}

fn cache_cover_art_tx(
    conn: &Connection,
    library_root: &Path,
    art_hash: &str,
    mime_type: &str,
    bytes: &[u8],
) -> Result<(), CoreError> {
    let art_dir = library_root.join(".lomus").join("art");
    fs::create_dir_all(&art_dir)?;
    let cache_path = art_dir.join(art_hash);
    if !cache_path.exists() {
        let tmp_path = art_dir.join(format!("{}.tmp", Uuid::new_v4()));
        fs::write(&tmp_path, bytes)?;
        fs::rename(&tmp_path, &cache_path)?;
    }
    let cache_path_str = cache_path.to_string_lossy().to_string();
    conn.execute(
        "INSERT INTO cover_art_blobs (art_hash, mime_type, byte_size, local_cached_path)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(art_hash) DO UPDATE SET
            mime_type = excluded.mime_type,
            byte_size = excluded.byte_size,
            local_cached_path = COALESCE(cover_art_blobs.local_cached_path, excluded.local_cached_path)",
        params![art_hash, mime_type, bytes.len() as i64, cache_path_str],
    )?;
    Ok(())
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

fn refresh_stat(entry: &mut ScannedEntry) -> Result<(), CoreError> {
    let (file_size, mtime_ns) = stat_file(&entry.file_path)?;
    entry.file_size = file_size;
    entry.mtime_ns = mtime_ns;
    Ok(())
}

fn get_local_tags_digest(
    conn: &Connection,
    relative_path: &str,
) -> Result<Option<String>, CoreError> {
    conn.query_row(
        "SELECT last_tags_digest FROM local_files WHERE relative_path = ?1",
        params![relative_path],
        |row| row.get(0),
    )
    .optional()
    .map_err(CoreError::from)
}

fn is_cached_unchanged(conn: &Connection, entry: &ScannedEntry) -> Result<bool, CoreError> {
    let existing: Option<(i64, i64)> = conn
        .query_row(
            "SELECT file_size, mtime_ns FROM local_files WHERE relative_path = ?1",
            params![entry.relative_path],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    Ok(existing == Some((entry.file_size, entry.mtime_ns)))
}

fn load_locked_paths(conn: &Connection) -> Result<HashSet<String>, CoreError> {
    let mut locked = HashSet::new();
    let mut stmt = conn.prepare("SELECT op_kind, payload_json FROM pending_fs_ops")?;
    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (kind, raw_payload) = row?;
        if let Ok(payload) = serde_json::from_str::<serde_json::Value>(&raw_payload) {
            match kind.as_str() {
                "write_tags" => {
                    if let Some(p) = payload.get("relative_path").and_then(|v| v.as_str()) {
                        locked.insert(p.to_string());
                    }
                }
                "rename_file" => {
                    if let Some(p) = payload.get("from_relative_path").and_then(|v| v.as_str()) {
                        locked.insert(p.to_string());
                    }
                }
                _ => {}
            }
        }
    }
    Ok(locked)
}

fn load_known_state(conn: &Connection) -> Result<KnownCatalogState, CoreError> {
    let mut playlist_ids = HashMap::new();
    let mut stmt =
        conn.prepare("SELECT playlist_id, name FROM playlists WHERE deleted_at IS NULL")?;
    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (id, name) = row?;
        playlist_ids.insert(name.to_lowercase(), (Uuid::parse_str(&id)?, name));
    }

    let mut track_ids = HashMap::new();
    let mut active_filenames_ci = HashSet::new();
    let mut stmt = conn.prepare(
        "SELECT track_id, codec, stream_hash, canonical_filename, deleted_at FROM tracks",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, Option<String>>(4)?,
        ))
    })?;
    for row in rows {
        let (id, codec, hash, canonical_filename, deleted_at) = row?;
        if deleted_at.is_none() {
            active_filenames_ci.insert(canonical_filename.to_lowercase());
        }
        track_ids.insert(
            (codec, hash),
            TrackIdentityEntry {
                track_id: Uuid::parse_str(&id)?,
                canonical_filename,
                in_catalog: true,
            },
        );
    }

    let mut membership_keys = HashSet::new();
    let mut stmt = conn.prepare(
        "SELECT playlist_id, track_id FROM playlist_memberships WHERE deleted_at IS NULL",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (pid, tid) = row?;
        membership_keys.insert((Uuid::parse_str(&pid)?, Uuid::parse_str(&tid)?));
    }

    let mut track_tags = HashMap::new();
    let mut stmt =
        conn.prepare("SELECT track_id, field_name, field_value, version FROM track_tags")?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Option<String>>(2)?,
            row.get::<_, i64>(3)?,
        ))
    })?;
    for row in rows {
        let (tid, field_name, field_value, version) = row?;
        track_tags.insert((Uuid::parse_str(&tid)?, field_name), (field_value, version));
    }

    let mut cover_arts = HashSet::new();
    let mut stmt = conn.prepare("SELECT art_hash FROM cover_art_blobs")?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
    for row in rows {
        cover_arts.insert(row?);
    }

    let mut outbox_colliding_playlists_ci = HashSet::new();

    for item in read_pending_outbox(conn)? {
        if item.op != MutationOp::Upsert {
            continue;
        }
        match item.entity_type {
            CatalogEntityType::Playlist => {
                if let Ok(p) = serde_json::from_value::<Playlist>(item.payload) {
                    let key = p.name.to_lowercase();
                    if let Some((existing_id, _)) = playlist_ids.get(&key)
                        && *existing_id != p.playlist_id
                    {
                        outbox_colliding_playlists_ci.insert(key.clone());
                    }
                    playlist_ids.entry(key).or_insert((p.playlist_id, p.name));
                }
            }
            CatalogEntityType::Track => {
                if let Ok(t) = serde_json::from_value::<Track>(item.payload) {
                    if t.deleted_at.is_none() {
                        active_filenames_ci.insert(t.canonical_filename.to_lowercase());
                    }
                    track_ids
                        .entry((t.codec, t.stream_hash))
                        .or_insert(TrackIdentityEntry {
                            track_id: t.track_id,
                            canonical_filename: t.canonical_filename,
                            in_catalog: false,
                        });
                }
            }
            CatalogEntityType::PlaylistMembership => {
                if let Ok(m) = serde_json::from_value::<PlaylistMembership>(item.payload) {
                    membership_keys.insert((m.playlist_id, m.track_id));
                }
            }
            CatalogEntityType::TrackTag => {
                if let Ok(tag) = serde_json::from_value::<TrackTag>(item.payload) {
                    track_tags.insert(
                        (tag.track_id, tag.field_name),
                        (tag.field_value, item.base_version),
                    );
                }
            }
            CatalogEntityType::CoverArt => {
                if let Ok(art) = serde_json::from_value::<CoverArtBlob>(item.payload) {
                    let _ = upsert_local_cover_art(conn, &art);
                    cover_arts.insert(art.art_hash);
                }
            }
        }
    }

    Ok(KnownCatalogState {
        playlist_ids,
        outbox_colliding_playlists_ci,
        track_ids,
        active_filenames_ci,
        membership_keys,
        track_tags,
        cover_arts,
    })
}

pub(crate) fn enqueue_outbox(
    conn: &Connection,
    entity_type: CatalogEntityType,
    entity_id: &str,
    op: MutationOp,
    base_version: i64,
    payload: serde_json::Value,
    created_at: DateTime<Utc>,
) -> Result<(), CoreError> {
    let idempotency_key = Uuid::new_v4();
    conn.execute(
        "INSERT INTO sync_outbox (
            idempotency_key, entity_type, entity_id, op, base_version, payload_json, created_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            idempotency_key.to_string(),
            entity_type.as_str(),
            entity_id,
            op.as_str(),
            base_version,
            serde_json::to_string(&payload)?,
            created_at.to_rfc3339(),
        ],
    )?;
    Ok(())
}
