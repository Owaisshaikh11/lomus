use super::{
    LocalStore, delete_local_duplicate_ignore, get_kv, parse_dt, set_kv,
    upsert_local_duplicate_ignore, upsert_local_sync_conflict,
};
use crate::domain::{
    CatalogEntityType, CoverArtBlob, DuplicateIgnore, LocalFileRecord, MutationOp, Playlist,
    PlaylistMembership, SyncConflict, SyncOutboxItem, Track, TrackTag,
};
use crate::error::CoreError;
use crate::protocol::{CatalogDeltaEntry, CatalogSnapshotResponse};
use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

impl LocalStore {
    pub fn pending_outbox(&self) -> Result<Vec<SyncOutboxItem>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        read_pending_outbox(&conn)
    }

    pub fn list_tracks(&self) -> Result<Vec<Track>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        list_tracks_conn(&conn)
    }

    pub fn list_playlists(&self) -> Result<Vec<Playlist>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        list_playlists_conn(&conn)
    }

    pub fn list_playlist_memberships(&self) -> Result<Vec<PlaylistMembership>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        list_playlist_memberships_conn(&conn)
    }

    pub fn list_local_files(&self) -> Result<Vec<LocalFileRecord>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT relative_path, playlist_name, filename, file_size, mtime_ns,
                    codec, stream_hash, track_id, last_tags_digest, last_seen_scan_id
             FROM local_files
             ORDER BY relative_path ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, Option<String>>(7)?,
                row.get::<_, String>(8)?,
                row.get::<_, i64>(9)?,
            ))
        })?;

        let mut files = Vec::new();
        for row in rows {
            let (
                relative_path,
                playlist_name,
                filename,
                file_size,
                mtime_ns,
                codec,
                stream_hash,
                track_id,
                last_tags_digest,
                last_seen_scan_id,
            ) = row?;
            files.push(LocalFileRecord {
                relative_path,
                playlist_name,
                filename,
                file_size,
                mtime_ns,
                codec,
                stream_hash,
                track_id: track_id.as_deref().map(Uuid::parse_str).transpose()?,
                last_tags_digest,
                last_seen_scan_id,
            });
        }
        Ok(files)
    }

    pub fn list_track_tags(&self, track_id: Uuid) -> Result<Vec<TrackTag>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT track_id, field_name, field_value, edited_at, edited_by, version
             FROM track_tags
             WHERE track_id = ?1
             ORDER BY field_name ASC",
        )?;
        map_track_tag_rows(stmt.query(params![track_id.to_string()])?)
    }

    pub fn list_all_track_tags(&self) -> Result<Vec<TrackTag>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        list_all_track_tags_conn(&conn)
    }

    /// Applies pulled **Catalog** deltas and advances `last_pulled_seq` in one transaction.
    pub fn apply_deltas_and_advance_seq(
        &self,
        deltas: &[CatalogDeltaEntry],
        current_seq: i64,
    ) -> Result<i64, CoreError> {
        self.with_tx(|conn| {
            let previous_seq = get_kv(conn, "last_pulled_seq")?
                .and_then(|s| s.parse::<i64>().ok())
                .unwrap_or(0);

            for delta in deltas {
                match delta.entity_type {
                    CatalogEntityType::Playlist => {
                        let p: Playlist = serde_json::from_value(delta.payload.clone())?;
                        upsert_local_playlist(conn, &p)?;
                    }
                    CatalogEntityType::Track => {
                        let t: Track = serde_json::from_value(delta.payload.clone())?;
                        upsert_local_track(conn, &t)?;
                    }
                    CatalogEntityType::PlaylistMembership => {
                        let m: PlaylistMembership = serde_json::from_value(delta.payload.clone())?;
                        upsert_local_membership(conn, &m)?;
                    }
                    CatalogEntityType::TrackTag => {
                        let tag: TrackTag = serde_json::from_value(delta.payload.clone())?;
                        upsert_local_track_tag(conn, &tag)?;
                    }
                    CatalogEntityType::CoverArt => {
                        let art: CoverArtBlob = serde_json::from_value(delta.payload.clone())?;
                        upsert_local_cover_art(conn, &art)?;
                    }
                    CatalogEntityType::SyncConflict => {
                        let conflict: SyncConflict = serde_json::from_value(delta.payload.clone())?;
                        upsert_local_sync_conflict(conn, &conflict)?;
                    }
                    CatalogEntityType::DuplicateIgnore => {
                        let ignore: DuplicateIgnore =
                            serde_json::from_value(delta.payload.clone())?;
                        match delta.op {
                            MutationOp::Tombstone => {
                                let _ = delete_local_duplicate_ignore(
                                    conn,
                                    ignore.track_a_id,
                                    ignore.track_b_id,
                                )?;
                            }
                            MutationOp::Upsert | MutationOp::Resurrect => {
                                upsert_local_duplicate_ignore(conn, &ignore)?;
                            }
                        }
                    }
                }
            }

            let target_seq = deltas
                .last()
                .map(|d| d.seq)
                .unwrap_or(current_seq)
                .max(previous_seq);
            set_kv(conn, "last_pulled_seq", &target_seq.to_string())?;
            Ok(target_seq)
        })
    }

    /// Applies a full **Catalog** snapshot (`GET /catalog/snapshot`) atomically after `410 Gone`,
    /// preserving pending `sync_outbox` items and returning synthetic deltas for disk materialization.
    pub fn apply_snapshot_and_advance_seq(
        &self,
        snapshot: &CatalogSnapshotResponse,
    ) -> Result<Vec<CatalogDeltaEntry>, CoreError> {
        self.with_tx(|conn| {
            let previous_seq = get_kv(conn, "last_pulled_seq")?
                .and_then(|s| s.parse::<i64>().ok())
                .unwrap_or(0);
            let now = Utc::now();
            let device_id = get_kv(conn, "device_id")?
                .and_then(|raw| Uuid::parse_str(&raw).ok())
                .unwrap_or_else(Uuid::nil);

            let outbox = read_pending_outbox(conn)?;
            let pending = extract_outbox_entity_sets(&outbox);
            let mut pending_playlists = pending.playlists;
            for &(pid, _) in &pending.memberships {
                pending_playlists.insert(pid);
            }
            let pending_tracks = pending.tracks;
            let pending_memberships = pending.memberships;
            let pending_tags = pending.tags;

            let snap_playlists: HashSet<Uuid> =
                snapshot.playlists.iter().map(|p| p.playlist_id).collect();
            let snap_tracks: HashSet<Uuid> = snapshot.tracks.iter().map(|t| t.track_id).collect();
            let snap_memberships: HashSet<(Uuid, Uuid)> = snapshot
                .playlist_memberships
                .iter()
                .map(|m| (m.playlist_id, m.track_id))
                .collect();
            let snap_tags: HashSet<(Uuid, String)> = snapshot
                .track_tags
                .iter()
                .map(|t| (t.track_id, t.field_name.clone()))
                .collect();

            let mut existing_playlists: HashMap<Uuid, Playlist> = HashMap::new();
            for p in list_playlists_conn(conn)? {
                existing_playlists.insert(p.playlist_id, p);
            }
            let mut existing_tracks: HashMap<Uuid, Track> = HashMap::new();
            for t in list_tracks_conn(conn)? {
                existing_tracks.insert(t.track_id, t);
            }
            let existing_memberships = list_playlist_memberships_conn(conn)?;

            let mut synthetic = Vec::new();
            let mut push_synthetic =
                |entity_type: CatalogEntityType,
                 entity_id: String,
                 op: MutationOp,
                 payload: serde_json::Value| {
                    synthetic.push(CatalogDeltaEntry {
                        seq: snapshot.current_seq,
                        entity_type,
                        entity_id,
                        op,
                        payload,
                        origin_device_id: device_id,
                        created_at: now,
                    });
                };

            for m in existing_memberships {
                let key = (m.playlist_id, m.track_id);
                if m.deleted_at.is_none()
                    && !snap_memberships.contains(&key)
                    && !pending_memberships.contains(&key)
                {
                    let mut tomb = m;
                    tomb.deleted_at = Some(now);
                    tomb.deleted_by = Some(device_id);
                    upsert_local_membership(conn, &tomb)?;
                    push_synthetic(
                        CatalogEntityType::PlaylistMembership,
                        format!("{}:{}", tomb.playlist_id, tomb.track_id),
                        MutationOp::Tombstone,
                        serde_json::to_value(&tomb)?,
                    );
                }
            }

            for t in existing_tracks.values() {
                if t.deleted_at.is_none()
                    && !snap_tracks.contains(&t.track_id)
                    && !pending_tracks.contains(&t.track_id)
                {
                    let mut tomb = t.clone();
                    tomb.deleted_at = Some(now);
                    tomb.deleted_by = Some(device_id);
                    upsert_local_track(conn, &tomb)?;
                    push_synthetic(
                        CatalogEntityType::Track,
                        tomb.track_id.to_string(),
                        MutationOp::Tombstone,
                        serde_json::to_value(&tomb)?,
                    );
                }
            }

            for p in existing_playlists.values() {
                if p.deleted_at.is_none()
                    && !snap_playlists.contains(&p.playlist_id)
                    && !pending_playlists.contains(&p.playlist_id)
                {
                    let mut tomb = p.clone();
                    tomb.deleted_at = Some(now);
                    tomb.deleted_by = Some(device_id);
                    upsert_local_playlist(conn, &tomb)?;
                    push_synthetic(
                        CatalogEntityType::Playlist,
                        tomb.playlist_id.to_string(),
                        MutationOp::Tombstone,
                        serde_json::to_value(&tomb)?,
                    );
                }
            }

            for p in &snapshot.playlists {
                let was_deleted = existing_playlists
                    .get(&p.playlist_id)
                    .is_some_and(|e| e.deleted_at.is_some());
                upsert_local_playlist(conn, p)?;
                push_synthetic(
                    CatalogEntityType::Playlist,
                    p.playlist_id.to_string(),
                    if was_deleted {
                        MutationOp::Resurrect
                    } else {
                        MutationOp::Upsert
                    },
                    serde_json::to_value(p)?,
                );
            }

            for t in &snapshot.tracks {
                let was_deleted = existing_tracks
                    .get(&t.track_id)
                    .is_some_and(|e| e.deleted_at.is_some());
                upsert_local_track(conn, t)?;
                push_synthetic(
                    CatalogEntityType::Track,
                    t.track_id.to_string(),
                    if was_deleted {
                        MutationOp::Resurrect
                    } else {
                        MutationOp::Upsert
                    },
                    serde_json::to_value(t)?,
                );
            }

            for tomb in &snapshot.tombstoned_tracks {
                if !pending_tracks.contains(&tomb.track_id) {
                    upsert_local_track(conn, tomb)?;
                }
            }

            for m in &snapshot.playlist_memberships {
                upsert_local_membership(conn, m)?;
                push_synthetic(
                    CatalogEntityType::PlaylistMembership,
                    format!("{}:{}", m.playlist_id, m.track_id),
                    MutationOp::Upsert,
                    serde_json::to_value(m)?,
                );
            }

            for tag in &snapshot.track_tags {
                upsert_local_track_tag(conn, tag)?;
                push_synthetic(
                    CatalogEntityType::TrackTag,
                    format!("{}:{}", tag.track_id, tag.field_name),
                    MutationOp::Upsert,
                    serde_json::to_value(tag)?,
                );
            }

            // Remove stale track_tags cleared on the server for snapshot tracks unless pending locally.
            let mut existing_tag_rows = Vec::new();
            {
                let mut stmt = conn.prepare("SELECT track_id, field_name FROM track_tags")?;
                let rows = stmt.query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?;
                for row in rows {
                    existing_tag_rows.push(row?);
                }
            }
            for (tid_raw, field_name) in existing_tag_rows {
                let Ok(tid) = Uuid::parse_str(&tid_raw) else {
                    continue;
                };
                if snap_tracks.contains(&tid)
                    && !snap_tags.contains(&(tid, field_name.clone()))
                    && !pending_tags.contains(&(tid, field_name.clone()))
                {
                    conn.execute(
                        "DELETE FROM track_tags WHERE track_id = ?1 AND field_name = ?2",
                        params![tid_raw, field_name],
                    )?;
                }
            }

            for art in &snapshot.cover_art_blobs {
                upsert_local_cover_art(conn, art)?;
            }
            for conflict in &snapshot.sync_conflicts {
                upsert_local_sync_conflict(conn, conflict)?;
            }

            let snap_ignores: HashSet<(Uuid, Uuid)> = snapshot
                .duplicate_ignores
                .iter()
                .filter_map(|ig| DuplicateIgnore::canonical_pair(ig.track_a_id, ig.track_b_id).ok())
                .collect();
            for existing in super::hygiene::list_duplicate_ignores_conn(conn)? {
                if !snap_ignores.contains(&(existing.track_a_id, existing.track_b_id)) {
                    let _ = delete_local_duplicate_ignore(
                        conn,
                        existing.track_a_id,
                        existing.track_b_id,
                    )?;
                }
            }
            for ignore in &snapshot.duplicate_ignores {
                upsert_local_duplicate_ignore(conn, ignore)?;
            }

            let target_seq = snapshot.current_seq.max(previous_seq);
            set_kv(conn, "last_pulled_seq", &target_seq.to_string())?;
            Ok(synthetic)
        })
    }

    pub fn remove_outbox_items(&self, outbox_ids: &[i64]) -> Result<(), CoreError> {
        if outbox_ids.is_empty() {
            return Ok(());
        }
        self.with_tx(|conn| {
            let mut stmt = conn.prepare("DELETE FROM sync_outbox WHERE outbox_id = ?1")?;
            for &id in outbox_ids {
                stmt.execute(params![id])?;
            }
            Ok(())
        })
    }

    pub fn record_outbox_error(
        &self,
        outbox_ids: &[i64],
        error_message: &str,
    ) -> Result<(), CoreError> {
        if outbox_ids.is_empty() {
            return Ok(());
        }
        self.with_tx(|conn| {
            let mut stmt = conn.prepare(
                "UPDATE sync_outbox
                 SET attempts = attempts + 1,
                     last_error = ?2
                 WHERE outbox_id = ?1",
            )?;
            for &id in outbox_ids {
                stmt.execute(params![id, error_message])?;
            }
            Ok(())
        })
    }

    pub fn record_local_file_entry(&self, entry: &LocalFileRecord) -> Result<(), CoreError> {
        self.with_tx(|conn| {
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
                    entry.codec,
                    entry.stream_hash,
                    entry.track_id.map(|id| id.to_string()),
                    entry.last_tags_digest,
                    entry.last_seen_scan_id,
                ],
            )?;
            Ok(())
        })
    }

    pub fn remove_local_file_entry(&self, relative_path: &str) -> Result<(), CoreError> {
        self.with_tx(|conn| {
            conn.execute(
                "DELETE FROM local_files WHERE relative_path = ?1",
                params![relative_path],
            )?;
            Ok(())
        })
    }
}

