use crate::domain::{CoverArtBlob, LocalFileRecord, Playlist, PlaylistMembership, Track, TrackTag};
use crate::error::CoreError;
use crate::store::{LocalStore, parse_dt};
use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

impl LocalStore {
    pub fn list_tracks(&self) -> Result<Vec<Track>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        list_tracks_conn(&conn)
    }

    pub fn get_track(&self, track_id: Uuid) -> Result<Option<Track>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        get_track_tx(&conn, track_id)
    }

    pub fn list_playlists(&self) -> Result<Vec<Playlist>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        list_playlists_conn(&conn)
    }

    pub fn get_playlist(&self, playlist_id: Uuid) -> Result<Option<Playlist>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        get_playlist_tx(&conn, playlist_id)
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
        let mut stmt = conn.prepare(
            "SELECT track_id, field_name, field_value, edited_at, edited_by, version
             FROM track_tags
             ORDER BY track_id ASC, field_name ASC",
        )?;
        map_track_tag_rows(stmt.query([])?)
    }

    pub fn record_local_file_entry(&self, entry: &LocalFileRecord) -> Result<(), CoreError> {
        self.with_tx(|conn| upsert_local_file_tx(conn, entry))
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

pub(crate) fn upsert_local_file_tx(
    conn: &Connection,
    entry: &LocalFileRecord,
) -> Result<(), CoreError> {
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
}

pub(crate) fn track_exists_tx(conn: &Connection, track_id: Uuid) -> Result<bool, CoreError> {
    let found: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM tracks WHERE track_id = ?1",
            params![track_id.to_string()],
            |row| row.get(0),
        )
        .optional()?;
    Ok(found.is_some())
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

pub(super) fn upsert_local_playlist(conn: &Connection, p: &Playlist) -> Result<(), CoreError> {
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

pub(super) fn upsert_local_track(conn: &Connection, t: &Track) -> Result<(), CoreError> {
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

pub(super) fn upsert_local_membership(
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

fn map_track_rows(mut rows: rusqlite::Rows<'_>) -> Result<Vec<Track>, CoreError> {
    let mut tracks = Vec::new();
    while let Some(row) = rows.next()? {
        let track_id: String = row.get(0)?;
        let codec: String = row.get(1)?;
        let stream_hash: String = row.get(2)?;
        let byte_size: i64 = row.get(3)?;
        let duration_ms: Option<i64> = row.get(4)?;
        let sample_rate_hz: Option<i32> = row.get(5)?;
        let channels: Option<i16> = row.get(6)?;
        let bit_depth: Option<i16> = row.get(7)?;
        let canonical_filename: String = row.get(8)?;
        let filename_edited_at: String = row.get(9)?;
        let filename_edited_by: String = row.get(10)?;
        let blob_state: String = row.get(11)?;
        let date_added: String = row.get(12)?;
        let version: i64 = row.get(13)?;
        let deleted_at: Option<String> = row.get(14)?;
        let deleted_by: Option<String> = row.get(15)?;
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

pub(crate) fn list_tracks_conn(conn: &Connection) -> Result<Vec<Track>, CoreError> {
    let mut stmt = conn.prepare(
        "SELECT track_id, codec, stream_hash, byte_size, duration_ms, sample_rate_hz,
                channels, bit_depth, canonical_filename, filename_edited_at, filename_edited_by,
                blob_state, date_added, version, deleted_at, deleted_by
         FROM tracks
         ORDER BY canonical_filename ASC",
    )?;
    map_track_rows(stmt.query([])?)
}

pub(crate) fn get_track_tx(conn: &Connection, track_id: Uuid) -> Result<Option<Track>, CoreError> {
    let mut stmt = conn.prepare(
        "SELECT track_id, codec, stream_hash, byte_size, duration_ms, sample_rate_hz,
                channels, bit_depth, canonical_filename, filename_edited_at, filename_edited_by,
                blob_state, date_added, version, deleted_at, deleted_by
         FROM tracks
         WHERE track_id = ?1",
    )?;
    let tracks = map_track_rows(stmt.query(params![track_id.to_string()])?)?;
    Ok(tracks.into_iter().next())
}

fn map_playlist_rows(mut rows: rusqlite::Rows<'_>) -> Result<Vec<Playlist>, CoreError> {
    let mut playlists = Vec::new();
    while let Some(row) = rows.next()? {
        let playlist_id: String = row.get(0)?;
        let name: String = row.get(1)?;
        let name_edited_at: String = row.get(2)?;
        let name_edited_by: String = row.get(3)?;
        let version: i64 = row.get(4)?;
        let deleted_at: Option<String> = row.get(5)?;
        let deleted_by: Option<String> = row.get(6)?;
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

pub(super) fn list_playlists_conn(conn: &Connection) -> Result<Vec<Playlist>, CoreError> {
    let mut stmt = conn.prepare(
        "SELECT playlist_id, name, name_edited_at, name_edited_by, version, deleted_at, deleted_by
         FROM playlists
         ORDER BY name ASC",
    )?;
    map_playlist_rows(stmt.query([])?)
}

pub(crate) fn get_playlist_tx(
    conn: &Connection,
    playlist_id: Uuid,
) -> Result<Option<Playlist>, CoreError> {
    let mut stmt = conn.prepare(
        "SELECT playlist_id, name, name_edited_at, name_edited_by, version, deleted_at, deleted_by
         FROM playlists
         WHERE playlist_id = ?1",
    )?;
    let playlists = map_playlist_rows(stmt.query(params![playlist_id.to_string()])?)?;
    Ok(playlists.into_iter().next())
}

pub(super) fn list_playlist_memberships_conn(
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
