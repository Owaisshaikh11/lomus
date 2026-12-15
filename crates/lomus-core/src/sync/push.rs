use super::SyncDiskContext;
use super::fs_align::{align_local_track_filenames, materialize_track_tags_on_disk};
use super::progress::{SyncPhase, SyncReporter};
use super::pull::{materialize_pulled_deltas, pull_deltas};
use super::reconcile::load_track_from_conn;
use crate::audio::{CoverArtData, EMBEDDED_TAG_FIELDS};
use crate::domain::{
    CatalogEntityType, CoverArtBlob, MutationOp, PendingFsOpPayload, Playlist, Track, TrackTag,
    truncate_utc_micros, validate_track_tag_field,
};
use crate::error::CoreError;
use crate::fs_ops::{FsOps, can_rename_target, rename_path_with_retry, retry_on_sharing_violation};
use crate::protocol::{CatalogMutationsRequest, CollisionErrorDetails, MutationItem};
use crate::remote::{CatalogRemote, PushMutationsOutcome, conflict_error};
use crate::sanitize::{
    disambiguate_canonical_filename, disambiguate_playlist_name, sanitize_canonical_filename,
};
use crate::scanner::{
    coalesce_track_tag_outbox, enqueue_outbox, update_local_files_for_dir_rename,
};
use crate::store::{
    LocalStore, enqueue_pending_fs_op_tx, parse_dt, read_pending_outbox, upsert_local_cover_art,
};
use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use uuid::Uuid;

/// Updates embedded tags and/or **Catalog**-only fields (`rating`, `notes`) for a **Track**.
///
/// Embedded tag changes are written atomically via `<Library Root>/.lomus/tmp/` with stream-hash
/// verification and sharing-violation deferral; `rating` and `notes` never mutate audio files.
pub fn update_track_tags(
    store: &LocalStore,
    track_id: Uuid,
    updates: &[(&str, Option<&str>)],
    cover_art: Option<&CoverArtData>,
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
    update_track_tags_with(&mut ctx, device_id, track_id, updates, cover_art)
}

pub(super) fn update_track_tags_with(
    ctx: &mut SyncDiskContext<'_>,
    device_id: Uuid,
    track_id: Uuid,
    updates: &[(&str, Option<&str>)],
    cover_art: Option<&CoverArtData>,
) -> Result<Vec<String>, CoreError> {
    let store = ctx.store;
    let library_root = ctx.library_root;

    for &(field, value) in updates {
        validate_track_tag_field(field, value).map_err(CoreError::InvalidTagField)?;
    }

    let now = truncate_utc_micros(Utc::now());
    let mut embedded_touched = cover_art.is_some();

    if let Some(art) = cover_art {
        store.cache_cover_art(library_root, art)?;
    }

    store.with_tx(|conn| {
        if let Some(art) = cover_art {
            let exists: Option<String> = conn
                .query_row(
                    "SELECT art_hash FROM cover_art_blobs WHERE art_hash = ?1",
                    params![art.art_hash],
                    |row| row.get(0),
                )
                .optional()?;
            let blob = CoverArtBlob {
                art_hash: art.art_hash.clone(),
                mime_type: art.mime_type.clone(),
                byte_size: art.bytes.len() as i64,
                r2_key: None,
                created_at: now,
            };
            if exists.is_none() {
                upsert_local_cover_art(conn, &blob)?;
            }
            let pending_art: Option<i64> = conn
                .query_row(
                    "SELECT outbox_id FROM sync_outbox
                     WHERE entity_type = 'cover_art' AND entity_id = ?1",
                    params![art.art_hash],
                    |row| row.get(0),
                )
                .optional()?;
            if pending_art.is_none() {
                enqueue_outbox(
                    conn,
                    CatalogEntityType::CoverArt,
                    &art.art_hash,
                    MutationOp::Upsert,
                    0,
                    serde_json::to_value(&blob)?,
                    now,
                )?;
            }
        }

        for &(field_name, field_value) in updates {
            if EMBEDDED_TAG_FIELDS.contains(&field_name) {
                embedded_touched = true;
            }
            let normalized = field_value
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let existing_version: i64 = conn
                .query_row(
                    "SELECT version FROM track_tags WHERE track_id = ?1 AND field_name = ?2",
                    params![track_id.to_string(), field_name],
                    |row| row.get(0),
                )
                .optional()?
                .unwrap_or(0);

            let tag = TrackTag {
                track_id,
                field_name: field_name.to_string(),
                field_value: normalized.clone(),
                edited_at: now,
                edited_by: device_id,
                version: existing_version,
            };

            coalesce_track_tag_outbox(conn, &tag, existing_version, now)?;

            let track_in_catalog: bool = conn
                .query_row(
                    "SELECT 1 FROM tracks WHERE track_id = ?1",
                    params![track_id.to_string()],
                    |_| Ok(true),
                )
                .optional()?
                .unwrap_or(false);
            if track_in_catalog {
                conn.execute(
                    "INSERT INTO track_tags (
                        track_id, field_name, field_value, edited_at, edited_by, version
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                     ON CONFLICT(track_id, field_name) DO UPDATE SET
                        field_value = excluded.field_value,
                        edited_at = excluded.edited_at,
                        edited_by = excluded.edited_by",
                    params![
                        track_id.to_string(),
                        field_name,
                        normalized,
                        now.to_rfc3339(),
                        device_id.to_string(),
                        existing_version,
                    ],
                )?;
            }
        }

        Ok(())
    })?;

    if embedded_touched {
        materialize_track_tags_on_disk(ctx, track_id)?;
    }
    Ok(std::mem::take(&mut ctx.warnings))
}

