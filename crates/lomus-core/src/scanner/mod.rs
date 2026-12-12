//! `<Library Root>/<Playlist>/<Track>` filesystem scanner, ignoring `.lomus/` quarantine
//! and reloading `pending_fs_ops` locks before emitting missing-file tombstones.

mod catalog_match;
mod divergence;
mod state;
mod walk;

pub(crate) use divergence::{
    DivergenceCandidate, build_initial_divergence_conflict, coalesce_track_tag_outbox,
    normalize_divergence_value, resolve_initial_divergence_winner,
};
pub(crate) use walk::update_local_files_for_dir_rename;

use crate::domain::{CatalogEntityType, MutationOp, PlaylistMembership, ScanSummary};
use crate::error::CoreError;
use crate::fs_ops::{FsOps, RealFsOps};
use crate::store::{LocalStore, LockedPaths, enqueue_outbox, get_kv, load_locked_paths_tx, set_kv};
use catalog_match::{CatalogMatchContext, match_and_record_entry};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use state::{KnownCatalogState, is_cached_unchanged, load_known_state};
use std::path::Path;
use uuid::Uuid;
use walk::collect_and_sanitize_entries;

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
    let device_id = store.get_device_id()?.ok_or(CoreError::NotInitialized)?;

    store.with_tx(|conn| {
        let next_scan_id = get_kv(conn, "scan_counter")?
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0)
            + 1;
        set_kv(conn, "scan_counter", &next_scan_id.to_string())?;

        let mut known = load_known_state(conn)?;
        let locked = load_locked_paths_tx(conn)?;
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

        for entry in entries {
            summary.scanned_files += 1;

            if locked.files.contains(&entry.relative_path) {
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

            match_and_record_entry(
                &mut CatalogMatchContext {
                    conn,
                    library_root,
                    fs_ops,
                    device_id,
                    next_scan_id,
                    known: &mut known,
                    summary: &mut summary,
                    tracks_needing_catalog_tags: &mut tracks_needing_catalog_tags,
                    diverged_tracks: &mut diverged_tracks,
                },
                entry,
            )?;
        }

        // Reload locked paths after walking entries so any RenameFile/RenameDir deferred
        // during this scan protects the old local_files entry from false deletion tombstones.
        let locked_after_scan = load_locked_paths_tx(conn)?;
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
