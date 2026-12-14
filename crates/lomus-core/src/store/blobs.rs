use super::{LocalStore, parse_dt};
use crate::audio::CoverArtData;
use crate::domain::{BlobKind, CoverArtBlob, PendingDownload, Track};
use crate::error::CoreError;
use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, params};
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

impl LocalStore {
    pub fn list_cover_art_blobs(&self) -> Result<Vec<(CoverArtBlob, Option<PathBuf>)>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        list_cover_art_blobs_conn(&conn)
    }
}

pub(crate) fn list_cover_art_blobs_conn(
    conn: &rusqlite::Connection,
) -> Result<Vec<(CoverArtBlob, Option<PathBuf>)>, CoreError> {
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

impl LocalStore {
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