/// Updates a **Track**'s **Canonical Filename** (with cross-OS sanitization + LWW timestamp),
/// queues the mutation in `sync_outbox`, and atomically renames every local **Playlist** copy.
pub fn update_canonical_filename(
    store: &LocalStore,
    track_id: Uuid,
    new_filename: &str,
    fs_ops: &dyn FsOps,
) -> Result<String, CoreError> {
    let device_id = store.get_device_id()?.ok_or(CoreError::NotInitialized)?;
    let library_root = store.get_library_root()?.ok_or(CoreError::NotInitialized)?;
    let mut ctx = SyncDiskContext {
        store,
        library_root: &library_root,
        fs_ops,
        deferred_count: 0,
        warnings: Vec::new(),
    };
    update_canonical_filename_with(&mut ctx, device_id, track_id, new_filename)
}

pub(super) fn update_canonical_filename_with(
    ctx: &mut SyncDiskContext<'_>,
    device_id: Uuid,
    track_id: Uuid,
    new_filename: &str,
) -> Result<String, CoreError> {
    let store = ctx.store;

    if new_filename.trim().is_empty() {
        return Err(CoreError::InvalidTagField(
            "canonical filename cannot be empty".to_string(),
        ));
    }
    let sanitized = sanitize_canonical_filename(new_filename);
    let now = truncate_utc_micros(Utc::now());

    let final_filename = store.with_tx(|conn| {
        let mut active_names_ci: HashMap<String, Uuid> = HashMap::new();
        {
            let mut stmt = conn.prepare(
                "SELECT track_id, canonical_filename FROM tracks WHERE deleted_at IS NULL",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (tid_raw, fname) = row?;
                active_names_ci.insert(fname.to_lowercase(), Uuid::parse_str(&tid_raw)?);
            }
        }

        let mut track: Option<Track> = None;
        let outbox = read_pending_outbox(conn)?;
        for item in &outbox {
            if item.entity_type == CatalogEntityType::Track
                && item.op == MutationOp::Upsert
                && let Ok(t) = serde_json::from_value::<Track>(item.payload.clone())
            {
                if t.deleted_at.is_none() {
                    active_names_ci.insert(t.canonical_filename.to_lowercase(), t.track_id);
                }
                if t.track_id == track_id {
                    track = Some(t);
                }
            }
        }

        let mut track = match track {
            Some(t) => t,
            None => {
                let Some(t) = load_track_from_conn(conn, track_id)? else {
                    return Err(CoreError::TrackNotFound(track_id));
                };
                t
            }
        };
        if track.deleted_at.is_some() {
            return Err(CoreError::TrackNotFound(track_id));
        }

        let final_name = if active_names_ci
            .get(&sanitized.to_lowercase())
            .is_some_and(|&owner| owner != track_id)
        {
            disambiguate_canonical_filename(&sanitized, |cand| {
                active_names_ci
                    .get(cand)
                    .is_some_and(|&owner| owner != track_id)
            })
        } else {
            sanitized
        };

        track.canonical_filename = final_name.clone();
        track.filename_edited_at = now;
        track.filename_edited_by = device_id;

        let entity_id = track_id.to_string();
        let payload_json = serde_json::to_string(&track)?;
        let updated = conn.execute(
            "UPDATE sync_outbox
             SET payload_json = ?2, created_at = ?3
             WHERE entity_type = 'track' AND entity_id = ?1",
            params![entity_id, payload_json, now.to_rfc3339()],
        )?;
        if updated == 0 {
            enqueue_outbox(
                conn,
                CatalogEntityType::Track,
                &entity_id,
                MutationOp::Upsert,
                track.version,
                serde_json::to_value(&track)?,
                now,
            )?;
        }

        conn.execute(
            "UPDATE tracks
             SET canonical_filename = ?2, filename_edited_at = ?3, filename_edited_by = ?4
             WHERE track_id = ?1",
            params![
                entity_id,
                final_name,
                now.to_rfc3339(),
                device_id.to_string(),
            ],
        )?;

        Ok(final_name)
    })?;

    align_local_track_filenames(ctx, track_id)?;
    Ok(final_filename)
}

