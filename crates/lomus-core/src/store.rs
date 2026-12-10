use crate::audio::CoverArtData;
use crate::domain::{
    BlobKind, CONFLICT_PRUNE_DAYS, CatalogEntityType, ConflictKind, ConflictResolution,
    CoverArtBlob, LocalFileRecord, MutationOp, PendingDownload, PendingFsOp, PendingFsOpKind,
    PendingFsOpPayload, Playlist, PlaylistMembership, SyncConflict, SyncMode, SyncOutboxItem,
    Track, TrackTag,
};
use crate::error::CoreError;
use crate::protocol::CatalogDeltaEntry;
use chrono::{DateTime, Duration, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

const MIGRATIONS: &[(u32, &str)] = &[
    (
        1,
        include_str!("../migrations/sqlite/0001_initial_local.sql"),
    ),
    (
        2,
        include_str!("../migrations/sqlite/0002_tags_cover_art_and_fs_ops.sql"),
    ),
    (
        3,
        include_str!("../migrations/sqlite/0003_p2p_and_pending_downloads.sql"),
    ),
    (
        4,
        include_str!("../migrations/sqlite/0004_sync_conflicts.sql"),
    ),
];

/// Local SQLite index and offline **Catalog** mirror owned by `lomus-core`.
#[derive(Clone)]
pub struct LocalStore {
    conn: Arc<Mutex<Connection>>,
}

impl LocalStore {
    /// Opens or creates the SQLite store and runs pending `PRAGMA user_version` migrations.
    pub fn open(db_path: impl AsRef<Path>) -> Result<Self, CoreError> {
        let path = db_path.as_ref();
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }

        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )?;

        run_migrations(&conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn schema_version(&self) -> Result<u32, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let version: u32 = conn.query_row("PRAGMA user_version;", [], |row| row.get(0))?;
        Ok(version)
    }

    pub fn journal_mode(&self) -> Result<String, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mode: String = conn.query_row("PRAGMA journal_mode;", [], |row| row.get(0))?;
        Ok(mode)
    }

    pub fn foreign_keys_enabled(&self) -> Result<bool, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let enabled: i64 = conn.query_row("PRAGMA foreign_keys;", [], |row| row.get(0))?;
        Ok(enabled != 0)
    }

    pub fn set_device_registration(
        &self,
        device_id: Uuid,
        server_url: &str,
        library_root: &Path,
    ) -> Result<(), CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let library_root_str = library_root.to_string_lossy().to_string();
        conn.execute_batch("BEGIN IMMEDIATE;")?;
        let res = (|| -> Result<(), CoreError> {
            set_kv(&conn, "device_id", &device_id.to_string())?;
            set_kv(&conn, "server_url", server_url)?;
            set_kv(&conn, "library_root", &library_root_str)?;
            if get_kv(&conn, "last_pulled_seq")?.is_none() {
                set_kv(&conn, "last_pulled_seq", "0")?;
            }
            if get_kv(&conn, "sync_mode")?.is_none() {
                set_kv(&conn, "sync_mode", SyncMode::Auto.as_str())?;
            }
            Ok(())
        })();
        finish_tx(&conn, res)
    }

    pub fn get_device_id(&self) -> Result<Option<Uuid>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        match get_kv(&conn, "device_id")? {
            Some(raw) => Ok(Some(Uuid::parse_str(&raw)?)),
            None => Ok(None),
        }
    }

    pub fn get_server_url(&self) -> Result<Option<String>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        get_kv(&conn, "server_url")
    }

    pub fn get_library_root(&self) -> Result<Option<PathBuf>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        Ok(get_kv(&conn, "library_root")?.map(PathBuf::from))
    }

    pub fn get_last_pulled_seq(&self) -> Result<i64, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        match get_kv(&conn, "last_pulled_seq")? {
            Some(raw) => Ok(raw.parse::<i64>().unwrap_or(0)),
            None => Ok(0),
        }
    }

    pub fn get_sync_mode(&self) -> Result<SyncMode, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        match get_kv(&conn, "sync_mode")? {
            Some(raw) => SyncMode::parse(&raw).ok_or_else(|| {
                CoreError::Sqlite(rusqlite::Error::FromSqlConversionFailure(
                    0,
                    rusqlite::types::Type::Text,
                    format!("unknown sync_mode: {raw}").into(),
                ))
            }),
            None => Ok(SyncMode::Auto),
        }
    }

    pub fn set_sync_mode(&self, mode: SyncMode) -> Result<(), CoreError> {
        self.with_tx(|conn| set_kv(conn, "sync_mode", mode.as_str()))
    }

    pub fn pending_outbox(&self) -> Result<Vec<SyncOutboxItem>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        read_pending_outbox(&conn)
    }

    pub fn list_tracks(&self) -> Result<Vec<Track>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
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

    pub fn list_playlists(&self) -> Result<Vec<Playlist>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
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
            let (
                playlist_id,
                name,
                name_edited_at,
                name_edited_by,
                version,
                deleted_at,
                deleted_by,
            ) = row?;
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

    pub fn list_playlist_memberships(&self) -> Result<Vec<PlaylistMembership>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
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
        let mut stmt = conn.prepare(
            "SELECT track_id, field_name, field_value, edited_at, edited_by, version
             FROM track_tags
             ORDER BY track_id ASC, field_name ASC",
        )?;
        map_track_tag_rows(stmt.query([])?)
    }

    pub fn list_cover_art_blobs(&self) -> Result<Vec<(CoverArtBlob, Option<PathBuf>)>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT art_hash, mime_type, byte_size, local_cached_path
             FROM cover_art_blobs
             ORDER BY art_hash ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (art_hash, mime_type, byte_size, local_cached_path) = row?;
            out.push((
                CoverArtBlob {
                    art_hash,
                    mime_type,
                    byte_size,
                    r2_key: None,
                    created_at: Utc::now(),
                },
                local_cached_path.map(PathBuf::from),
            ));
        }
        Ok(out)
    }

    pub fn cache_cover_art(
        &self,
        library_root: &Path,
        art: &CoverArtData,
    ) -> Result<PathBuf, CoreError> {
        self.with_tx(|conn| cache_cover_art_tx(conn, library_root, art))
    }

    pub fn load_cached_cover_art(&self, art_hash: &str) -> Result<Option<CoverArtData>, CoreError> {
        let row: Option<(String, Option<String>)> = {
            let conn = self.conn.lock().expect("sqlite mutex poisoned");
            conn.query_row(
                "SELECT mime_type, local_cached_path FROM cover_art_blobs WHERE art_hash = ?1",
                params![art_hash],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
        };
        let Some((mime_type, Some(path))) = row else {
            return Ok(None);
        };
        let bytes = match fs::read(&path) {
            Ok(b) => b,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err.into()),
        };
        Ok(Some(CoverArtData {
            art_hash: art_hash.to_string(),
            mime_type,
            bytes,
        }))
    }

    pub fn list_pending_fs_ops(&self) -> Result<Vec<PendingFsOp>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT op_id, op_kind, payload_json, attempts, last_error, created_at
             FROM pending_fs_ops
             ORDER BY op_id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, String>(5)?,
            ))
        })?;
        let mut ops = Vec::new();
        for row in rows {
            let (op_id, op_kind, payload_json, attempts, last_error, created_at) = row?;
            ops.push(PendingFsOp {
                op_id,
                op_kind: PendingFsOpKind::parse(&op_kind).ok_or_else(|| {
                    CoreError::Sqlite(rusqlite::Error::FromSqlConversionFailure(
                        1,
                        rusqlite::types::Type::Text,
                        format!("unknown op_kind: {op_kind}").into(),
                    ))
                })?,
                payload: serde_json::from_str(&payload_json)?,
                attempts,
                last_error,
                created_at: parse_dt(&created_at)?,
            });
        }
        Ok(ops)
    }

    pub fn enqueue_pending_fs_op(
        &self,
        payload: &PendingFsOpPayload,
        attempts: i64,
        last_error: &str,
    ) -> Result<i64, CoreError> {
        let now = Utc::now().to_rfc3339();
        self.with_tx(|conn| enqueue_pending_fs_op_tx(conn, payload, attempts, last_error, &now))
    }

    pub fn remove_pending_fs_op(&self, op_id: i64) -> Result<(), CoreError> {
        self.with_tx(|conn| {
            conn.execute(
                "DELETE FROM pending_fs_ops WHERE op_id = ?1",
                params![op_id],
            )?;
            Ok(())
        })
    }

    pub fn record_pending_fs_op_error(
        &self,
        op_id: i64,
        attempts_delta: i64,
        last_error: &str,
    ) -> Result<(), CoreError> {
        self.with_tx(|conn| {
            conn.execute(
                "UPDATE pending_fs_ops
                 SET attempts = attempts + ?2,
                     last_error = ?3
                 WHERE op_id = ?1",
                params![op_id, attempts_delta, last_error],
            )?;
            Ok(())
        })
    }

    pub(crate) fn with_tx<T>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, CoreError>,
    ) -> Result<T, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        conn.execute_batch("BEGIN IMMEDIATE;")?;
        let res = f(&conn);
        finish_tx(&conn, res)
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

    pub fn record_sync_conflict(&self, conflict: &SyncConflict) -> Result<(), CoreError> {
        self.with_tx(|conn| upsert_local_sync_conflict(conn, conflict))
    }

    pub fn get_sync_conflict(&self, conflict_id: Uuid) -> Result<Option<SyncConflict>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT conflict_id, conflict_kind, entity_type, entity_id, track_id, playlist_id,
                    field_name, winning_value, winning_edited_at, winning_device_id,
                    losing_value, losing_edited_at, losing_device_id,
                    created_at, resolved_at, resolution, resolved_by
             FROM sync_conflicts
             WHERE conflict_id = ?1",
        )?;
        stmt.query_row(params![conflict_id.to_string()], map_sync_conflict_row)
            .optional()
            .map_err(CoreError::from)
    }

    pub fn list_sync_conflicts(
        &self,
        include_resolved: bool,
    ) -> Result<Vec<SyncConflict>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let sql = if include_resolved {
            "SELECT conflict_id, conflict_kind, entity_type, entity_id, track_id, playlist_id,
                    field_name, winning_value, winning_edited_at, winning_device_id,
                    losing_value, losing_edited_at, losing_device_id,
                    created_at, resolved_at, resolution, resolved_by
             FROM sync_conflicts
             ORDER BY created_at DESC, conflict_id ASC"
        } else {
            "SELECT conflict_id, conflict_kind, entity_type, entity_id, track_id, playlist_id,
                    field_name, winning_value, winning_edited_at, winning_device_id,
                    losing_value, losing_edited_at, losing_device_id,
                    created_at, resolved_at, resolution, resolved_by
             FROM sync_conflicts
             WHERE resolved_at IS NULL
             ORDER BY created_at DESC, conflict_id ASC"
        };
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map([], map_sync_conflict_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Prunes resolved `sync_conflicts` entries whose `resolved_at` is older than 30 days.
    pub fn prune_resolved_conflicts(&self, now: DateTime<Utc>) -> Result<usize, CoreError> {
        let cutoff = (now - Duration::days(CONFLICT_PRUNE_DAYS)).to_rfc3339();
        self.with_tx(|conn| {
            let deleted = conn.execute(
                "DELETE FROM sync_conflicts
                 WHERE resolved_at IS NOT NULL AND resolved_at < ?1",
                params![cutoff],
            )?;
            Ok(deleted)
        })
    }

    /// Deletes unreferenced local **Cover Art** cache files and rows, retaining any hash
    /// referenced by live `track_tags` OR any unresolved `sync_conflicts`.
    pub fn gc_local_cover_art(&self, library_root: &Path) -> Result<Vec<String>, CoreError> {
        let candidates = self.with_tx(|conn| {
            let mut stmt = conn.prepare(
                "SELECT c.art_hash, c.local_cached_path
                 FROM cover_art_blobs c
                 WHERE NOT EXISTS (
                     SELECT 1 FROM track_tags tt
                     JOIN tracks t ON t.track_id = tt.track_id
                     WHERE tt.field_name = 'cover_art_hash'
                       AND tt.field_value = c.art_hash
                       AND t.deleted_at IS NULL
                 )
                 AND NOT EXISTS (
                     SELECT 1 FROM sync_conflicts sc
                     WHERE sc.field_name = 'cover_art_hash'
                       AND sc.resolved_at IS NULL
                       AND (sc.winning_value = c.art_hash OR sc.losing_value = c.art_hash)
                 )
                 ORDER BY c.art_hash ASC",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
            })?;
            let mut to_delete = Vec::new();
            for row in rows {
                to_delete.push(row?);
            }
            for (art_hash, _) in &to_delete {
                conn.execute(
                    "DELETE FROM cover_art_blobs WHERE art_hash = ?1",
                    params![art_hash],
                )?;
            }
            Ok(to_delete)
        })?;

        let mut deleted = Vec::with_capacity(candidates.len());
        let art_dir = library_root.join(".lomus").join("art");
        for (art_hash, cached_path) in candidates {
            let mut paths = Vec::new();
            if let Some(p) = cached_path {
                paths.push(PathBuf::from(p));
            }
            let canonical_path = art_dir.join(&art_hash);
            if !paths.contains(&canonical_path) {
                paths.push(canonical_path);
            }
            for path in paths {
                if let Err(err) = fs::remove_file(&path)
                    && err.kind() != std::io::ErrorKind::NotFound
                {
                    return Err(CoreError::Io(err));
                }
            }
            deleted.push(art_hash);
        }
        Ok(deleted)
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

    pub fn upsert_pending_download(&self, download: &PendingDownload) -> Result<(), CoreError> {
        self.with_tx(|conn| {
            conn.execute(
                "INSERT INTO pending_downloads (
                    blob_kind, blob_id, expected_hash, codec, total_bytes,
                    downloaded_bytes, part_path, last_error, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(blob_kind, blob_id) DO UPDATE SET
                    expected_hash = excluded.expected_hash,
                    codec = excluded.codec,
                    total_bytes = COALESCE(excluded.total_bytes, pending_downloads.total_bytes),
                    downloaded_bytes = excluded.downloaded_bytes,
                    part_path = excluded.part_path,
                    last_error = excluded.last_error,
                    updated_at = excluded.updated_at",
                params![
                    download.blob_kind.as_str(),
                    download.blob_id,
                    download.expected_hash,
                    download.codec,
                    download.total_bytes,
                    download.downloaded_bytes,
                    download.part_path,
                    download.last_error,
                    download.updated_at.to_rfc3339(),
                ],
            )?;
            Ok(())
        })
    }

    pub fn list_pending_downloads(&self) -> Result<Vec<PendingDownload>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT blob_kind, blob_id, expected_hash, codec, total_bytes,
                    downloaded_bytes, part_path, last_error, updated_at
             FROM pending_downloads
             ORDER BY updated_at ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<i64>>(4)?,
                row.get::<_, i64>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, Option<String>>(7)?,
                row.get::<_, String>(8)?,
            ))
        })?;

        let mut downloads = Vec::new();
        for row in rows {
            let (
                blob_kind,
                blob_id,
                expected_hash,
                codec,
                total_bytes,
                downloaded_bytes,
                part_path,
                last_error,
                updated_at,
            ) = row?;
            downloads.push(PendingDownload {
                blob_kind: BlobKind::parse(&blob_kind).ok_or_else(|| {
                    CoreError::Sqlite(rusqlite::Error::FromSqlConversionFailure(
                        0,
                        rusqlite::types::Type::Text,
                        format!("unknown blob_kind: {blob_kind}").into(),
                    ))
                })?,
                blob_id,
                expected_hash,
                codec,
                total_bytes,
                downloaded_bytes,
                part_path,
                last_error,
                updated_at: parse_dt(&updated_at)?,
            });
        }
        Ok(downloads)
    }

    pub fn remove_pending_download(
        &self,
        blob_kind: BlobKind,
        blob_id: &str,
    ) -> Result<(), CoreError> {
        self.with_tx(|conn| {
            conn.execute(
                "DELETE FROM pending_downloads WHERE blob_kind = ?1 AND blob_id = ?2",
                params![blob_kind.as_str(), blob_id],
            )?;
            Ok(())
        })
    }

    pub fn resolve_local_track_path(
        &self,
        library_root: &Path,
        track_id_or_hash: &str,
    ) -> Result<Option<(PathBuf, String)>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT lf.relative_path, lf.codec
             FROM local_files lf
             LEFT JOIN tracks t
               ON t.track_id = lf.track_id
               OR (t.codec = lf.codec AND t.stream_hash = lf.stream_hash)
             WHERE lf.track_id = ?1
                OR lf.stream_hash = ?1
                OR t.track_id = ?1
                OR t.stream_hash = ?1
             ORDER BY lf.relative_path ASC",
        )?;
        let rows = stmt.query_map(params![track_id_or_hash], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (rel_path, codec) = row?;
            let full = library_root.join(&rel_path);
            if full.is_file() {
                return Ok(Some((full, codec)));
            }
        }
        drop(stmt);

        // Fallback for locally scanned Tracks still queued in `sync_outbox`.
        let outbox_payload: Option<String> = conn
            .query_row(
                "SELECT payload_json FROM sync_outbox
                 WHERE entity_type = 'track' AND entity_id = ?1
                 ORDER BY outbox_id DESC LIMIT 1",
                params![track_id_or_hash],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(json_str) = outbox_payload
            && let Ok(track) = serde_json::from_str::<Track>(&json_str)
        {
            let mut stmt = conn.prepare(
                "SELECT relative_path, codec FROM local_files
                 WHERE codec = ?1 AND stream_hash = ?2
                 ORDER BY relative_path ASC",
            )?;
            let rows = stmt.query_map(params![track.codec, track.stream_hash], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (rel_path, codec) = row?;
                let full = library_root.join(&rel_path);
                if full.is_file() {
                    return Ok(Some((full, codec)));
                }
            }
        }

        Ok(None)
    }

    pub fn resolve_local_cover_art_path(
        &self,
        library_root: &Path,
        art_hash: &str,
    ) -> Result<Option<(PathBuf, String)>, CoreError> {
        let row: Option<(String, Option<String>)> = {
            let conn = self.conn.lock().expect("sqlite mutex poisoned");
            conn.query_row(
                "SELECT mime_type, local_cached_path FROM cover_art_blobs WHERE art_hash = ?1",
                params![art_hash],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
        };
        let Some((mime_type, cached)) = row else {
            let fallback = library_root.join(".lomus").join("art").join(art_hash);
            if fallback.is_file() {
                return Ok(Some((fallback, "application/octet-stream".to_string())));
            }
            return Ok(None);
        };
        if let Some(path) = cached.map(PathBuf::from)
            && path.is_file()
        {
            return Ok(Some((path, mime_type)));
        }
        let fallback = library_root.join(".lomus").join("art").join(art_hash);
        if fallback.is_file() {
            return Ok(Some((fallback, mime_type)));
        }
        Ok(None)
    }

    pub fn record_cover_art_cached_path(
        &self,
        art_hash: &str,
        mime_type: &str,
        byte_size: i64,
        cached_path: &Path,
    ) -> Result<(), CoreError> {
        let path_str = cached_path.to_string_lossy().to_string();
        self.with_tx(|conn| {
            conn.execute(
                "INSERT INTO cover_art_blobs (art_hash, mime_type, byte_size, local_cached_path)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(art_hash) DO UPDATE SET
                    mime_type = excluded.mime_type,
                    byte_size = excluded.byte_size,
                    local_cached_path = excluded.local_cached_path",
                params![art_hash, mime_type, byte_size, path_str],
            )?;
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

fn upsert_local_playlist(conn: &Connection, p: &Playlist) -> Result<(), CoreError> {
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

fn upsert_local_track(conn: &Connection, t: &Track) -> Result<(), CoreError> {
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

fn upsert_local_membership(conn: &Connection, m: &PlaylistMembership) -> Result<(), CoreError> {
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

pub(crate) fn upsert_local_sync_conflict(
    conn: &Connection,
    conflict: &SyncConflict,
) -> Result<(), CoreError> {
    conn.execute(
        "INSERT INTO sync_conflicts (
            conflict_id, conflict_kind, entity_type, entity_id, track_id, playlist_id,
            field_name, winning_value, winning_edited_at, winning_device_id,
            losing_value, losing_edited_at, losing_device_id,
            created_at, resolved_at, resolution, resolved_by
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
         ON CONFLICT(conflict_id) DO UPDATE SET
            conflict_kind = excluded.conflict_kind,
            entity_type = excluded.entity_type,
            entity_id = excluded.entity_id,
            track_id = excluded.track_id,
            playlist_id = excluded.playlist_id,
            field_name = excluded.field_name,
            winning_value = excluded.winning_value,
            winning_edited_at = excluded.winning_edited_at,
            winning_device_id = excluded.winning_device_id,
            losing_value = excluded.losing_value,
            losing_edited_at = excluded.losing_edited_at,
            losing_device_id = excluded.losing_device_id,
            resolved_at = COALESCE(excluded.resolved_at, sync_conflicts.resolved_at),
            resolution = COALESCE(excluded.resolution, sync_conflicts.resolution),
            resolved_by = COALESCE(excluded.resolved_by, sync_conflicts.resolved_by)",
        params![
            conflict.conflict_id.to_string(),
            conflict.conflict_kind.as_str(),
            conflict.entity_type.as_str(),
            conflict.entity_id,
            conflict.track_id.map(|id| id.to_string()),
            conflict.playlist_id.map(|id| id.to_string()),
            conflict.field_name,
            conflict.winning_value,
            conflict.winning_edited_at.map(|dt| dt.to_rfc3339()),
            conflict.winning_device_id.map(|id| id.to_string()),
            conflict.losing_value,
            conflict.losing_edited_at.map(|dt| dt.to_rfc3339()),
            conflict.losing_device_id.map(|id| id.to_string()),
            conflict.created_at.to_rfc3339(),
            conflict.resolved_at.map(|dt| dt.to_rfc3339()),
            conflict.resolution.map(|r| r.as_str().to_string()),
            conflict.resolved_by.map(|id| id.to_string()),
        ],
    )?;
    Ok(())
}

fn map_sync_conflict_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<SyncConflict> {
    let parse_uuid_col = |idx: usize, raw: String| -> rusqlite::Result<Uuid> {
        Uuid::parse_str(&raw).map_err(|err| {
            rusqlite::Error::FromSqlConversionFailure(
                idx,
                rusqlite::types::Type::Text,
                Box::new(err),
            )
        })
    };
    let parse_opt_uuid = |idx: usize, raw: Option<String>| -> rusqlite::Result<Option<Uuid>> {
        raw.map(|v| parse_uuid_col(idx, v)).transpose()
    };
    let parse_dt_col = |idx: usize, raw: String| -> rusqlite::Result<DateTime<Utc>> {
        DateTime::parse_from_rfc3339(&raw)
            .map(|dt| dt.with_timezone(&Utc))
            .map_err(|err| {
                rusqlite::Error::FromSqlConversionFailure(
                    idx,
                    rusqlite::types::Type::Text,
                    Box::new(err),
                )
            })
    };
    let parse_opt_dt =
        |idx: usize, raw: Option<String>| -> rusqlite::Result<Option<DateTime<Utc>>> {
            raw.map(|v| parse_dt_col(idx, v)).transpose()
        };

    let conflict_id = parse_uuid_col(0, row.get::<_, String>(0)?)?;
    let kind_raw = row.get::<_, String>(1)?;
    let conflict_kind = ConflictKind::parse(&kind_raw).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            1,
            rusqlite::types::Type::Text,
            format!("unknown conflict_kind: {kind_raw}").into(),
        )
    })?;
    let entity_raw = row.get::<_, String>(2)?;
    let entity_type = CatalogEntityType::parse(&entity_raw).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            2,
            rusqlite::types::Type::Text,
            format!("unknown entity_type: {entity_raw}").into(),
        )
    })?;
    let entity_id = row.get::<_, String>(3)?;
    let track_id = parse_opt_uuid(4, row.get::<_, Option<String>>(4)?)?;
    let playlist_id = parse_opt_uuid(5, row.get::<_, Option<String>>(5)?)?;
    let field_name = row.get::<_, String>(6)?;
    let winning_value = row.get::<_, Option<String>>(7)?;
    let winning_edited_at = parse_opt_dt(8, row.get::<_, Option<String>>(8)?)?;
    let winning_device_id = parse_opt_uuid(9, row.get::<_, Option<String>>(9)?)?;
    let losing_value = row.get::<_, Option<String>>(10)?;
    let losing_edited_at = parse_opt_dt(11, row.get::<_, Option<String>>(11)?)?;
    let losing_device_id = parse_opt_uuid(12, row.get::<_, Option<String>>(12)?)?;
    let created_at = parse_dt_col(13, row.get::<_, String>(13)?)?;
    let resolved_at = parse_opt_dt(14, row.get::<_, Option<String>>(14)?)?;
    let resolution = row
        .get::<_, Option<String>>(15)?
        .map(|raw| {
            ConflictResolution::parse(&raw).ok_or_else(|| {
                rusqlite::Error::FromSqlConversionFailure(
                    15,
                    rusqlite::types::Type::Text,
                    format!("unknown resolution: {raw}").into(),
                )
            })
        })
        .transpose()?;
    let resolved_by = parse_opt_uuid(16, row.get::<_, Option<String>>(16)?)?;

    Ok(SyncConflict {
        conflict_id,
        conflict_kind,
        entity_type,
        entity_id,
        track_id,
        playlist_id,
        field_name,
        winning_value,
        winning_edited_at,
        winning_device_id,
        losing_value,
        losing_edited_at,
        losing_device_id,
        created_at,
        resolved_at,
        resolution,
        resolved_by,
    })
}

pub(crate) fn cache_cover_art_tx(
    conn: &Connection,
    library_root: &Path,
    art: &CoverArtData,
) -> Result<PathBuf, CoreError> {
    let art_dir = library_root.join(".lomus").join("art");
    fs::create_dir_all(&art_dir)?;
    let cache_path = art_dir.join(&art.art_hash);
    if !cache_path.exists() {
        let tmp_path = art_dir.join(format!("{}.tmp", Uuid::new_v4()));
        fs::write(&tmp_path, &art.bytes)?;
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
        params![
            art.art_hash,
            art.mime_type,
            art.bytes.len() as i64,
            cache_path_str,
        ],
    )?;
    Ok(cache_path)
}

pub(crate) fn enqueue_pending_fs_op_tx(
    conn: &Connection,
    payload: &PendingFsOpPayload,
    attempts: i64,
    last_error: &str,
    created_at: &str,
) -> Result<i64, CoreError> {
    conn.execute(
        "INSERT INTO pending_fs_ops (op_kind, payload_json, attempts, last_error, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            payload.kind().as_str(),
            serde_json::to_string(payload)?,
            attempts,
            last_error,
            created_at,
        ],
    )?;
    Ok(conn.last_insert_rowid())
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

fn run_migrations(conn: &Connection) -> Result<(), CoreError> {
    conn.execute_batch("BEGIN IMMEDIATE;")?;
    let res = (|| -> Result<(), CoreError> {
        let current_version: u32 = conn.query_row("PRAGMA user_version;", [], |row| row.get(0))?;
        for &(version, sql) in MIGRATIONS {
            if version > current_version {
                conn.execute_batch(sql)?;
                conn.execute_batch(&format!("PRAGMA user_version = {version};"))?;
            }
        }
        Ok(())
    })();
    finish_tx(conn, res)
}

fn finish_tx<T>(conn: &Connection, res: Result<T, CoreError>) -> Result<T, CoreError> {
    match res {
        Ok(val) => {
            conn.execute_batch("COMMIT;")?;
            Ok(val)
        }
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK;");
            Err(err)
        }
    }
}

pub(crate) fn get_kv(conn: &Connection, key: &str) -> Result<Option<String>, CoreError> {
    conn.query_row(
        "SELECT value FROM local_state WHERE key = ?1",
        params![key],
        |row| row.get(0),
    )
    .optional()
    .map_err(CoreError::from)
}

pub(crate) fn set_kv(conn: &Connection, key: &str, value: &str) -> Result<(), CoreError> {
    conn.execute(
        "INSERT INTO local_state (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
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

fn parse_dt(raw: &str) -> Result<DateTime<Utc>, CoreError> {
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|err| {
            CoreError::Sqlite(rusqlite::Error::FromSqlConversionFailure(
                0,
                rusqlite::types::Type::Text,
                Box::new(err),
            ))
        })
}
