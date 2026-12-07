use crate::domain::{
    CatalogEntityType, MutationOp, Playlist, PlaylistMembership, ScanSummary, Track,
};
use crate::error::CoreError;
use crate::store::{LocalStore, get_kv, read_pending_outbox, set_kv};
use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use uuid::Uuid;

struct TrackIdentityEntry {
    track_id: Uuid,
    in_catalog: bool,
}

type TrackIdentityMap = HashMap<(String, String), TrackIdentityEntry>;

struct FlacStreamInfo {
    stream_hash: String,
    duration_ms: Option<i64>,
    sample_rate_hz: Option<i32>,
    channels: Option<i16>,
    bit_depth: Option<i16>,
}

struct ScannedEntry {
    relative_path: String,
    playlist_name: String,
    filename: String,
    file_path: PathBuf,
    file_size: i64,
    mtime_ns: i64,
}

/// Scans `<Library Root>/<Playlist>/<Track>` FLAC entries and enqueues pending mutations.
pub fn scan_library(store: &LocalStore, library_root: &Path) -> Result<ScanSummary, CoreError> {
    let device_id = store.get_device_id()?.ok_or(CoreError::NotInitialized)?;
    let entries = collect_flat_flac_entries(library_root)?;

    store.with_tx(|conn| {
        let next_scan_id = get_kv(conn, "scan_counter")?
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0)
            + 1;
        set_kv(conn, "scan_counter", &next_scan_id.to_string())?;

        let mut playlist_ids = load_known_playlist_ids(conn)?;
        let mut track_ids = load_known_track_ids(conn)?;
        let mut membership_keys = load_known_membership_keys(conn)?;

        let mut summary = ScanSummary::default();

        for entry in entries {
            summary.scanned_files += 1;

            if is_cached_unchanged(conn, &entry)? {
                conn.execute(
                    "UPDATE local_files SET last_seen_scan_id = ?1 WHERE relative_path = ?2",
                    params![next_scan_id, entry.relative_path],
                )?;
                summary.skipped_cached += 1;
                continue;
            }

            let info = read_flac_stream_info(&entry.file_path)?;
            summary.hashed_files += 1;
            let now = Utc::now();

            let playlist_key = entry.playlist_name.to_lowercase();
            let playlist_id = if let Some(&id) = playlist_ids.get(&playlist_key) {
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
                playlist_ids.insert(playlist_key, id);
                summary.enqueued_mutations += 1;
                id
            };

            let track_key = ("flac".to_string(), info.stream_hash.clone());
            let (track_id, track_in_catalog) = if let Some(existing) = track_ids.get(&track_key) {
                (existing.track_id, existing.in_catalog)
            } else {
                let id = Uuid::new_v4();
                let track = Track {
                    track_id: id,
                    codec: "flac".to_string(),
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
                track_ids.insert(
                    track_key,
                    TrackIdentityEntry {
                        track_id: id,
                        in_catalog: false,
                    },
                );
                summary.enqueued_mutations += 1;
                (id, false)
            };

            if membership_keys.insert((playlist_id, track_id)) {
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
                    codec, stream_hash, track_id, last_seen_scan_id
                 ) VALUES (?1, ?2, ?3, ?4, ?5, 'flac', ?6, ?7, ?8)
                 ON CONFLICT(relative_path) DO UPDATE SET
                    playlist_name = excluded.playlist_name,
                    filename = excluded.filename,
                    file_size = excluded.file_size,
                    mtime_ns = excluded.mtime_ns,
                    codec = excluded.codec,
                    stream_hash = excluded.stream_hash,
                    track_id = excluded.track_id,
                    last_seen_scan_id = excluded.last_seen_scan_id",
                params![
                    entry.relative_path,
                    entry.playlist_name,
                    entry.filename,
                    entry.file_size,
                    entry.mtime_ns,
                    info.stream_hash,
                    fk_track_id,
                    next_scan_id,
                ],
            )?;
        }

        Ok(summary)
    })
}

