use crate::audio::{
    EMBEDDED_TAG_FIELDS, EmbeddedTags, inspect_audio_file, is_supported_audio_file,
};
use crate::domain::{
    CatalogEntityType, ConflictKind, CoverArtBlob, DivergenceWinner, MutationOp, PendingFsOpKind,
    PendingFsOpPayload, Playlist, PlaylistMembership, ScanSummary, SyncConflict, Track, TrackTag,
    truncate_utc_micros,
};
use crate::error::CoreError;
use crate::fs_ops::{FsOps, RealFsOps, can_rename_target, rename_path_with_retry};
use crate::sanitize::{
    disambiguate_canonical_filename, disambiguate_playlist_name, sanitize_canonical_filename,
    sanitize_playlist_name,
};
use crate::store::{
    LocalStore, cache_cover_art_tx, enqueue_pending_fs_op_tx, get_kv, read_pending_outbox, set_kv,
    upsert_local_cover_art, upsert_local_sync_conflict,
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

#[derive(Clone)]
struct TrackTagState {
    value: Option<String>,
    version: i64,
    timestamp_ns: i64,
    edited_at: DateTime<Utc>,
    edited_by: Uuid,
}

struct KnownCatalogState {
    playlist_ids: HashMap<String, (Uuid, String)>,
    outbox_colliding_playlists_ci: HashSet<String>,
    track_ids: TrackIdentityMap,
    active_filenames_ci: HashSet<String>,
    membership_keys: HashSet<(Uuid, Uuid)>,
    track_tags: HashMap<(Uuid, String), TrackTagState>,
    track_fallback_mtime_ns: HashMap<Uuid, i64>,
    cover_arts: HashSet<String>,
}

struct LockedPaths {
    files: HashSet<String>,
    dirs: HashSet<String>,
}

struct ScannedEntry {
    relative_path: String,
    playlist_name: String,
    filename: String,
    file_path: PathBuf,
    file_size: i64,
    mtime_ns: i64,
}

enum RenameOutcome {
    Renamed,
    Deferred,
}

struct TagDiffContext<'a> {
    conn: &'a Connection,
    library_root: &'a Path,
    device_id: Uuid,
    now: DateTime<Utc>,
    known: &'a mut KnownCatalogState,
    summary: &'a mut ScanSummary,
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

        for mut entry in entries {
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

        Ok((summary, tracks_needing_catalog_tags, diverged_tracks))
    })
}

fn catalog_has_embedded_tags(
    track_tags: &HashMap<(Uuid, String), TrackTagState>,
    track_id: Uuid,
) -> bool {
    EMBEDDED_TAG_FIELDS.iter().any(|&field| {
        track_tags
            .get(&(track_id, field.to_string()))
            .is_some_and(|st| st.value.is_some())
    })
}

fn collect_and_sanitize_entries(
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

fn rename_file_or_defer(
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

pub(crate) fn mtime_ns_to_utc(mtime_ns: i64, fallback: DateTime<Utc>) -> DateTime<Utc> {
    if mtime_ns > 0
        && let Some(dt) = DateTime::from_timestamp_micros(mtime_ns.div_euclid(1_000))
    {
        return dt;
    }
    truncate_utc_micros(fallback)
}

pub(crate) struct DivergenceCandidate<'a> {
    pub value: Option<&'a str>,
    pub timestamp_ns: i64,
    pub edited_at: DateTime<Utc>,
    pub device_id: Uuid,
}

pub(crate) fn normalize_divergence_value(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|s| !s.is_empty())
}