fn free_ci_slot_for_incoming(
    conn: &Connection,
    table: &str,
    id_col: &str,
    name_col: &str,
    incoming_name: &str,
    incoming_id: Uuid,
) -> Result<(), CoreError> {
    let select_sql = format!(
        "SELECT {id_col} FROM {table}
         WHERE deleted_at IS NULL AND LOWER({name_col}) = LOWER(?1) AND {id_col} != ?2"
    );
    if let Some(other_id) = conn
        .query_row(
            &select_sql,
            params![incoming_name, incoming_id.to_string()],
            |row| row.get::<_, String>(0),
        )
        .optional()?
    {
        // Authoritative Catalog delta wins the CI slot; pending outbox will disambiguate on push.
        let placeholder = format!(".__conflict__{other_id}__{incoming_name}");
        let update_sql = format!("UPDATE {table} SET {name_col} = ?2 WHERE {id_col} = ?1");
        conn.execute(&update_sql, params![other_id, placeholder])?;
    }
    Ok(())
}

pub(crate) fn upsert_local_playlist(conn: &Connection, p: &Playlist) -> Result<(), CoreError> {
    if p.deleted_at.is_none() {
        free_ci_slot_for_incoming(
            conn,
            "playlists",
            "playlist_id",
            "name",
            &p.name,
            p.playlist_id,
        )?;
    }
    conn.execute(
        "INSERT INTO playlists (
            playlist_id, name, name_edited_at, name_edited_by, version, deleted_at, deleted_by
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(playlist_id) DO UPDATE SET
            name = excluded.name,
            name_edited_at = excluded.name_edited_at,
            name_edited_by = excluded.name_edited_by,
            version = excluded.version,
            deleted_at = excluded.deleted_at,
            deleted_by = excluded.deleted_by",
        params![
            p.playlist_id.to_string(),
            p.name,
            p.name_edited_at.to_rfc3339(),
            p.name_edited_by.to_string(),
            p.version,
            p.deleted_at.map(|dt| dt.to_rfc3339()),
            p.deleted_by.map(|id| id.to_string()),
        ],
    )?;
    Ok(())
}

