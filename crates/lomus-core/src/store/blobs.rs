use super::{LocalStore, parse_dt};
use crate::audio::{CoverArtData, extract_embedded_cover_art};
use crate::cover_art::{ImageDimensions, parse_image_dimensions, read_image_dimensions_from_file};
use crate::domain::{BlobKind, CoverArtBlob, PendingDownload, PendingFsOpPayload, Track, TrackTag};
use crate::error::CoreError;
use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

impl LocalStore {
    pub fn list_cover_art_blobs(&self) -> Result<Vec<(CoverArtBlob, Option<PathBuf>)>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        list_cover_art_blobs_conn(&conn)
    }

    /// Returns cached `(width, height)` pixel dimensions from local SQLite `cover_art_blobs`.
    pub fn list_cover_art_dimensions(&self) -> Result<HashMap<String, (u32, u32)>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT art_hash, width, height
             FROM cover_art_blobs
             WHERE width IS NOT NULL AND height IS NOT NULL",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })?;
        let mut out = HashMap::new();
        for row in rows {
            let (hash, w, h) = row?;
            if let (Ok(w), Ok(h)) = (u32::try_from(w), u32::try_from(h))
                && w > 0
                && h > 0
            {
                out.insert(hash, (w, h));
            }
        }
        Ok(out)
    }

    /// Records **Cover Art** metadata and parsed pixel dimensions in local SQLite without
    /// writing image bytes to `.lomus/art/`.
    pub fn record_cover_art_metadata(&self, art: &CoverArtData) -> Result<(), CoreError> {
        self.with_tx(|conn| upsert_cover_art_metadata_tx(conn, art))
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

    /// Deletes unreferenced local **Cover Art** cache files and rows, and prunes redundant
    /// `.lomus/art/` cache files for referenced art that is already SHA-256-verified inside a
    /// live local audio file (and not pinned by an unresolved `sync_conflicts` entry or pending
    /// `WriteTags` op). Before pruning a redundant cache file, missing `(width, height)` metadata
    /// is backfilled into SQLite so TUI display survives upgrades.
    pub fn gc_local_cover_art(&self, library_root: &Path) -> Result<Vec<String>, CoreError> {
        let art_dir = library_root.join(".lomus").join("art");
        let (unreferenced, redundant_candidates) = self.with_tx(|conn| {
            let pending_write_tracks = collect_pending_write_tag_track_ids(conn)?;
            let outbox_art_tags = collect_outbox_cover_art_tags(conn)?;
            let mut protected_hashes: HashSet<String> = HashSet::new();
            let mut outbox_referenced_hashes: HashSet<String> = HashSet::new();

            for (track_id, art_hash) in outbox_art_tags {
                if pending_write_tracks.contains(&track_id) {
                    protected_hashes.insert(art_hash.clone());
                }
                outbox_referenced_hashes.insert(art_hash);
            }
            if !pending_write_tracks.is_empty() {
                let mut tag_stmt = conn.prepare(
                    "SELECT track_id, field_value FROM track_tags
                     WHERE field_name = 'cover_art_hash' AND field_value IS NOT NULL",
                )?;
                let tag_rows = tag_stmt.query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?;
                for row in tag_rows {
                    let (track_id, art_hash) = row?;
                    if pending_write_tracks.contains(&track_id) {
                        protected_hashes.insert(art_hash);
                    }
                }
            }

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
                let (art_hash, cached_path) = row?;
                if protected_hashes.contains(&art_hash)
                    || outbox_referenced_hashes.contains(&art_hash)
                {
                    continue;
                }
                to_delete.push((art_hash, cached_path));
            }
            drop(stmt);
            for (art_hash, _) in &to_delete {
                conn.execute(
                    "DELETE FROM cover_art_blobs WHERE art_hash = ?1",
                    params![art_hash],
                )?;
            }

            let mut cand_stmt = conn.prepare(
                "SELECT c.art_hash, c.local_cached_path, c.width, c.height
                 FROM cover_art_blobs c
                 WHERE NOT EXISTS (
                     SELECT 1 FROM sync_conflicts sc
                     WHERE sc.field_name = 'cover_art_hash'
                       AND sc.resolved_at IS NULL
                       AND (sc.winning_value = c.art_hash OR sc.losing_value = c.art_hash)
                 )
                 ORDER BY c.art_hash ASC",
            )?;
            let cand_rows = cand_stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                ))
            })?;
            let mut candidates = Vec::new();
            for row in cand_rows {
                let (art_hash, cached_path, width, height) = row?;
                if protected_hashes.contains(&art_hash) {
                    continue;
                }
                let canonical_exists = art_dir.join(&art_hash).is_file();
                if cached_path.is_some() || canonical_exists {
                    candidates.push((art_hash, cached_path, width, height));
                }
            }
            Ok((to_delete, candidates))
        })?;

        let mut deleted = Vec::with_capacity(unreferenced.len());
        for (art_hash, cached_path) in unreferenced {
            remove_cache_paths(&art_dir, &art_hash, cached_path.as_deref())?;
            deleted.push(art_hash);
        }

        for (art_hash, cached_path, width, height) in redundant_candidates {
            let Some(extracted) =
                self.extract_cover_art_from_sources(library_root, &art_hash, false)?
            else {
                continue;
            };
            let dims = if width.is_none() || height.is_none() {
                cached_path
                    .as_deref()
                    .map(Path::new)
                    .filter(|p| p.is_file())
                    .and_then(read_image_dimensions_from_file)
                    .or_else(|| {
                        let canonical = art_dir.join(&art_hash);
                        canonical
                            .is_file()
                            .then_some(canonical)
                            .and_then(|p| read_image_dimensions_from_file(&p))
                    })
                    .or_else(|| parse_image_dimensions(&extracted.bytes))
            } else {
                None
            };

            self.with_tx(|conn| {
                if let Some(d) = dims {
                    conn.execute(
                        "UPDATE cover_art_blobs
                         SET local_cached_path = NULL,
                             width = COALESCE(width, ?2),
                             height = COALESCE(height, ?3)
                         WHERE art_hash = ?1",
                        params![art_hash, i64::from(d.width), i64::from(d.height)],
                    )?;
                } else {
                    conn.execute(
                        "UPDATE cover_art_blobs SET local_cached_path = NULL WHERE art_hash = ?1",
                        params![art_hash],
                    )?;
                }
                Ok(())
            })?;

            remove_cache_paths(&art_dir, &art_hash, cached_path.as_deref())?;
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

    /// Returns all live local audio file paths whose effective `cover_art_hash` equals `art_hash`,
    /// paired with the recorded MIME type. Checks `track_tags` and pending `sync_outbox` mutations.
    pub fn list_local_cover_art_sources(
        &self,
        library_root: &Path,
        art_hash: &str,
    ) -> Result<Vec<(PathBuf, String)>, CoreError> {
        let mime_type: String = {
            let conn = self.conn.lock().expect("sqlite mutex poisoned");
            conn.query_row(
                "SELECT mime_type FROM cover_art_blobs WHERE art_hash = ?1",
                params![art_hash],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or_else(|| "application/octet-stream".to_string())
        };
        let paths = self.list_local_cover_art_source_paths(library_root, art_hash, false)?;
        Ok(paths
            .into_iter()
            .map(|full| (full, mime_type.clone()))
            .collect())
    }

    fn list_local_cover_art_source_paths(
        &self,
        library_root: &Path,
        art_hash: &str,
        include_tombstoned: bool,
    ) -> Result<Vec<PathBuf>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut rel_paths = BTreeSet::new();
        let include_flag = i32::from(include_tombstoned);
        let mut stmt = conn.prepare(
            "SELECT lf.relative_path
             FROM track_tags tt
             JOIN tracks t ON t.track_id = tt.track_id
             JOIN local_files lf
               ON lf.track_id = t.track_id
               OR (lf.codec = t.codec AND lf.stream_hash = t.stream_hash)
             WHERE tt.field_name = 'cover_art_hash'
               AND tt.field_value = ?1
               AND (?2 = 1 OR t.deleted_at IS NULL)
             ORDER BY lf.relative_path ASC",
        )?;
        let rows = stmt.query_map(params![art_hash, include_flag], |row| {
            row.get::<_, String>(0)
        })?;
        for row in rows {
            rel_paths.insert(row?);
        }
        drop(stmt);

        // Include locally scanned/edited tracks still queued in `sync_outbox`.
        let outbox_track_ids: HashSet<String> = collect_outbox_cover_art_tags(&conn)?
            .into_iter()
            .filter_map(|(tid, hash)| (hash == art_hash).then_some(tid))
            .collect();

        for track_id_str in outbox_track_ids {
            let mut stmt = conn.prepare(
                "SELECT lf.relative_path
                 FROM local_files lf
                 LEFT JOIN tracks t
                   ON t.track_id = lf.track_id
                   OR (t.codec = lf.codec AND t.stream_hash = lf.stream_hash)
                 WHERE (lf.track_id = ?1 OR t.track_id = ?1)
                   AND (?2 = 1 OR t.track_id IS NULL OR t.deleted_at IS NULL)
                 ORDER BY lf.relative_path ASC",
            )?;
            let rows = stmt.query_map(params![track_id_str, include_flag], |row| {
                row.get::<_, String>(0)
            })?;
            for row in rows {
                rel_paths.insert(row?);
            }
            drop(stmt);

            let track_payload: Option<String> = conn
                .query_row(
                    "SELECT payload_json FROM sync_outbox
                     WHERE entity_type = 'track' AND entity_id = ?1
                     ORDER BY outbox_id DESC LIMIT 1",
                    params![track_id_str],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(json_str) = track_payload
                && let Ok(track) = serde_json::from_str::<Track>(&json_str)
                && (include_tombstoned || track.deleted_at.is_none())
            {
                let mut stmt = conn.prepare(
                    "SELECT relative_path FROM local_files
                     WHERE codec = ?1 AND stream_hash = ?2
                     ORDER BY relative_path ASC",
                )?;
                let rows = stmt.query_map(params![track.codec, track.stream_hash], |row| {
                    row.get::<_, String>(0)
                })?;
                for row in rows {
                    rel_paths.insert(row?);
                }
            }
        }

        Ok(rel_paths
            .into_iter()
            .map(|rel| library_root.join(rel))
            .filter(|full| full.is_file())
            .collect())
    }

    /// Returns `true` if `art_hash` is cached in `.lomus/art/` or SHA-256-verified inside a
    /// live local audio file on disk.
    pub fn has_local_cover_art(
        &self,
        library_root: &Path,
        art_hash: &str,
    ) -> Result<bool, CoreError> {
        if self
            .resolve_local_cover_art_path(library_root, art_hash)?
            .is_some()
        {
            return Ok(true);
        }
        Ok(self
            .extract_cover_art_from_sources(library_root, art_hash, false)?
            .is_some())
    }

    /// Loads **Cover Art** bytes from `.lomus/art/` if cached, otherwise extracts and
    /// SHA-256-verifies embedded picture bytes from candidate local audio files (including
    /// just-tombstoned files not yet moved to `.lomus/trash/` during duplicate consolidation).
    pub fn load_local_cover_art(
        &self,
        library_root: &Path,
        art_hash: &str,
    ) -> Result<Option<CoverArtData>, CoreError> {
        if let Some(cached) = self.load_cached_cover_art(art_hash)? {
            return Ok(Some(cached));
        }
        self.extract_cover_art_from_sources(library_root, art_hash, true)
    }

    fn extract_cover_art_from_sources(
        &self,
        library_root: &Path,
        art_hash: &str,
        include_tombstoned: bool,
    ) -> Result<Option<CoverArtData>, CoreError> {
        for path in
            self.list_local_cover_art_source_paths(library_root, art_hash, include_tombstoned)?
        {
            match extract_embedded_cover_art(&path, art_hash) {
                Ok(Some(art)) => return Ok(Some(art)),
                Ok(None) | Err(_) => continue,
            }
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
        let dims = read_image_dimensions_from_file(cached_path);
        self.with_tx(|conn| {
            upsert_cover_art_row_tx(
                conn,
                art_hash,
                mime_type,
                byte_size,
                Some(&path_str),
                true,
                dims,
            )
        })
    }
}

fn collect_pending_write_tag_track_ids(conn: &Connection) -> Result<HashSet<String>, CoreError> {
    let mut stmt =
        conn.prepare("SELECT payload_json FROM pending_fs_ops WHERE op_kind = 'write_tags'")?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
    let mut ids = HashSet::new();
    for row in rows {
        let json_str = row?;
        if let Ok(PendingFsOpPayload::WriteTags { track_id, .. }) =
            serde_json::from_str::<PendingFsOpPayload>(&json_str)
        {
            ids.insert(track_id.to_string());
        }
    }
    Ok(ids)
}

fn collect_outbox_cover_art_tags(conn: &Connection) -> Result<Vec<(String, String)>, CoreError> {
    let mut stmt =
        conn.prepare("SELECT payload_json FROM sync_outbox WHERE entity_type = 'track_tag'")?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
    let mut out = Vec::new();
    for row in rows {
        let json_str = row?;
        if let Ok(tag) = serde_json::from_str::<TrackTag>(&json_str)
            && tag.field_name == "cover_art_hash"
            && let Some(art_hash) = tag.field_value
        {
            out.push((tag.track_id.to_string(), art_hash));
        }
    }
    Ok(out)
}

fn dims_to_sql(dims: Option<ImageDimensions>) -> (Option<i64>, Option<i64>) {
    dims.map(|d| (Some(i64::from(d.width)), Some(i64::from(d.height))))
        .unwrap_or((None, None))
}

fn upsert_cover_art_row_tx(
    conn: &Connection,
    art_hash: &str,
    mime_type: &str,
    byte_size: i64,
    cached_path: Option<&str>,
    overwrite_cached_path: bool,
    dims: Option<ImageDimensions>,
) -> Result<(), CoreError> {
    let (width, height) = dims_to_sql(dims);
    let sql = if overwrite_cached_path {
        "INSERT INTO cover_art_blobs (art_hash, mime_type, byte_size, local_cached_path, width, height)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(art_hash) DO UPDATE SET
            mime_type = excluded.mime_type,
            byte_size = excluded.byte_size,
            local_cached_path = excluded.local_cached_path,
            width = COALESCE(excluded.width, cover_art_blobs.width),
            height = COALESCE(excluded.height, cover_art_blobs.height)"
    } else {
        "INSERT INTO cover_art_blobs (art_hash, mime_type, byte_size, local_cached_path, width, height)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(art_hash) DO UPDATE SET
            mime_type = excluded.mime_type,
            byte_size = excluded.byte_size,
            local_cached_path = COALESCE(cover_art_blobs.local_cached_path, excluded.local_cached_path),
            width = COALESCE(excluded.width, cover_art_blobs.width),
            height = COALESCE(excluded.height, cover_art_blobs.height)"
    };
    conn.execute(
        sql,
        params![art_hash, mime_type, byte_size, cached_path, width, height],
    )?;
    Ok(())
}

fn remove_cache_paths(
    art_dir: &Path,
    art_hash: &str,
    cached_path: Option<&str>,
) -> Result<(), CoreError> {
    let mut paths = Vec::new();
    if let Some(p) = cached_path {
        paths.push(PathBuf::from(p));
    }
    let canonical_path = art_dir.join(art_hash);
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
    Ok(())
}

pub(crate) fn upsert_cover_art_metadata_tx(
    conn: &Connection,
    art: &CoverArtData,
) -> Result<(), CoreError> {
    upsert_cover_art_row_tx(
        conn,
        &art.art_hash,
        &art.mime_type,
        art.bytes.len() as i64,
        None,
        false,
        parse_image_dimensions(&art.bytes),
    )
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
    upsert_cover_art_row_tx(
        conn,
        &art.art_hash,
        &art.mime_type,
        art.bytes.len() as i64,
        Some(&cache_path_str),
        false,
        parse_image_dimensions(&art.bytes),
    )?;
    Ok(cache_path)
}
