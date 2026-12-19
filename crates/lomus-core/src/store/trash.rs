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
        list_local_trash_conn(&conn)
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

    /// Immediately purges a single quarantined entry from `<Library Root>/.lomus/trash/` and SQLite.
    ///
    /// Returns `Ok(false)` if no row exists for `track_id`, `Ok(true)` once both the file (or
    /// already-missing file) and SQLite row are removed, or an explicit error if the file cannot be
    /// removed (e.g. a sharing violation or permission error).
    pub fn purge_local_trash_entry(
        &self,
        track_id: Uuid,
        library_root: &Path,
        fs_ops: &dyn FsOps,
    ) -> Result<bool, CoreError> {
        let Some(entry) = self.get_local_trash_for_track(track_id)? else {
            return Ok(false);
        };
        let abs_path = library_root.join(&entry.trash_relative_path);
        let (res, _) = retry_on_sharing_violation(fs_ops, || fs_ops.remove_file(&abs_path));
        match res {
            Ok(()) => {
                self.remove_local_trash_for_track(entry.track_id)?;
                Ok(true)
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                self.remove_local_trash_for_track(entry.track_id)?;
                Ok(true)
            }
            Err(err) => Err(err.into()),
        }
    }
}

pub(crate) fn list_local_trash_conn(conn: &Connection) -> Result<Vec<LocalTrashEntry>, CoreError> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs_ops::RealFsOps;
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct LockingFsOps {
        attempts: AtomicUsize,
    }

    impl FsOps for LockingFsOps {
        fn rename_file(&self, from: &Path, to: &Path) -> io::Result<()> {
            RealFsOps.rename_file(from, to)
        }
        fn rename_dir(&self, from: &Path, to: &Path) -> io::Result<()> {
            RealFsOps.rename_dir(from, to)
        }
        fn remove_file(&self, _path: &Path) -> io::Result<()> {
            self.attempts.fetch_add(1, Ordering::Relaxed);
            Err(io::Error::from_raw_os_error(32))
        }
        fn is_sharing_violation(&self, err: &io::Error) -> bool {
            err.raw_os_error() == Some(32)
        }
        fn retry_delays(&self) -> Vec<std::time::Duration> {
            vec![std::time::Duration::ZERO]
        }
    }

    fn sample_entry(track_id: Uuid, rel: &str) -> LocalTrashEntry {
        LocalTrashEntry {
            trash_id: 0,
            track_id,
            codec: "flac".to_string(),
            stream_hash: "abc".repeat(16),
            original_relative_path: "Synthwave/Test.flac".to_string(),
            trash_relative_path: rel.to_string(),
            byte_size: 42,
            trashed_at: Utc::now(),
        }
    }

    #[test]
    fn purge_local_trash_entry_removes_file_and_row_or_reports_lock() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = LocalStore::open(dir.path().join("lomus.db")).expect("open store");
        let lib = dir.path().join("music");
        let trash_dir = lib.join(".lomus/trash");
        fs::create_dir_all(&trash_dir).expect("create trash dir");

        // Missing row returns Ok(false).
        assert!(
            !store
                .purge_local_trash_entry(Uuid::new_v4(), &lib, &RealFsOps)
                .expect("missing ok")
        );

        // Present file is deleted and SQLite row is cleared.
        let tid = Uuid::new_v4();
        let rel = ".lomus/trash/t1.flac";
        fs::write(lib.join(rel), b"audio").expect("write trash");
        store
            .record_local_trash(&sample_entry(tid, rel))
            .expect("record");
        assert!(
            store
                .purge_local_trash_entry(tid, &lib, &RealFsOps)
                .expect("purge ok")
        );
        assert!(!lib.join(rel).exists());
        assert!(store.get_local_trash_for_track(tid).expect("get").is_none());

        // Already-missing file clears stale row and returns Ok(true).
        let tid2 = Uuid::new_v4();
        store
            .record_local_trash(&sample_entry(tid2, ".lomus/trash/gone.flac"))
            .expect("record2");
        assert!(
            store
                .purge_local_trash_entry(tid2, &lib, &RealFsOps)
                .expect("purge missing file ok")
        );
        assert!(
            store
                .get_local_trash_for_track(tid2)
                .expect("get2")
                .is_none()
        );

        // Sharing violation returns explicit error and keeps row + file.
        let tid3 = Uuid::new_v4();
        let rel3 = ".lomus/trash/locked.flac";
        fs::write(lib.join(rel3), b"locked").expect("write locked");
        store
            .record_local_trash(&sample_entry(tid3, rel3))
            .expect("record3");
        let locker = LockingFsOps {
            attempts: AtomicUsize::new(0),
        };
        let err = store
            .purge_local_trash_entry(tid3, &lib, &locker)
            .expect_err("lock must error");
        assert!(err.to_string().contains("32") || locker.attempts.load(Ordering::Relaxed) >= 1);
        assert!(lib.join(rel3).exists());
        assert!(
            store
                .get_local_trash_for_track(tid3)
                .expect("get3")
                .is_some()
        );
    }
}