pub(crate) fn upsert_local_track(conn: &Connection, t: &Track) -> Result<(), CoreError> {
    if t.deleted_at.is_none() {
        free_ci_slot_for_incoming(
            conn,
            "tracks",
            "track_id",
            "canonical_filename",
            &t.canonical_filename,
            t.track_id,
        )?;
    }
    conn.execute(
        "INSERT INTO tracks (
            track_id, codec, stream_hash, byte_size, duration_ms, sample_rate_hz,
            channels, bit_depth, canonical_filename, filename_edited_at, filename_edited_by,
            blob_state, date_added, version, deleted_at, deleted_by
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
         ON CONFLICT(track_id) DO UPDATE SET
            codec = excluded.codec,
            stream_hash = excluded.stream_hash,
            byte_size = excluded.byte_size,
            duration_ms = excluded.duration_ms,
            sample_rate_hz = excluded.sample_rate_hz,
            channels = excluded.channels,
            bit_depth = excluded.bit_depth,
            canonical_filename = excluded.canonical_filename,
            filename_edited_at = excluded.filename_edited_at,
            filename_edited_by = excluded.filename_edited_by,
            blob_state = excluded.blob_state,
            date_added = excluded.date_added,
            version = excluded.version,
            deleted_at = excluded.deleted_at,
            deleted_by = excluded.deleted_by",
        params![
            t.track_id.to_string(),
            t.codec,
            t.stream_hash,
            t.byte_size,
            t.duration_ms,
            t.sample_rate_hz,
            t.channels,
            t.bit_depth,
            t.canonical_filename,
            t.filename_edited_at.to_rfc3339(),
            t.filename_edited_by.to_string(),
            t.blob_state,
            t.date_added.to_rfc3339(),
            t.version,
            t.deleted_at.map(|dt| dt.to_rfc3339()),
            t.deleted_by.map(|id| id.to_string()),
        ],
    )?;

    conn.execute(
        "UPDATE local_files
         SET track_id = ?1
         WHERE codec = ?2 AND stream_hash = ?3 AND track_id IS NULL",
        params![t.track_id.to_string(), t.codec, t.stream_hash],
    )?;
    Ok(())
}