pub(super) async fn push_outbox_batches_with_progress(
    ctx: &mut SyncDiskContext<'_>,
    remote: &dyn CatalogRemote,
    reporter: &SyncReporter,
) -> Result<(usize, usize), CoreError> {
    let mut pushed_mutations = 0usize;
    let mut collision_pulled_deltas = 0usize;
    let mut collision_retries = 0usize;
    let initial_total = ctx.store.pending_outbox()?.len();
    if initial_total > 0 {
        reporter.phase_start(
            SyncPhase::PushingCatalog,
            Some(initial_total),
            None,
            Some(format!("Pushing {initial_total} Catalog mutation(s)…")),
        );
    } else {
        reporter.phase_start(SyncPhase::PushingCatalog, Some(0), None, None);
    }
    loop {
        reporter.check_cancelled()?;
        let outbox = ctx.store.pending_outbox()?;
        if outbox.is_empty() {
            break;
        }
        let total_target = initial_total.max(pushed_mutations + outbox.len());

        let batch_idempotency_key = outbox[0].idempotency_key;
        let all_outbox_ids: Vec<i64> = outbox.iter().map(|item| item.outbox_id).collect();
        let mutations: Vec<MutationItem> = outbox
            .iter()
            .map(|item| MutationItem {
                entity_type: item.entity_type,
                entity_id: item.entity_id.clone(),
                op: item.op,
                base_version: item.base_version,
                payload: item.payload.clone(),
            })
            .collect();

        let req = CatalogMutationsRequest {
            idempotency_key: batch_idempotency_key,
            mutations,
        };

        match remote.push_catalog_mutations(&req).await {
            Ok(PushMutationsOutcome::Applied(committed)) => {
                let applied_keys: HashSet<(CatalogEntityType, &str)> = committed
                    .applied
                    .iter()
                    .map(|a| (a.entity_type, a.entity_id.as_str()))
                    .collect();
                let committed_ids: Vec<i64> = outbox
                    .iter()
                    .filter(|item| {
                        applied_keys.contains(&(item.entity_type, item.entity_id.as_str()))
                    })
                    .map(|item| item.outbox_id)
                    .collect();

                if committed_ids.is_empty() {
                    break;
                }
                pushed_mutations += committed_ids.len();
                ctx.store.remove_outbox_items(&committed_ids)?;
                reporter.phase_progress(
                    SyncPhase::PushingCatalog,
                    pushed_mutations.min(total_target),
                    Some(total_target),
                    0,
                    None,
                    Some(format!(
                        "Committed {pushed_mutations}/{total_target} mutation(s)"
                    )),
                );
            }
            Ok(PushMutationsOutcome::CaseCollision { message, collision }) => {
                if collision_retries < 5 {
                    collision_retries += 1;
                    let latest = pull_deltas(ctx.store, remote).await?;
                    collision_pulled_deltas += latest.len();
                    materialize_pulled_deltas(ctx, &latest)?;
                    resolve_case_collision_in_outbox(ctx, collision.as_ref())?;
                    continue;
                }

                let err = conflict_error("case_collision", &message);
                ctx.store
                    .record_outbox_error(&all_outbox_ids, &err.to_string())?;
                return Err(err);
            }
            Err(err) => {
                ctx.store
                    .record_outbox_error(&all_outbox_ids, &err.to_string())?;
                return Err(err);
            }
        }
    }

    let final_total = initial_total.max(pushed_mutations);
    reporter.phase_done(
        SyncPhase::PushingCatalog,
        pushed_mutations,
        Some(final_total),
        0,
        None,
    );
    Ok((pushed_mutations, collision_pulled_deltas))
}