/// Picks the deterministic `initial_divergence` winner:
/// non-empty value preferred, then newest timestamp (`mtime_ns`), then device/value tie-break.
pub(crate) fn resolve_initial_divergence_winner(
    existing: &DivergenceCandidate<'_>,
    incoming: &DivergenceCandidate<'_>,
) -> DivergenceWinner {
    let ex_val = normalize_divergence_value(existing.value);
    let in_val = normalize_divergence_value(incoming.value);
    if in_val.is_some() != ex_val.is_some() {
        return if in_val.is_some() {
            DivergenceWinner::Incoming
        } else {
            DivergenceWinner::Existing
        };
    }
    if incoming.timestamp_ns != existing.timestamp_ns {
        return if incoming.timestamp_ns > existing.timestamp_ns {
            DivergenceWinner::Incoming
        } else {
            DivergenceWinner::Existing
        };
    }
    if incoming.edited_at != existing.edited_at {
        return if incoming.edited_at > existing.edited_at {
            DivergenceWinner::Incoming
        } else {
            DivergenceWinner::Existing
        };
    }
    let in_dev = incoming.device_id.to_string();
    let ex_dev = existing.device_id.to_string();
    if in_dev != ex_dev {
        return if in_dev > ex_dev {
            DivergenceWinner::Incoming
        } else {
            DivergenceWinner::Existing
        };
    }
    if in_val.unwrap_or("") > ex_val.unwrap_or("") {
        DivergenceWinner::Incoming
    } else {
        DivergenceWinner::Existing
    }
}

pub(crate) fn build_initial_divergence_conflict(
    track_id: Uuid,
    field_name: &str,
    winner: &DivergenceCandidate<'_>,
    loser: &DivergenceCandidate<'_>,
    created_at: DateTime<Utc>,
) -> SyncConflict {
    SyncConflict {
        conflict_id: Uuid::new_v4(),
        conflict_kind: ConflictKind::InitialDivergence,
        entity_type: CatalogEntityType::TrackTag,
        entity_id: format!("{track_id}:{field_name}"),
        track_id: Some(track_id),
        playlist_id: None,
        field_name: field_name.to_string(),
        winning_value: normalize_divergence_value(winner.value).map(str::to_string),
        winning_edited_at: Some(truncate_utc_micros(winner.edited_at)),
        winning_device_id: Some(winner.device_id),
        losing_value: normalize_divergence_value(loser.value).map(str::to_string),
        losing_edited_at: Some(truncate_utc_micros(loser.edited_at)),
        losing_device_id: Some(loser.device_id),
        created_at: truncate_utc_micros(created_at),
        resolved_at: None,
        resolution: None,
        resolved_by: None,
    }
}

pub(crate) fn coalesce_track_tag_outbox(
    conn: &Connection,
    tag: &TrackTag,
    base_version: i64,
    now: DateTime<Utc>,
) -> Result<(), CoreError> {
    let entity_id = format!("{}:{}", tag.track_id, tag.field_name);
    let payload_json = serde_json::to_string(tag)?;
    let updated = conn.execute(
        "UPDATE sync_outbox
         SET payload_json = ?2, created_at = ?3
         WHERE entity_type = 'track_tag' AND entity_id = ?1",
        params![entity_id, payload_json, now.to_rfc3339()],
    )?;
    if updated == 0 {
        enqueue_outbox(
            conn,
            CatalogEntityType::TrackTag,
            &entity_id,
            MutationOp::Upsert,
            base_version,
            serde_json::to_value(tag)?,
            now,
        )?;
    }
    Ok(())
}

fn cache_and_enqueue_cover_art(
    ctx: &mut TagDiffContext<'_>,
    tags: &EmbeddedTags,
) -> Result<(), CoreError> {
    if let Some(art) = &tags.cover_art
        && ctx.known.cover_arts.insert(art.art_hash.clone())
    {
        cache_cover_art_tx(ctx.conn, ctx.library_root, art)?;
        let art_blob = CoverArtBlob {
            art_hash: art.art_hash.clone(),
            mime_type: art.mime_type.clone(),
            byte_size: art.bytes.len() as i64,
            r2_key: None,
            created_at: ctx.now,
        };
        enqueue_outbox(
            ctx.conn,
            CatalogEntityType::CoverArt,
            &art.art_hash,
            MutationOp::Upsert,
            0,
            serde_json::to_value(&art_blob)?,
            ctx.now,
        )?;
        ctx.summary.enqueued_mutations += 1;
    }
    Ok(())
}