pub(crate) fn upsert_local_membership(
    conn: &Connection,
    m: &PlaylistMembership,
) -> Result<(), CoreError> {
    conn.execute(
        "INSERT INTO playlist_memberships (
            playlist_id, track_id, added_at, added_by, version, deleted_at, deleted_by
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(playlist_id, track_id) DO UPDATE SET
            added_at = excluded.added_at,
            added_by = excluded.added_by,
            version = excluded.version,
            deleted_at = excluded.deleted_at,
            deleted_by = excluded.deleted_by",
        params![
            m.playlist_id.to_string(),
            m.track_id.to_string(),
            m.added_at.to_rfc3339(),
            m.added_by.to_string(),
            m.version,
            m.deleted_at.map(|dt| dt.to_rfc3339()),
            m.deleted_by.map(|id| id.to_string()),
        ],
    )?;
    Ok(())
}

pub(crate) fn upsert_local_track_tag(conn: &Connection, tag: &TrackTag) -> Result<(), CoreError> {
    conn.execute(
        "INSERT INTO track_tags (
            track_id, field_name, field_value, edited_at, edited_by, version
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(track_id, field_name) DO UPDATE SET
            field_value = excluded.field_value,
            edited_at = excluded.edited_at,
            edited_by = excluded.edited_by,
            version = excluded.version",
        params![
            tag.track_id.to_string(),
            tag.field_name,
            tag.field_value,
            tag.edited_at.to_rfc3339(),
            tag.edited_by.to_string(),
            tag.version,
        ],
    )?;
    Ok(())
}

