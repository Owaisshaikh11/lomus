use super::{
    LocalStore, list_all_track_tags_conn, list_local_trash_conn, list_playlist_memberships_conn,
    list_playlists_conn, list_sync_conflicts_conn, list_tracks_conn, parse_dt,
};
use crate::domain::{DuplicateIgnore, Playlist, PlaylistMembership, Track, TrackTag};
use crate::error::CoreError;
use crate::hygiene::{
    DuplicateGroup, HygieneSummary, MissingTagAudit, NearDuplicatePair,
    audit_missing_tags_in_catalog, detect_near_duplicates_in_catalog, group_near_duplicates,
};
use rusqlite::{Connection, params};
use uuid::Uuid;

struct HygieneCatalogSnapshot {
    tracks: Vec<Track>,
    tags: Vec<TrackTag>,
    playlists: Vec<Playlist>,
    memberships: Vec<PlaylistMembership>,
}

fn load_hygiene_catalog_snapshot_conn(
    conn: &Connection,
) -> Result<HygieneCatalogSnapshot, CoreError> {
    Ok(HygieneCatalogSnapshot {
        tracks: list_tracks_conn(conn)?,
        tags: list_all_track_tags_conn(conn)?,
        playlists: list_playlists_conn(conn)?,
        memberships: list_playlist_memberships_conn(conn)?,
    })
}

impl LocalStore {
    /// Scans active **Catalog** entities in SQLite and returns near-duplicate **Track** pairs,
    /// excluding any pairs present in `duplicate_ignores`.
    pub fn detect_near_duplicates(&self) -> Result<Vec<NearDuplicatePair>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let snap = load_hygiene_catalog_snapshot_conn(&conn)?;
        let ignores = list_duplicate_ignores_conn(&conn)?;
        Ok(detect_near_duplicates_in_catalog(
            &snap.tracks,
            &snap.tags,
            &snap.playlists,
            &snap.memberships,
            &ignores,
        ))
    }

    /// Scans active **Catalog** entities in SQLite and returns connected near-duplicate clusters.
    pub fn detect_duplicate_groups(&self) -> Result<Vec<DuplicateGroup>, CoreError> {
        let pairs = self.detect_near_duplicates()?;
        Ok(group_near_duplicates(&pairs))
    }

    /// Runs the non-blocking tiered missing-tag audit against active **Catalog** entities in SQLite.
    pub fn audit_missing_tags(&self) -> Result<MissingTagAudit, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let snap = load_hygiene_catalog_snapshot_conn(&conn)?;
        Ok(audit_missing_tags_in_catalog(
            &snap.tracks,
            &snap.tags,
            &snap.playlists,
            &snap.memberships,
        ))
    }

    /// Returns a unified Library Hygiene snapshot (unresolved **Sync Conflicts**, duplicate groups,
    /// tiered missing-tag lists, and `.lomus/trash/` entries) under a single SQLite read lock.
    pub fn query_hygiene_summary(&self) -> Result<HygieneSummary, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let snap = load_hygiene_catalog_snapshot_conn(&conn)?;
        let ignores = list_duplicate_ignores_conn(&conn)?;
        let pairs = detect_near_duplicates_in_catalog(
            &snap.tracks,
            &snap.tags,
            &snap.playlists,
            &snap.memberships,
            &ignores,
        );
        let duplicate_groups = group_near_duplicates(&pairs);
        let missing_tags = audit_missing_tags_in_catalog(
            &snap.tracks,
            &snap.tags,
            &snap.playlists,
            &snap.memberships,
        );
        let unresolved_conflicts = list_sync_conflicts_conn(&conn, false)?;
        let trash_entries = list_local_trash_conn(&conn)?;
        Ok(HygieneSummary {
            unresolved_conflicts,
            duplicate_groups,
            missing_tags,
            trash_entries,
        })
    }

    /// Persists a dismissed near-duplicate pair monotonically, keeping the earliest `created_at`.
    pub fn record_duplicate_ignore(&self, ignore: &DuplicateIgnore) -> Result<(), CoreError> {
        let canonical =
            DuplicateIgnore::new(ignore.track_a_id, ignore.track_b_id, ignore.created_at)?;
        self.with_tx(|conn| upsert_local_duplicate_ignore(conn, &canonical))
    }

    /// Lists all active `duplicate_ignores` pairs ordered by `(track_a_id, track_b_id)`.
    pub fn list_duplicate_ignores(&self) -> Result<Vec<DuplicateIgnore>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        list_duplicate_ignores_conn(&conn)
    }

    /// Removes a `duplicate_ignores` pair regardless of argument order; returns whether a row existed.
    pub fn remove_duplicate_ignore(
        &self,
        track_a_id: Uuid,
        track_b_id: Uuid,
    ) -> Result<bool, CoreError> {
        let (a, b) = DuplicateIgnore::canonical_pair(track_a_id, track_b_id)?;
        self.with_tx(|conn| delete_local_duplicate_ignore(conn, a, b))
    }
}

pub(crate) fn upsert_local_duplicate_ignore(
    conn: &Connection,
    ignore: &DuplicateIgnore,
) -> Result<(), CoreError> {
    let canonical = DuplicateIgnore::new(ignore.track_a_id, ignore.track_b_id, ignore.created_at)?;
    conn.execute(
        "INSERT INTO duplicate_ignores (track_a_id, track_b_id, created_at)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(track_a_id, track_b_id) DO NOTHING",
        params![
            canonical.track_a_id.to_string(),
            canonical.track_b_id.to_string(),
            canonical.created_at.to_rfc3339(),
        ],
    )?;
    Ok(())
}

pub(crate) fn delete_local_duplicate_ignore(
    conn: &Connection,
    track_a_id: Uuid,
    track_b_id: Uuid,
) -> Result<bool, CoreError> {
    let (a, b) = DuplicateIgnore::canonical_pair(track_a_id, track_b_id)?;
    let deleted = conn.execute(
        "DELETE FROM duplicate_ignores
         WHERE track_a_id = ?1 AND track_b_id = ?2",
        params![a.to_string(), b.to_string()],
    )?;
    Ok(deleted > 0)
}

pub(crate) fn list_duplicate_ignores_conn(
    conn: &Connection,
) -> Result<Vec<DuplicateIgnore>, CoreError> {
    let mut stmt = conn.prepare(
        "SELECT track_a_id, track_b_id, created_at
         FROM duplicate_ignores
         ORDER BY track_a_id ASC, track_b_id ASC",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (a_raw, b_raw, created_raw) = row?;
        out.push(DuplicateIgnore {
            track_a_id: Uuid::parse_str(&a_raw)?,
            track_b_id: Uuid::parse_str(&b_raw)?,
            created_at: parse_dt(&created_raw)?,
        });
    }
    Ok(out)
}