fn resolve_case_collision_in_outbox(
    ctx: &mut SyncDiskContext<'_>,
    collision: Option<&CollisionErrorDetails>,
) -> Result<(), CoreError> {
    let SyncDiskContext {
        store,
        library_root,
        fs_ops,
        deferred_count,
        warnings,
    } = ctx;

    store.with_tx(|conn| {
        let mut active_playlists_ci: HashMap<String, Uuid> = HashMap::new();
        {
            let mut stmt =
                conn.prepare("SELECT playlist_id, name FROM playlists WHERE deleted_at IS NULL")?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (id, name) = row?;
                active_playlists_ci.insert(name.to_lowercase(), Uuid::parse_str(&id)?);
            }
        }

        let mut active_tracks_ci: HashMap<String, Uuid> = HashMap::new();
        {
            let mut stmt = conn.prepare(
                "SELECT track_id, canonical_filename FROM tracks WHERE deleted_at IS NULL",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (id, name) = row?;
                active_tracks_ci.insert(name.to_lowercase(), Uuid::parse_str(&id)?);
            }
        }

        let outbox = read_pending_outbox(conn)?;
        let mut resolved_target_in_outbox = false;

        for item in &outbox {
            match item.entity_type {
                CatalogEntityType::Playlist => {
                    let mut playlist: Playlist = serde_json::from_value(item.payload.clone())?;
                    let is_targeted = collision.is_some_and(|c| {
                        c.entity_type == CatalogEntityType::Playlist
                            && c.entity_id == item.entity_id
                    });
                    if is_targeted {
                        resolved_target_in_outbox = true;
                    }
                    let collides_in_catalog = active_playlists_ci
                        .get(&playlist.name.to_lowercase())
                        .is_some_and(|&id| id != playlist.playlist_id);
                    if !is_targeted && !collides_in_catalog {
                        continue;
                    }

                    let old_name = playlist.name.clone();
                    let disambig = disambiguate_playlist_name(&old_name, |cand| {
                        active_playlists_ci
                            .get(cand)
                            .is_some_and(|&id| id != playlist.playlist_id)
                    });
                    if disambig == old_name {
                        continue;
                    }

                    let from_dir = library_root.join(&old_name);
                    let to_dir = library_root.join(&disambig);
                    if from_dir.exists() && !to_dir.exists() {
                        let (res, attempts) = retry_on_sharing_violation(*fs_ops, || {
                            fs_ops.rename_dir(&from_dir, &to_dir)
                        });
                        match res {
                            Ok(()) => {
                                update_local_files_for_dir_rename(conn, &old_name, &disambig)?;
                            }
                            Err(err) if fs_ops.is_sharing_violation(&err) => {
                                enqueue_pending_fs_op_tx(
                                    conn,
                                    &PendingFsOpPayload::RenameDir {
                                        from_name: old_name.clone(),
                                        to_name: disambig.clone(),
                                    },
                                    attempts as i64,
                                    &err.to_string(),
                                    &Utc::now().to_rfc3339(),
                                )?;
                                *deferred_count += 1;
                            }
                            Err(err) => return Err(err.into()),
                        }
                    }

                    active_playlists_ci.insert(disambig.to_lowercase(), playlist.playlist_id);
                    playlist.name = disambig.clone();
                    conn.execute(
                        "UPDATE sync_outbox SET payload_json = ?2 WHERE outbox_id = ?1",
                        params![item.outbox_id, serde_json::to_string(&playlist)?],
                    )?;
                    warnings.push(format!(
                        "Disambiguated colliding Playlist '{}' -> '{}'",
                        old_name, disambig
                    ));
                }
                CatalogEntityType::Track => {
                    let mut track: Track = serde_json::from_value(item.payload.clone())?;
                    let is_targeted = collision.is_some_and(|c| {
                        c.entity_type == CatalogEntityType::Track && c.entity_id == item.entity_id
                    });
                    if is_targeted {
                        resolved_target_in_outbox = true;
                    }
                    let collides_in_catalog = active_tracks_ci
                        .get(&track.canonical_filename.to_lowercase())
                        .is_some_and(|&id| id != track.track_id);
                    if !is_targeted && !collides_in_catalog {
                        continue;
                    }

                    let old_name = track.canonical_filename.clone();
                    let disambig = disambiguate_canonical_filename(&old_name, |cand| {
                        active_tracks_ci
                            .get(cand)
                            .is_some_and(|&id| id != track.track_id)
                    });
                    if disambig == old_name {
                        continue;
                    }

                    rename_local_files_for_track_collision(
                        conn,
                        library_root,
                        &track,
                        &disambig,
                        *fs_ops,
                        deferred_count,
                    )?;

                    active_tracks_ci.insert(disambig.to_lowercase(), track.track_id);
                    track.canonical_filename = disambig.clone();
                    conn.execute(
                        "UPDATE sync_outbox SET payload_json = ?2 WHERE outbox_id = ?1",
                        params![item.outbox_id, serde_json::to_string(&track)?],
                    )?;
                    conn.execute(
                        "UPDATE tracks SET canonical_filename = ?2 WHERE track_id = ?1",
                        params![track.track_id.to_string(), disambig],
                    )?;
                    warnings.push(format!(
                        "Disambiguated colliding Canonical Filename '{}' -> '{}'",
                        old_name, disambig
                    ));
                }
                _ => {}
            }
        }

        // If an indirect TrackTag or PlaylistMembership resurrection hit `case_collision` on a
        // tombstoned Track or Playlist whose name was reused, disambiguate and prepend a Resurrect op.
        if !resolved_target_in_outbox && let Some(c) = collision {
            match c.entity_type {
                CatalogEntityType::Track => {
                    if let Ok(track_id) = Uuid::parse_str(&c.entity_id)
                        && let Some(mut track) = load_track_from_conn(conn, track_id)?
                    {
                        let old_name = track.canonical_filename.clone();
                        let disambig = disambiguate_canonical_filename(&old_name, |cand| {
                            active_tracks_ci.get(cand).is_some_and(|&id| id != track_id)
                        });
                        if disambig != old_name {
                            rename_local_files_for_track_collision(
                                conn,
                                library_root,
                                &track,
                                &disambig,
                                *fs_ops,
                                deferred_count,
                            )?;
                            let base_version = track.version;
                            let now = Utc::now();
                            track.canonical_filename = disambig.clone();
                            track.filename_edited_at = now;
                            track.deleted_at = None;
                            track.deleted_by = None;
                            conn.execute(
                                "UPDATE tracks
                                 SET canonical_filename = ?2,
                                     filename_edited_at = ?3,
                                     deleted_at = NULL,
                                     deleted_by = NULL
                                 WHERE track_id = ?1",
                                params![c.entity_id, disambig, now.to_rfc3339()],
                            )?;
                            prepend_resurrect_outbox(
                                conn,
                                CatalogEntityType::Track,
                                &c.entity_id,
                                base_version,
                                &track,
                            )?;
                            warnings.push(format!(
                                "Disambiguated resurrected Canonical Filename '{}' -> '{}'",
                                old_name, disambig
                            ));
                        }
                    }
                }
                CatalogEntityType::Playlist => {
                    if let Ok(playlist_id) = Uuid::parse_str(&c.entity_id)
                        && let Some(mut playlist) = load_playlist_from_conn(conn, playlist_id)?
                    {
                        let old_name = playlist.name.clone();
                        let disambig = disambiguate_playlist_name(&old_name, |cand| {
                            active_playlists_ci
                                .get(cand)
                                .is_some_and(|&id| id != playlist_id)
                        });
                        if disambig != old_name {
                            let from_dir = library_root.join(&old_name);
                            let to_dir = library_root.join(&disambig);
                            if from_dir.exists() && !to_dir.exists() {
                                let (res, attempts) = retry_on_sharing_violation(*fs_ops, || {
                                    fs_ops.rename_dir(&from_dir, &to_dir)
                                });
                                match res {
                                    Ok(()) => {
                                        update_local_files_for_dir_rename(
                                            conn, &old_name, &disambig,
                                        )?;
                                    }
                                    Err(err) if fs_ops.is_sharing_violation(&err) => {
                                        enqueue_pending_fs_op_tx(
                                            conn,
                                            &PendingFsOpPayload::RenameDir {
                                                from_name: old_name.clone(),
                                                to_name: disambig.clone(),
                                            },
                                            attempts as i64,
                                            &err.to_string(),
                                            &Utc::now().to_rfc3339(),
                                        )?;
                                        *deferred_count += 1;
                                    }
                                    Err(err) => return Err(err.into()),
                                }
                            }
                            let base_version = playlist.version;
                            let now = Utc::now();
                            playlist.name = disambig.clone();
                            playlist.name_edited_at = now;
                            playlist.deleted_at = None;
                            playlist.deleted_by = None;
                            conn.execute(
                                "UPDATE playlists
                                 SET name = ?2,
                                     name_edited_at = ?3,
                                     deleted_at = NULL,
                                     deleted_by = NULL
                                 WHERE playlist_id = ?1",
                                params![c.entity_id, disambig, now.to_rfc3339()],
                            )?;
                            prepend_resurrect_outbox(
                                conn,
                                CatalogEntityType::Playlist,
                                &c.entity_id,
                                base_version,
                                &playlist,
                            )?;
                            warnings.push(format!(
                                "Disambiguated resurrected Playlist '{}' -> '{}'",
                                old_name, disambig
                            ));
                        }
                    }
                }
                _ => {}
            }
        }

        if let Some(first) = outbox.first() {
            conn.execute(
                "UPDATE sync_outbox SET idempotency_key = ?2 WHERE outbox_id = ?1",
                params![first.outbox_id, Uuid::new_v4().to_string()],
            )?;
        }

        Ok(())
    })
}

