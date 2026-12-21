mod divergence;
mod state;
mod walk;

pub(crate) use divergence::{
    DivergenceCandidate, build_initial_divergence_conflict, coalesce_track_tag_outbox,
    normalize_divergence_value, resolve_initial_divergence_winner,
};
pub(crate) use walk::update_local_files_for_dir_rename;

use crate::audio::inspect_audio_file;
use crate::domain::{
    CatalogEntityType, MutationOp, Playlist, PlaylistMembership, ScanSummary, Track,
};
use crate::error::CoreError;
use crate::fs_ops::{FsOps, RealFsOps, can_rename_target};
use crate::sanitize::{disambiguate_canonical_filename, sanitize_canonical_filename};
use crate::store::{LocalStore, get_kv, set_kv};
use crate::sync::{SyncPhase, SyncReporter};
use chrono::{DateTime, Utc};
use divergence::{TagDiffContext, enqueue_tag_diffs, reconcile_overlapping_track_divergence};
use rusqlite::{Connection, OptionalExtension, params};
use state::{
    KnownCatalogState, LockedPaths, TrackIdentityEntry, catalog_has_embedded_tags,
    get_local_tags_digest, is_cached_unchanged, load_known_state, load_locked_paths,
};
use std::path::Path;
use uuid::Uuid;
use walk::{RenameOutcome, collect_and_sanitize_entries, refresh_stat, rename_file_or_defer};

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
    let (summary, _, diverged_tracks) = scan_library_internal(store, library_root, fs_ops)?;
    if !diverged_tracks.is_empty() {
        let mut ctx = crate::sync::SyncDiskContext {
            store,
            library_root,
            fs_ops,
            deferred_count: 0,
            warnings: Vec::new(),
        };
        for track_id in diverged_tracks {
            crate::sync::materialize_track_tags_on_disk(&mut ctx, track_id)?;
        }
    }
    Ok(summary)
}

pub(crate) fn scan_library_internal(
    store: &LocalStore,
    library_root: &Path,
    fs_ops: &dyn FsOps,
) -> Result<(ScanSummary, Vec<Uuid>, Vec<Uuid>), CoreError> {
    scan_library_internal_with_progress(store, library_root, fs_ops, None)
}

fn emit_throttled_scan_progress(
    reporter: Option<&SyncReporter>,
    idx: usize,
    total_entries: usize,
    relative_path: &str,
) {
    if let Some(r) = reporter
        && (idx == 0 || (idx + 1).is_multiple_of(32) || idx + 1 == total_entries)
    {
        r.phase_progress(
            SyncPhase::ScanningLibrary,
            idx + 1,
            Some(total_entries),
            0,
            None,
            Some(relative_path.to_string()),
        );
    }
}

