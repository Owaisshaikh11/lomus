//! `<Library Root>/.lomus/trash/` SQLite quarantine index with 30-day retention purge.

use super::{LocalStore, parse_dt};
use crate::domain::{LocalTrashEntry, TRASH_RETENTION_DAYS};
use crate::error::CoreError;
use crate::fs_ops::{FsOps, retry_on_sharing_violation};
use chrono::{DateTime, Duration, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use std::io;
use std::path::Path;
use uuid::Uuid;

impl LocalStore {
    pub fn record_local_trash(&self, entry: &LocalTrashEntry) -> Result<(), CoreError> {
        self.with_tx(|conn| record_local_trash_tx(conn, entry))
    }

    pub fn list_local_trash(&self) -> Result<Vec<LocalTrashEntry>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT trash_id, track_id, codec, stream_hash, original_relative_path,
                    trash_relative_path, byte_size, trashed_at
             FROM local_trash
             ORDER BY trash_id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, i64>(6)?,
                row.get::<_, String>(7)?,
            ))
        })?;
        let mut entries = Vec::new();
        for row in rows {
            let (
                trash_id,
                track_id_raw,
                codec,
                stream_hash,
                original_relative_path,
                trash_relative_path,
                byte_size,
                trashed_at_raw,
            ) = row?;
            entries.push(LocalTrashEntry {
                trash_id,
                track_id: Uuid::parse_str(&track_id_raw)?,
                codec,
                stream_hash,
                original_relative_path,
                trash_relative_path,
                byte_size,
                trashed_at: parse_dt(&trashed_at_raw)?,
            });
        }
        Ok(entries)
    }

    pub fn get_local_trash_for_track(
        &self,
        track_id: Uuid,
    ) -> Result<Option<LocalTrashEntry>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        get_local_trash_for_track_tx(&conn, track_id)
    }

    pub fn remove_local_trash_for_track(&self, track_id: Uuid) -> Result<(), CoreError> {
        self.with_tx(|conn| remove_local_trash_tx(conn, track_id))
    }

    /// Purges quarantined files in `<Library Root>/.lomus/trash/` older than 30 days.
    pub fn purge_local_trash(
        &self,
        library_root: &Path,
        fs_ops: &dyn FsOps,
        now: DateTime<Utc>,
    ) -> Result<usize, CoreError> {
        let cutoff = now - Duration::days(TRASH_RETENTION_DAYS);
        let expired: Vec<LocalTrashEntry> = self
            .list_local_trash()?
            .into_iter()
            .filter(|entry| entry.trashed_at < cutoff)
            .collect();

        let mut purged = 0usize;
        for entry in expired {
            let abs_path = library_root.join(&entry.trash_relative_path);
            let (res, _) = retry_on_sharing_violation(fs_ops, || fs_ops.remove_file(&abs_path));
            match res {
                Ok(()) => {
                    self.remove_local_trash_for_track(entry.track_id)?;
                    purged += 1;
                }
                Err(err) if err.kind() == io::ErrorKind::NotFound => {
                    self.remove_local_trash_for_track(entry.track_id)?;
                    purged += 1;
                }
                Err(err) if fs_ops.is_sharing_violation(&err) => {
                    // Leave row so the next sync retries purging the locked file.
                }
                Err(err) => return Err(err.into()),
            }
        }
        Ok(purged)
    }
}

pub(crate) fn record_local_trash_tx(
    conn: &Connection,
    entry: &LocalTrashEntry,
) -> Result<(), CoreError> {
    conn.execute(
        "INSERT INTO local_trash (
            track_id, codec, stream_hash, original_relative_path,
            trash_relative_path, byte_size, trashed_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(track_id) DO UPDATE SET
            codec = excluded.codec,
            stream_hash = excluded.stream_hash,
            original_relative_path = excluded.original_relative_path,
            trash_relative_path = excluded.trash_relative_path,
            byte_size = excluded.byte_size,
            trashed_at = excluded.trashed_at",
        params![
            entry.track_id.to_string(),
            entry.codec,
            entry.stream_hash,
            entry.original_relative_path,
            entry.trash_relative_path,
            entry.byte_size,
            entry.trashed_at.to_rfc3339(),
        ],
    )?;
    Ok(())
}

pub(crate) fn get_local_trash_for_track_tx(
    conn: &Connection,
    track_id: Uuid,
) -> Result<Option<LocalTrashEntry>, CoreError> {
    let row = conn
        .query_row(
            "SELECT trash_id, track_id, codec, stream_hash, original_relative_path,
                    trash_relative_path, byte_size, trashed_at
             FROM local_trash
             WHERE track_id = ?1",
            params![track_id.to_string()],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, i64>(6)?,
                    row.get::<_, String>(7)?,
                ))
            },
        )
        .optional()?;
    let Some((
        trash_id,
        track_id_raw,
        codec,
        stream_hash,
        original_relative_path,
        trash_relative_path,
        byte_size,
        trashed_at_raw,
    )) = row
    else {
        return Ok(None);
    };
    Ok(Some(LocalTrashEntry {
        trash_id,
        track_id: Uuid::parse_str(&track_id_raw)?,
        codec,
        stream_hash,
        original_relative_path,
        trash_relative_path,
        byte_size,
        trashed_at: parse_dt(&trashed_at_raw)?,
    }))
}

pub(crate) fn remove_local_trash_tx(conn: &Connection, track_id: Uuid) -> Result<(), CoreError> {
    conn.execute(
        "DELETE FROM local_trash WHERE track_id = ?1",
        params![track_id.to_string()],
    )?;
    Ok(())
}
