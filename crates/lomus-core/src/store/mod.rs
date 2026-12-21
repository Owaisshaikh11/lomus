mod blobs;
mod catalog;
mod conflicts;
mod fs_ops;
mod hygiene;
mod library;
mod migrations;
mod trash;

pub(crate) use blobs::{cache_cover_art_tx, upsert_cover_art_metadata_tx};
pub(crate) use catalog::{
    extract_outbox_entity_sets, list_all_track_tags_conn, list_playlist_memberships_conn,
    list_playlists_conn, list_tracks_conn, read_pending_outbox, upsert_local_cover_art,
    upsert_local_membership, upsert_local_playlist, upsert_local_track_tag,
};
pub(crate) use conflicts::{list_sync_conflicts_conn, upsert_local_sync_conflict};
pub(crate) use fs_ops::enqueue_pending_fs_op_tx;
pub(crate) use hygiene::{delete_local_duplicate_ignore, upsert_local_duplicate_ignore};
pub(crate) use trash::{list_local_trash_conn, remove_local_trash_tx};

use crate::domain::SyncMode;
use crate::error::CoreError;
use chrono::{DateTime, Utc};
use migrations::run_migrations;
use rusqlite::{Connection, OptionalExtension, params};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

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

    pub(crate) fn with_tx<T>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, CoreError>,
    ) -> Result<T, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        conn.execute_batch("BEGIN IMMEDIATE;")?;
        let res = f(&conn);
        finish_tx(&conn, res)
    }
}

pub(super) fn finish_tx<T>(conn: &Connection, res: Result<T, CoreError>) -> Result<T, CoreError> {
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

pub(crate) fn parse_dt(raw: &str) -> Result<DateTime<Utc>, CoreError> {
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