pub(crate) fn upsert_local_cover_art(
    conn: &Connection,
    art: &CoverArtBlob,
) -> Result<(), CoreError> {
    conn.execute(
        "INSERT INTO cover_art_blobs (art_hash, mime_type, byte_size, local_cached_path)
         VALUES (?1, ?2, ?3, NULL)
         ON CONFLICT(art_hash) DO UPDATE SET
            mime_type = excluded.mime_type,
            byte_size = excluded.byte_size",
        params![art.art_hash, art.mime_type, art.byte_size],
    )?;
    Ok(())
}

fn map_track_tag_rows(mut rows: rusqlite::Rows<'_>) -> Result<Vec<TrackTag>, CoreError> {
    let mut tags = Vec::new();
    while let Some(row) = rows.next()? {
        let track_id: String = row.get(0)?;
        let field_name: String = row.get(1)?;
        let field_value: Option<String> = row.get(2)?;
        let edited_at: String = row.get(3)?;
        let edited_by: String = row.get(4)?;
        let version: i64 = row.get(5)?;
        tags.push(TrackTag {
            track_id: Uuid::parse_str(&track_id)?,
            field_name,
            field_value,
            edited_at: parse_dt(&edited_at)?,
            edited_by: Uuid::parse_str(&edited_by)?,
            version,
        });
    }
    Ok(tags)
}