pub(crate) fn scan_library_internal_with_progress(
    store: &LocalStore,
    library_root: &Path,
    fs_ops: &dyn FsOps,
    reporter: Option<&SyncReporter>,
) -> Result<(ScanSummary, Vec<Uuid>, Vec<Uuid>), CoreError> {
    if let Some(r) = reporter {
        r.check_cancelled()?;
        r.phase_start(
            SyncPhase::ScanningLibrary,
            None,
            None,
            Some("Walking Library Root…".to_string()),
        );
    }
    let device_id = store.get_device_id()?.ok_or(CoreError::NotInitialized)?;

    store.with_tx(|conn| {
        let next_scan_id = get_kv(conn, "scan_counter")?
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0)
            + 1;
        set_kv(conn, "scan_counter", &next_scan_id.to_string())?;

        let mut known = load_known_state(conn)?;
        let locked = load_locked_paths(conn)?;
        let mut summary = ScanSummary::default();
        let mut tracks_needing_catalog_tags = Vec::new();
        let mut diverged_tracks = Vec::new();

        let entries = collect_and_sanitize_entries(
            conn,
            library_root,
            fs_ops,
            &mut known,
            &locked,
            &mut summary,
        )?;
        let total_entries = entries.len();
        if let Some(r) = reporter {
            r.phase_progress(
                SyncPhase::ScanningLibrary,
                0,
                Some(total_entries),
                0,
                None,
                None,
            );
        }

        for (idx, mut entry) in entries.into_iter().enumerate() {
            if let Some(r) = reporter {
                r.check_cancelled()?;
            }
            summary.scanned_files += 1;

            if locked.files.contains(&entry.relative_path) {
                summary.skipped_cached += 1;
                emit_throttled_scan_progress(reporter, idx, total_entries, &entry.relative_path);
                continue;
            }

            if is_cached_unchanged(conn, &entry)? {
                conn.execute(
                    "UPDATE local_files SET last_seen_scan_id = ?1 WHERE relative_path = ?2",
                    params![next_scan_id, entry.relative_path],
                )?;
                summary.skipped_cached += 1;
                emit_throttled_scan_progress(reporter, idx, total_entries, &entry.relative_path);
                continue;
            }

            if let Some(r) = reporter {
                r.phase_progress(
                    SyncPhase::ScanningLibrary,
                    idx,
                    Some(total_entries),
                    0,
                    None,
                    Some(entry.relative_path.clone()),
                );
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
                    if can_rename_target(&entry.file_path, &target_path) {
                        if matches!(
                            rename_file_or_defer(
                                conn,
                                fs_ops,
                                &entry,
                                &target_path,
                                &target_name,
                                Some(id),
                                &mut summary,
                            )?,
                            RenameOutcome::Deferred
                        ) {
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
                    if matches!(
                        rename_file_or_defer(
                            conn,
                            fs_ops,
                            &entry,
                            &target_path,
                            &final_filename,
                            None,
                            &mut summary,
                        )?,
                        RenameOutcome::Deferred
                    ) {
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
                known.track_fallback_mtime_ns.insert(id, entry.mtime_ns);
                summary.enqueued_mutations += 1;

                let mut ctx = TagDiffContext {
                    conn,
                    library_root,
                    device_id,
                    now,
                    known: &mut known,
                    summary: &mut summary,
                };
                enqueue_tag_diffs(&mut ctx, id, &info.tags, entry.mtime_ns, false)?;

                (id, false)
            };

            if prev_local_digest
                .as_deref()
                .is_some_and(|prev| prev != info.tags_digest)
            {
                // Existing local file edited externally (Picard, Mp3tag, Kid3, Audacious, PowerAmp).
                let mut ctx = TagDiffContext {
                    conn,
                    library_root,
                    device_id,
                    now,
                    known: &mut known,
                    summary: &mut summary,
                };
                let adopted =
                    enqueue_tag_diffs(&mut ctx, track_id, &info.tags, entry.mtime_ns, true)?;
                summary.adopted_tag_edits += adopted;
            } else if prev_local_digest.is_none() {
                let mut ctx = TagDiffContext {
                    conn,
                    library_root,
                    device_id,
                    now,
                    known: &mut known,
                    summary: &mut summary,
                };
                let diverged = reconcile_overlapping_track_divergence(
                    &mut ctx,
                    track_id,
                    &info.codec,
                    &info.stream_hash,
                    &info.tags,
                    entry.mtime_ns,
                )?;
                if diverged {
                    if !diverged_tracks.contains(&track_id) {
                        diverged_tracks.push(track_id);
                    }
                    if !tracks_needing_catalog_tags.contains(&track_id) {
                        tracks_needing_catalog_tags.push(track_id);
                    }
                } else if track_in_catalog
                    && catalog_has_embedded_tags(&known.track_tags, track_id)
                    && !tracks_needing_catalog_tags.contains(&track_id)
                {
                    // Newly scanned local file matches an existing Catalog Track that already has tags.
                    tracks_needing_catalog_tags.push(track_id);
                }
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

        if let Some(r) = reporter {
            r.check_cancelled()?;
        }

        // Reload locked paths after walking entries so any RenameFile/RenameDir deferred
        // during this scan protects the old local_files entry from false deletion tombstones.
        let locked_after_scan = load_locked_paths(conn)?;
        enqueue_missing_file_tombstones(
            conn,
            &MissingScanContext {
                library_root,
                next_scan_id,
                device_id,
                now: Utc::now(),
                locked: &locked_after_scan,
                known: &known,
            },
            &mut summary,
        )?;

        if let Some(r) = reporter {
            r.phase_done(
                SyncPhase::ScanningLibrary,
                total_entries,
                Some(total_entries),
                0,
                None,
            );
        }

        Ok((summary, tracks_needing_catalog_tags, diverged_tracks))
    })
}

struct MissingScanContext<'a> {
    library_root: &'a Path,
    next_scan_id: i64,
    device_id: Uuid,
    now: DateTime<Utc>,
    locked: &'a LockedPaths,
    known: &'a KnownCatalogState,
}

fn enqueue_missing_file_tombstones(
    conn: &Connection,
    ctx: &MissingScanContext<'_>,
    summary: &mut ScanSummary,
) -> Result<(), CoreError> {
    let mut stmt = conn.prepare(
        "SELECT relative_path, playlist_name, codec, stream_hash, track_id
         FROM local_files
         WHERE last_seen_scan_id < ?1
         ORDER BY relative_path ASC",
    )?;
    let rows = stmt.query_map(params![ctx.next_scan_id], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, Option<String>>(4)?,
        ))
    })?;

    let mut missing = Vec::new();
    for row in rows {
        missing.push(row?);
    }
    drop(stmt);

    for (relative_path, playlist_name, codec, stream_hash, track_id_raw) in missing {
        if ctx.locked.files.contains(&relative_path)
            || ctx.locked.target_files.contains(&relative_path)
            || ctx.locked.dirs.contains(&playlist_name)
            || ctx.locked.target_dirs.contains(&playlist_name)
        {
            continue;
        }
        if ctx.library_root.join(&relative_path).exists() {
            continue;
        }

        conn.execute(
            "DELETE FROM local_files WHERE relative_path = ?1",
            params![relative_path],
        )?;

        let Some(&(playlist_id, _)) = ctx.known.playlist_ids.get(&playlist_name.to_lowercase())
        else {
            continue;
        };
        let track_id = if let Some(raw) = track_id_raw {
            Uuid::parse_str(&raw).ok()
        } else {
            ctx.known
                .track_ids
                .get(&(codec, stream_hash))
                .map(|entry| entry.track_id)
        };
        let Some(track_id) = track_id else {
            continue;
        };

        let entity_id = format!("{playlist_id}:{track_id}");
        let live_membership = conn
            .query_row(
                "SELECT added_at, added_by, version
                 FROM playlist_memberships
                 WHERE playlist_id = ?1 AND track_id = ?2 AND deleted_at IS NULL",
                params![playlist_id.to_string(), track_id.to_string()],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                    ))
                },
            )
            .optional()?;

        if let Some((added_at_raw, added_by_raw, version)) = live_membership {
            let already_queued: i64 = conn.query_row(
                "SELECT COUNT(*) FROM sync_outbox
                 WHERE entity_type = 'playlist_membership'
                   AND entity_id = ?1
                   AND op = 'tombstone'",
                params![entity_id],
                |row| row.get(0),
            )?;
            if already_queued == 0 {
                let added_at = DateTime::parse_from_rfc3339(&added_at_raw)
                    .map(|dt| dt.with_timezone(&Utc))
                    .unwrap_or(ctx.now);
                let added_by = Uuid::parse_str(&added_by_raw).unwrap_or(ctx.device_id);
                let now_str = ctx.now.to_rfc3339();
                conn.execute(
                    "UPDATE playlist_memberships
                     SET deleted_at = ?3,
                         deleted_by = ?4
                     WHERE playlist_id = ?1 AND track_id = ?2",
                    params![
                        playlist_id.to_string(),
                        track_id.to_string(),
                        now_str,
                        ctx.device_id.to_string(),
                    ],
                )?;
                let payload = PlaylistMembership {
                    playlist_id,
                    track_id,
                    added_at,
                    added_by,
                    version,
                    deleted_at: Some(ctx.now),
                    deleted_by: Some(ctx.device_id),
                };
                enqueue_outbox(
                    conn,
                    CatalogEntityType::PlaylistMembership,
                    &entity_id,
                    MutationOp::Tombstone,
                    version,
                    serde_json::to_value(&payload)?,
                    ctx.now,
                )?;
                summary.enqueued_mutations += 1;
            }
        } else {
            conn.execute(
                "DELETE FROM sync_outbox
                 WHERE entity_type = 'playlist_membership'
                   AND entity_id = ?1
                   AND op = 'upsert'
                   AND base_version = 0",
                params![entity_id],
            )?;
        }
    }

    Ok(())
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
