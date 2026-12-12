use super::walk::ScannedEntry;
use crate::audio::EMBEDDED_TAG_FIELDS;
use crate::domain::{
    CatalogEntityType, CoverArtBlob, MutationOp, PendingFsOpKind, PendingFsOpPayload, Playlist,
    PlaylistMembership, Track, TrackTag,
};
use crate::error::CoreError;
use crate::store::{read_pending_outbox, upsert_local_cover_art};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

pub(super) struct TrackIdentityEntry {
    pub(super) track_id: Uuid,
    pub(super) canonical_filename: String,
    pub(super) in_catalog: bool,
}

pub(super) type TrackIdentityMap = HashMap<(String, String), TrackIdentityEntry>;

#[derive(Clone)]
pub(super) struct TrackTagState {
    pub(super) value: Option<String>,
    pub(super) version: i64,
    pub(super) timestamp_ns: i64,
    pub(super) edited_at: DateTime<Utc>,
    pub(super) edited_by: Uuid,
}

pub(super) struct KnownCatalogState {
    pub(super) playlist_ids: HashMap<String, (Uuid, String)>,
    pub(super) outbox_colliding_playlists_ci: HashSet<String>,
    pub(super) track_ids: TrackIdentityMap,
    pub(super) active_filenames_ci: HashSet<String>,
    pub(super) membership_keys: HashSet<(Uuid, Uuid)>,
    pub(super) track_tags: HashMap<(Uuid, String), TrackTagState>,
    pub(super) track_fallback_mtime_ns: HashMap<Uuid, i64>,
    pub(super) cover_arts: HashSet<String>,
}

pub(super) struct LockedPaths {
    pub(super) files: HashSet<String>,
    pub(super) target_files: HashSet<String>,
    pub(super) dirs: HashSet<String>,
    pub(super) target_dirs: HashSet<String>,
}

pub(super) fn catalog_has_embedded_tags(
    track_tags: &HashMap<(Uuid, String), TrackTagState>,
    track_id: Uuid,
) -> bool {
    EMBEDDED_TAG_FIELDS.iter().any(|&field| {
        track_tags
            .get(&(track_id, field.to_string()))
            .is_some_and(|st| st.value.is_some())
    })
}

pub(super) fn get_local_tags_digest(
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

pub(super) fn is_cached_unchanged(
    conn: &Connection,
    entry: &ScannedEntry,
) -> Result<bool, CoreError> {
    let existing: Option<(i64, i64)> = conn
        .query_row(
            "SELECT file_size, mtime_ns FROM local_files WHERE relative_path = ?1",
            params![entry.relative_path],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    Ok(existing == Some((entry.file_size, entry.mtime_ns)))
}

pub(super) fn load_locked_paths(conn: &Connection) -> Result<LockedPaths, CoreError> {
    let mut files = HashSet::new();
    let mut target_files = HashSet::new();
    let mut dirs = HashSet::new();
    let mut target_dirs = HashSet::new();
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
                PendingFsOpPayload::WriteTags { relative_path, .. }
                | PendingFsOpPayload::DeleteFile { relative_path, .. } => {
                    files.insert(relative_path);
                }
                PendingFsOpPayload::RenameFile {
                    from_relative_path,
                    to_relative_path,
                    ..
                } => {
                    files.insert(from_relative_path);
                    target_files.insert(to_relative_path);
                }
                PendingFsOpPayload::MoveToTrash {
                    from_relative_path, ..
                } => {
                    files.insert(from_relative_path);
                }
                PendingFsOpPayload::RenameDir { from_name, to_name } => {
                    dirs.insert(from_name);
                    target_dirs.insert(to_name);
                }
            }
        }
    }
    Ok(LockedPaths {
        files,
        target_files,
        dirs,
        target_dirs,
    })
}

pub(super) fn load_known_state(conn: &Connection) -> Result<KnownCatalogState, CoreError> {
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
                        .and_modify(|entry| {
                            entry.canonical_filename = t.canonical_filename.clone();
                        })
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
            CatalogEntityType::SyncConflict | CatalogEntityType::DuplicateIgnore => {}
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