pub(crate) fn read_pending_outbox(conn: &Connection) -> Result<Vec<SyncOutboxItem>, CoreError> {
    let mut stmt = conn.prepare(
        "SELECT outbox_id, idempotency_key, entity_type, entity_id, op,
                base_version, payload_json, created_at, attempts, last_error
         FROM sync_outbox
         ORDER BY outbox_id ASC",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, i64>(5)?,
            row.get::<_, String>(6)?,
            row.get::<_, String>(7)?,
            row.get::<_, i64>(8)?,
            row.get::<_, Option<String>>(9)?,
        ))
    })?;

    let mut items = Vec::new();
    for row in rows {
        let (
            outbox_id,
            idempotency_key,
            entity_type,
            entity_id,
            op,
            base_version,
            payload_json,
            created_at,
            attempts,
            last_error,
        ) = row?;
        items.push(SyncOutboxItem {
            outbox_id,
            idempotency_key: Uuid::parse_str(&idempotency_key)?,
            entity_type: CatalogEntityType::parse(&entity_type).ok_or_else(|| {
                CoreError::Sqlite(rusqlite::Error::FromSqlConversionFailure(
                    2,
                    rusqlite::types::Type::Text,
                    format!("unknown entity_type: {entity_type}").into(),
                ))
            })?,
            entity_id,
            op: MutationOp::parse(&op).ok_or_else(|| {
                CoreError::Sqlite(rusqlite::Error::FromSqlConversionFailure(
                    4,
                    rusqlite::types::Type::Text,
                    format!("unknown op: {op}").into(),
                ))
            })?,
            base_version,
            payload: serde_json::from_str(&payload_json)?,
            created_at: parse_dt(&created_at)?,
            attempts,
            last_error,
        });
    }
    Ok(items)
}

pub(crate) fn list_all_track_tags_conn(conn: &Connection) -> Result<Vec<TrackTag>, CoreError> {
    let mut stmt = conn.prepare(
        "SELECT track_id, field_name, field_value, edited_at, edited_by, version
         FROM track_tags
         ORDER BY track_id ASC, field_name ASC",
    )?;
    map_track_tag_rows(stmt.query([])?)
}

pub(crate) fn list_tracks_conn(conn: &Connection) -> Result<Vec<Track>, CoreError> {
    let mut stmt = conn.prepare(
        "SELECT track_id, codec, stream_hash, byte_size, duration_ms, sample_rate_hz,
                channels, bit_depth, canonical_filename, filename_edited_at, filename_edited_by,
                blob_state, date_added, version, deleted_at, deleted_by
         FROM tracks
         ORDER BY canonical_filename ASC",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, i64>(3)?,
            row.get::<_, Option<i64>>(4)?,
            row.get::<_, Option<i32>>(5)?,
            row.get::<_, Option<i16>>(6)?,
            row.get::<_, Option<i16>>(7)?,
            row.get::<_, String>(8)?,
            row.get::<_, String>(9)?,
            row.get::<_, String>(10)?,
            row.get::<_, String>(11)?,
            row.get::<_, String>(12)?,
            row.get::<_, i64>(13)?,
            row.get::<_, Option<String>>(14)?,
            row.get::<_, Option<String>>(15)?,
        ))
    })?;

    let mut tracks = Vec::new();
    for row in rows {
        let (
            track_id,
            codec,
            stream_hash,
            byte_size,
            duration_ms,
            sample_rate_hz,
            channels,
            bit_depth,
            canonical_filename,
            filename_edited_at,
            filename_edited_by,
            blob_state,
            date_added,
            version,
            deleted_at,
            deleted_by,
        ) = row?;
        tracks.push(Track {
            track_id: Uuid::parse_str(&track_id)?,
            codec,
            stream_hash,
            byte_size,
            duration_ms,
            sample_rate_hz,
            channels,
            bit_depth,
            canonical_filename,
            filename_edited_at: parse_dt(&filename_edited_at)?,
            filename_edited_by: Uuid::parse_str(&filename_edited_by)?,
            blob_state,
            date_added: parse_dt(&date_added)?,
            version,
            deleted_at: deleted_at.as_deref().map(parse_dt).transpose()?,
            deleted_by: deleted_by.as_deref().map(Uuid::parse_str).transpose()?,
        });
    }
    Ok(tracks)
}