fn rename_local_files_for_track_collision(
    conn: &Connection,
    library_root: &Path,
    track: &Track,
    new_filename: &str,
    fs_ops: &dyn FsOps,
    deferred_count: &mut usize,
) -> Result<(), CoreError> {
    let mut stmt = conn.prepare(
        "SELECT relative_path, playlist_name
         FROM local_files
         WHERE codec = ?1 AND stream_hash = ?2",
    )?;
    let rows = stmt.query_map(params![track.codec, track.stream_hash], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut matches = Vec::new();
    for row in rows {
        matches.push(row?);
    }
    drop(stmt);

    for (old_rel, playlist_name) in matches {
        let from_path = library_root.join(&old_rel);
        let to_rel = format!("{playlist_name}/{new_filename}");
        let to_path = library_root.join(&to_rel);
        if !can_rename_target(&from_path, &to_path) {
            continue;
        }
        let (res, attempts) = rename_path_with_retry(fs_ops, &from_path, &to_path, false);
        match res {
            Ok(()) => {
                conn.execute(
                    "UPDATE local_files
                     SET relative_path = ?2, filename = ?3
                     WHERE relative_path = ?1",
                    params![old_rel, to_rel, new_filename],
                )?;
            }
            Err(err) if fs_ops.is_sharing_violation(&err) => {
                enqueue_pending_fs_op_tx(
                    conn,
                    &PendingFsOpPayload::RenameFile {
                        from_relative_path: old_rel,
                        to_relative_path: to_rel,
                        track_id: Some(track.track_id),
                    },
                    attempts as i64,
                    &err.to_string(),
                    &Utc::now().to_rfc3339(),
                )?;
                *deferred_count += 1;
            }
            Err(err) => return Err(err.into()),
        }
    }
    Ok(())
}

fn load_playlist_from_conn(
    conn: &Connection,
    playlist_id: Uuid,
) -> Result<Option<Playlist>, CoreError> {
    let row = conn
        .query_row(
            "SELECT playlist_id, name, name_edited_at, name_edited_by, version, deleted_at, deleted_by
             FROM playlists WHERE playlist_id = ?1",
            params![playlist_id.to_string()],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, Option<String>>(5)?,
                    r.get::<_, Option<String>>(6)?,
                ))
            },
        )
        .optional()?;
    let Some((id, name, edited_at, edited_by, version, deleted_at, deleted_by)) = row else {
        return Ok(None);
    };
    Ok(Some(Playlist {
        playlist_id: Uuid::parse_str(&id)?,
        name,
        name_edited_at: parse_dt(&edited_at)?,
        name_edited_by: Uuid::parse_str(&edited_by)?,
        version,
        deleted_at: deleted_at.as_deref().map(parse_dt).transpose()?,
        deleted_by: deleted_by.as_deref().map(Uuid::parse_str).transpose()?,
    }))
}

fn prepend_resurrect_outbox<T: serde::Serialize>(
    conn: &Connection,
    entity_type: CatalogEntityType,
    entity_id: &str,
    base_version: i64,
    payload: &T,
) -> Result<(), CoreError> {
    let min_id: i64 = conn.query_row(
        "SELECT COALESCE(MIN(outbox_id), 1) - 1 FROM sync_outbox",
        [],
        |r| r.get(0),
    )?;
    conn.execute(
        "INSERT INTO sync_outbox (
            outbox_id, entity_type, entity_id, op, base_version, payload_json, idempotency_key, created_at
         ) VALUES (?1, ?2, ?3, 'resurrect', ?4, ?5, ?6, ?7)",
        params![
            min_id,
            entity_type.as_str(),
            entity_id,
            base_version,
            serde_json::to_string(payload)?,
            Uuid::new_v4().to_string(),
            Utc::now().to_rfc3339(),
        ],
    )?;
    Ok(())
}