fn enqueue_tag_diffs(
    ctx: &mut TagDiffContext<'_>,
    track_id: Uuid,
    tags: &EmbeddedTags,
    entry_mtime_ns: i64,
    adopt_clears: bool,
) -> Result<usize, CoreError> {
    let mut enqueued = 0usize;
    cache_and_enqueue_cover_art(ctx, tags)?;

    for (field_name, new_val) in tags.to_field_pairs() {
        debug_assert!(EMBEDDED_TAG_FIELDS.contains(&field_name));
        let key = (track_id, field_name.to_string());
        let existing = ctx.known.track_tags.get(&key).cloned();
        let (existing_val, base_version) = existing
            .map(|st| (st.value, st.version))
            .unwrap_or((None, 0));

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
            edited_at: ctx.now,
            edited_by: ctx.device_id,
            version: base_version,
        };
        coalesce_track_tag_outbox(ctx.conn, &payload, base_version, ctx.now)?;
        ctx.known.track_tags.insert(
            key,
            TrackTagState {
                value: new_val,
                version: base_version,
                timestamp_ns: entry_mtime_ns,
                edited_at: ctx.now,
                edited_by: ctx.device_id,
            },
        );
        ctx.summary.enqueued_mutations += 1;
        enqueued += 1;
    }

    Ok(enqueued)
}