fn collect_flat_flac_entries(library_root: &Path) -> Result<Vec<ScannedEntry>, CoreError> {
    if !library_root.exists() {
        return Ok(Vec::new());
    }

    let mut playlist_dirs: Vec<(String, PathBuf)> = Vec::new();
    for entry in fs::read_dir(library_root)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        if entry.file_type()?.is_dir() {
            playlist_dirs.push((name, entry.path()));
        }
    }
    playlist_dirs.sort_by(|a, b| a.0.cmp(&b.0));

    let mut results = Vec::new();
    for (playlist_name, playlist_path) in playlist_dirs {
        let mut files: Vec<(String, PathBuf)> = Vec::new();
        for entry in fs::read_dir(&playlist_path)? {
            let entry = entry?;
            let filename = entry.file_name().to_string_lossy().to_string();
            if filename.starts_with('.') || !entry.file_type()?.is_file() {
                continue;
            }
            let is_flac = entry
                .path()
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("flac"));
            if is_flac {
                files.push((filename, entry.path()));
            }
        }
        files.sort_by(|a, b| a.0.cmp(&b.0));

        for (filename, file_path) in files {
            let meta = fs::metadata(&file_path)?;
            let file_size = meta.len() as i64;
            let mtime_ns = meta
                .modified()?
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos() as i64)
                .unwrap_or(0);
            results.push(ScannedEntry {
                relative_path: format!("{playlist_name}/{filename}"),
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

fn read_flac_stream_info(path: &Path) -> Result<FlacStreamInfo, CoreError> {
    let tag = metaflac::Tag::read_from_path(path).map_err(|err| CoreError::FlacParse {
        path: path.to_path_buf(),
        message: err.to_string(),
    })?;

    let stream_info = tag
        .get_blocks(metaflac::BlockType::StreamInfo)
        .find_map(|block| match block {
            metaflac::Block::StreamInfo(info) => Some(info),
            _ => None,
        })
        .ok_or_else(|| CoreError::FlacParse {
            path: path.to_path_buf(),
            message: "missing STREAMINFO block".to_string(),
        })?;

    if !stream_info.md5.iter().any(|&b| b != 0) {
        return Err(CoreError::ZeroStreamInfoMd5 {
            path: path.to_path_buf(),
        });
    }

    let duration_ms = if stream_info.sample_rate > 0 && stream_info.total_samples > 0 {
        Some(((stream_info.total_samples as u128 * 1000) / stream_info.sample_rate as u128) as i64)
    } else {
        None
    };

    Ok(FlacStreamInfo {
        stream_hash: hex::encode(&stream_info.md5),
        duration_ms,
        sample_rate_hz: Some(stream_info.sample_rate as i32),
        channels: Some(stream_info.num_channels as i16),
        bit_depth: Some(stream_info.bits_per_sample as i16),
    })
}

fn load_known_playlist_ids(conn: &Connection) -> Result<HashMap<String, Uuid>, CoreError> {
    let mut map = HashMap::new();
    let mut stmt = conn.prepare(
        "SELECT playlist_id, name FROM playlists WHERE deleted_at IS NULL",
    )?;
    let rows = stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?;
    for row in rows {
        let (id, name) = row?;
        map.insert(name.to_lowercase(), Uuid::parse_str(&id)?);
    }

    for item in read_pending_outbox(conn)? {
        if item.entity_type == CatalogEntityType::Playlist
            && item.op == MutationOp::Upsert
            && let Ok(p) = serde_json::from_value::<Playlist>(item.payload)
        {
            map.entry(p.name.to_lowercase()).or_insert(p.playlist_id);
        }
    }
    Ok(map)
}

fn load_known_track_ids(conn: &Connection) -> Result<TrackIdentityMap, CoreError> {
    let mut map = HashMap::new();
    let mut stmt = conn.prepare(
        "SELECT track_id, codec, stream_hash FROM tracks",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })?;
    for row in rows {
        let (id, codec, hash) = row?;
        map.insert(
            (codec, hash),
            TrackIdentityEntry {
                track_id: Uuid::parse_str(&id)?,
                in_catalog: true,
            },
        );
    }

    for item in read_pending_outbox(conn)? {
        if item.entity_type == CatalogEntityType::Track
            && item.op == MutationOp::Upsert
            && let Ok(t) = serde_json::from_value::<Track>(item.payload)
        {
            map.entry((t.codec, t.stream_hash))
                .or_insert(TrackIdentityEntry {
                    track_id: t.track_id,
                    in_catalog: false,
                });
        }
    }
    Ok(map)
}

fn load_known_membership_keys(conn: &Connection) -> Result<HashSet<(Uuid, Uuid)>, CoreError> {
    let mut set = HashSet::new();
    let mut stmt = conn.prepare(
        "SELECT playlist_id, track_id FROM playlist_memberships WHERE deleted_at IS NULL",
    )?;
    let rows = stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?;
    for row in rows {
        let (pid, tid) = row?;
        set.insert((Uuid::parse_str(&pid)?, Uuid::parse_str(&tid)?));
    }

    for item in read_pending_outbox(conn)? {
        if item.entity_type == CatalogEntityType::PlaylistMembership
            && item.op == MutationOp::Upsert
            && let Ok(m) = serde_json::from_value::<PlaylistMembership>(item.payload)
        {
            set.insert((m.playlist_id, m.track_id));
        }
    }
    Ok(set)
}

fn enqueue_outbox(
    conn: &Connection,
    entity_type: CatalogEntityType,
    entity_id: &str,
    op: MutationOp,
    base_version: i64,
    payload: serde_json::Value,
    created_at: chrono::DateTime<Utc>,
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
