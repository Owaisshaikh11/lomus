use crate::domain::{
    CatalogEntityType, LocalFileRecord, MutationOp, Playlist, PlaylistMembership, SyncOutboxItem,
    Track,
};
use crate::error::CoreError;
use crate::protocol::CatalogDeltaEntry;
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use uuid::Uuid;

const MIGRATIONS: &[(u32, &str)] = &[(
    1,
    include_str!("../migrations/sqlite/0001_initial_local.sql"),
)];

/// Local SQLite index and offline **Catalog** mirror owned by `lomus-core`.
pub struct LocalStore {
    conn: Mutex<Connection>,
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
            conn: Mutex::new(conn),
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
                deleted_by: deleted_by
                    .as_deref()
                    .map(Uuid::parse_str)
                    .transpose()?,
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
            let (playlist_id, name, name_edited_at, name_edited_by, version, deleted_at, deleted_by) =
                row?;
            playlists.push(Playlist {
                playlist_id: Uuid::parse_str(&playlist_id)?,
                name,
                name_edited_at: parse_dt(&name_edited_at)?,
                name_edited_by: Uuid::parse_str(&name_edited_by)?,
                version,
                deleted_at: deleted_at.as_deref().map(parse_dt).transpose()?,
                deleted_by: deleted_by
                    .as_deref()
                    .map(Uuid::parse_str)
                    .transpose()?,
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
            let (playlist_id, track_id, added_at, added_by, version, deleted_at, deleted_by) =
                row?;
            memberships.push(PlaylistMembership {
                playlist_id: Uuid::parse_str(&playlist_id)?,
                track_id: Uuid::parse_str(&track_id)?,
                added_at: parse_dt(&added_at)?,
                added_by: Uuid::parse_str(&added_by)?,
                version,
                deleted_at: deleted_at.as_deref().map(parse_dt).transpose()?,
                deleted_by: deleted_by
                    .as_deref()
                    .map(Uuid::parse_str)
                    .transpose()?,
            });
        }
        Ok(memberships)
    }

    pub fn list_local_files(&self) -> Result<Vec<LocalFileRecord>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT relative_path, playlist_name, filename, file_size, mtime_ns,
                    codec, stream_hash, track_id, last_seen_scan_id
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
                row.get::<_, i64>(8)?,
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
                last_seen_scan_id,
            });
        }
        Ok(files)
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

    pub fn record_outbox_error(&self, outbox_ids: &[i64], error_message: &str) -> Result<(), CoreError> {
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
}

fn upsert_local_playlist(conn: &Connection, p: &Playlist) -> Result<(), CoreError> {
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

fn run_migrations(conn: &Connection) -> Result<(), CoreError> {
    let current_version: u32 = conn.query_row("PRAGMA user_version;", [], |row| row.get(0))?;
    for &(version, sql) in MIGRATIONS {
        if version > current_version {
            conn.execute_batch("BEGIN IMMEDIATE;")?;
            let res = (|| -> Result<(), CoreError> {
                conn.execute_batch(sql)?;
                conn.execute_batch(&format!("PRAGMA user_version = {version};"))?;
                Ok(())
            })();
            finish_tx(conn, res)?;
        }
    }
    Ok(())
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