fn reconcile_overlapping_track_divergence(
    ctx: &mut TagDiffContext<'_>,
    track_id: Uuid,
    tags: &EmbeddedTags,
    entry_mtime_ns: i64,
) -> Result<bool, CoreError> {
    // Ensure Cover Art from every Playlist entry (even losing) is cached & staged so Revert stays possible.
    cache_and_enqueue_cover_art(ctx, tags)?;

    let fallback_ts = ctx
        .known
        .track_fallback_mtime_ns
        .get(&track_id)
        .copied()
        .unwrap_or(0);
    let incoming_edited_at = mtime_ns_to_utc(entry_mtime_ns, ctx.now);
    let mut any_diverged = false;

    for (field_name, incoming_val) in tags.to_field_pairs() {
        let key = (track_id, field_name.to_string());
        let existing = ctx
            .known
            .track_tags
            .get(&key)
            .cloned()
            .unwrap_or_else(|| TrackTagState {
                value: None,
                version: 0,
                timestamp_ns: fallback_ts,
                edited_at: mtime_ns_to_utc(fallback_ts, ctx.now),
                edited_by: ctx.device_id,
            });

        let ex_norm = normalize_divergence_value(existing.value.as_deref()).map(str::to_string);
        let in_norm = normalize_divergence_value(incoming_val.as_deref()).map(str::to_string);
        if ex_norm == in_norm {
            continue;
        }

        any_diverged = true;
        let existing_cand = DivergenceCandidate {
            value: ex_norm.as_deref(),
            timestamp_ns: existing.timestamp_ns,
            edited_at: existing.edited_at,
            device_id: existing.edited_by,
        };
        let incoming_cand = DivergenceCandidate {
            value: in_norm.as_deref(),
            timestamp_ns: entry_mtime_ns,
            edited_at: incoming_edited_at,
            device_id: ctx.device_id,
        };

        let winner = resolve_initial_divergence_winner(&existing_cand, &incoming_cand);
        let conflict = match winner {
            DivergenceWinner::Incoming => build_initial_divergence_conflict(
                track_id,
                field_name,
                &incoming_cand,
                &existing_cand,
                ctx.now,
            ),
            DivergenceWinner::Existing => build_initial_divergence_conflict(
                track_id,
                field_name,
                &existing_cand,
                &incoming_cand,
                ctx.now,
            ),
        };
        upsert_local_sync_conflict(ctx.conn, &conflict)?;
        enqueue_outbox(
            ctx.conn,
            CatalogEntityType::SyncConflict,
            &conflict.conflict_id.to_string(),
            MutationOp::Upsert,
            0,
            serde_json::to_value(&conflict)?,
            ctx.now,
        )?;
        ctx.summary.enqueued_mutations += 1;

        if winner == DivergenceWinner::Incoming {
            let tag = TrackTag {
                track_id,
                field_name: field_name.to_string(),
                field_value: in_norm.clone(),
                edited_at: ctx.now,
                edited_by: ctx.device_id,
                version: existing.version,
            };
            coalesce_track_tag_outbox(ctx.conn, &tag, existing.version, ctx.now)?;
            if existing.version > 0 {
                // Keep local Catalog mirror consistent until next sync pulls server bump.
                crate::store::upsert_local_track_tag(ctx.conn, &tag)?;
            }
            ctx.known.track_tags.insert(
                key,
                TrackTagState {
                    value: in_norm,
                    version: existing.version,
                    timestamp_ns: entry_mtime_ns,
                    edited_at: ctx.now,
                    edited_by: ctx.device_id,
                },
            );
            ctx.summary.enqueued_mutations += 1;
        }
    }

    Ok(any_diverged)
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

fn load_locked_paths(conn: &Connection) -> Result<LockedPaths, CoreError> {
    let mut files = HashSet::new();
    let mut dirs = HashSet::new();
    let mut stmt = conn.prepare("SELECT op_kind, payload_json FROM pending_fs_ops")?;
    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (kind_raw, raw_payload) = row?;
        if PendingFsOpKind::parse(&kind_raw).is_some()
            && let Ok(payload) = serde_json::from_str::<PendingFsOpPayload>(&raw_payload)
        {
            match payload {
                PendingFsOpPayload::WriteTags { relative_path, .. } => {
                    files.insert(relative_path);
                }
                PendingFsOpPayload::RenameFile {
                    from_relative_path, ..
                } => {
                    files.insert(from_relative_path);
                }
                PendingFsOpPayload::RenameDir { from_name, .. } => {
                    dirs.insert(from_name);
                }
            }
        }
    }
    Ok(LockedPaths { files, dirs })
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
    let mut track_fallback_mtime_ns = HashMap::new();
    let mut stmt = conn.prepare(
        "SELECT track_id, field_name, field_value, edited_at, edited_by, version FROM track_tags",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Option<String>>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, i64>(5)?,
        ))
    })?;
    for row in rows {
        let (tid, field_name, field_value, edited_at_raw, edited_by_raw, version) = row?;
        let tid_uuid = Uuid::parse_str(&tid)?;
        let edited_at = DateTime::parse_from_rfc3339(&edited_at_raw)
            .map(|dt| dt.with_timezone(&Utc))
            .unwrap_or_else(|_| Utc::now());
        let edited_by = Uuid::parse_str(&edited_by_raw)?;
        let ts_ns = edited_at
            .timestamp_nanos_opt()
            .unwrap_or_else(|| edited_at.timestamp_micros().saturating_mul(1_000));
        track_tags.insert(
            (tid_uuid, field_name),
            TrackTagState {
                value: field_value,
                version,
                timestamp_ns: ts_ns,
                edited_at,
                edited_by,
            },
        );
    }

    let mut local_mtime_by_stream: HashMap<(String, String), i64> = HashMap::new();
    let mut stmt = conn.prepare(
        "SELECT codec, stream_hash, MAX(mtime_ns) FROM local_files GROUP BY codec, stream_hash",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
        ))
    })?;
    for row in rows {
        let (codec, hash, mtime_ns) = row?;
        local_mtime_by_stream.insert((codec, hash), mtime_ns);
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
                    if let Some(&mtime_ns) =
                        local_mtime_by_stream.get(&(t.codec.clone(), t.stream_hash.clone()))
                    {
                        track_fallback_mtime_ns.insert(t.track_id, mtime_ns);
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
                    let ts_ns = track_fallback_mtime_ns
                        .get(&tag.track_id)
                        .copied()
                        .unwrap_or_else(|| {
                            tag.edited_at.timestamp_nanos_opt().unwrap_or_else(|| {
                                tag.edited_at.timestamp_micros().saturating_mul(1_000)
                            })
                        });
                    track_tags.insert(
                        (tag.track_id, tag.field_name),
                        TrackTagState {
                            value: tag.field_value,
                            version: item.base_version,
                            timestamp_ns: ts_ns,
                            edited_at: tag.edited_at,
                            edited_by: tag.edited_by,
                        },
                    );
                }
            }
            CatalogEntityType::CoverArt => {
                if let Ok(art) = serde_json::from_value::<CoverArtBlob>(item.payload) {
                    let _ = upsert_local_cover_art(conn, &art);
                    cover_arts.insert(art.art_hash);
                }
            }
            CatalogEntityType::SyncConflict => {}
        }
    }

    Ok(KnownCatalogState {
        playlist_ids,
        outbox_colliding_playlists_ci,
        track_ids,
        active_filenames_ci,
        membership_keys,
        track_tags,
        track_fallback_mtime_ns,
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