pub(crate) fn list_playlists_conn(conn: &Connection) -> Result<Vec<Playlist>, CoreError> {
    let mut stmt = conn.prepare(
        "SELECT playlist_id, name, name_edited_at, name_edited_by, version, deleted_at, deleted_by
         FROM playlists
         ORDER BY name ASC",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, i64>(4)?,
            row.get::<_, Option<String>>(5)?,
            row.get::<_, Option<String>>(6)?,
        ))
    })?;

    let mut playlists = Vec::new();
    for row in rows {
        let (playlist_id, name, name_edited_at, name_edited_by, version, deleted_at, deleted_by) =
            row?;
        playlists.push(Playlist {
            playlist_id: Uuid::parse_str(&playlist_id)?,
            name,
            name_edited_at: parse_dt(&name_edited_at)?,
            name_edited_by: Uuid::parse_str(&name_edited_by)?,
            version,
            deleted_at: deleted_at.as_deref().map(parse_dt).transpose()?,
            deleted_by: deleted_by.as_deref().map(Uuid::parse_str).transpose()?,
        });
    }
    Ok(playlists)
}

pub(crate) fn list_playlist_memberships_conn(
    conn: &Connection,
) -> Result<Vec<PlaylistMembership>, CoreError> {
    let mut stmt = conn.prepare(
        "SELECT playlist_id, track_id, added_at, added_by, version, deleted_at, deleted_by
         FROM playlist_memberships
         ORDER BY playlist_id ASC, track_id ASC",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, i64>(4)?,
            row.get::<_, Option<String>>(5)?,
            row.get::<_, Option<String>>(6)?,
        ))
    })?;

    let mut memberships = Vec::new();
    for row in rows {
        let (playlist_id, track_id, added_at, added_by, version, deleted_at, deleted_by) = row?;
        memberships.push(PlaylistMembership {
            playlist_id: Uuid::parse_str(&playlist_id)?,
            track_id: Uuid::parse_str(&track_id)?,
            added_at: parse_dt(&added_at)?,
            added_by: Uuid::parse_str(&added_by)?,
            version,
            deleted_at: deleted_at.as_deref().map(parse_dt).transpose()?,
            deleted_by: deleted_by.as_deref().map(Uuid::parse_str).transpose()?,
        });
    }
    Ok(memberships)
}

pub(crate) struct OutboxEntitySets {
    pub playlists: HashSet<Uuid>,
    pub tracks: HashSet<Uuid>,
    pub memberships: HashSet<(Uuid, Uuid)>,
    pub tags: HashSet<(Uuid, String)>,
}

pub(crate) fn extract_outbox_entity_sets(outbox: &[SyncOutboxItem]) -> OutboxEntitySets {
    let mut playlists = HashSet::new();
    let mut tracks = HashSet::new();
    let mut memberships = HashSet::new();
    let mut tags = HashSet::new();

    for item in outbox {
        match item.entity_type {
            CatalogEntityType::Playlist => {
                if let Ok(p) = serde_json::from_value::<Playlist>(item.payload.clone()) {
                    playlists.insert(p.playlist_id);
                }
            }
            CatalogEntityType::Track => {
                if let Ok(t) = serde_json::from_value::<Track>(item.payload.clone()) {
                    tracks.insert(t.track_id);
                }
            }
            CatalogEntityType::PlaylistMembership => {
                if let Ok(m) = serde_json::from_value::<PlaylistMembership>(item.payload.clone()) {
                    memberships.insert((m.playlist_id, m.track_id));
                    tracks.insert(m.track_id);
                }
            }
            CatalogEntityType::TrackTag => {
                if let Ok(tag) = serde_json::from_value::<TrackTag>(item.payload.clone()) {
                    tracks.insert(tag.track_id);
                    tags.insert((tag.track_id, tag.field_name));
                }
            }
            CatalogEntityType::CoverArt
            | CatalogEntityType::SyncConflict
            | CatalogEntityType::DuplicateIgnore => {}
        }
    }

    OutboxEntitySets {
        playlists,
        tracks,
        memberships,
        tags,
    }
}
