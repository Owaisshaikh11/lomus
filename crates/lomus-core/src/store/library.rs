use super::LocalStore;
use super::blobs::list_cover_art_blobs_conn;
use super::catalog::{
    list_all_track_tags_conn, list_playlist_memberships_conn, list_playlists_conn,
    list_tracks_conn, read_pending_outbox,
};
use crate::domain::{
    CatalogEntityType, CoverArtBlob, LibrarySnapshot, Playlist, PlaylistMembership, Track, TrackTag,
};
use crate::error::CoreError;
use rusqlite::Connection;
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

impl LocalStore {
    /// Returns the active **Catalog** state obtained by overlaying pending `sync_outbox`
    /// mutations onto the local SQLite catalog tables and excluding tombstoned entities.
    pub fn effective_library_snapshot(&self) -> Result<LibrarySnapshot, CoreError> {
        self.with_tx(effective_library_snapshot_conn)
    }

    /// Returns the effective `track_tags` for `track_id`, overlaying pending `sync_outbox`
    /// tag edits onto `track_tags`.
    pub fn effective_track_tags(&self, track_id: Uuid) -> Result<Vec<TrackTag>, CoreError> {
        let mut by_field: HashMap<String, TrackTag> = HashMap::new();
        for tag in self.list_track_tags(track_id)? {
            by_field.insert(tag.field_name.clone(), tag);
        }
        for item in self.pending_outbox()? {
            if item.entity_type == CatalogEntityType::TrackTag
                && let Ok(tag) = serde_json::from_value::<TrackTag>(item.payload)
                && tag.track_id == track_id
            {
                by_field.insert(tag.field_name.clone(), tag);
            }
        }
        let mut tags: Vec<TrackTag> = by_field.into_values().collect();
        tags.sort_by(|a, b| a.field_name.cmp(&b.field_name));
        Ok(tags)
    }

    pub(crate) fn track_in_catalog(&self, track_id: Uuid) -> Result<bool, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let exists: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM tracks WHERE track_id = ?1",
                rusqlite::params![track_id.to_string()],
                |row| row.get(0),
            )
            .ok();
        Ok(exists.is_some())
    }
}

pub(crate) fn effective_library_snapshot_conn(
    conn: &Connection,
) -> Result<LibrarySnapshot, CoreError> {
    let mut playlists: HashMap<Uuid, Playlist> = HashMap::new();
    for p in list_playlists_conn(conn)? {
        playlists.insert(p.playlist_id, p);
    }

    let mut tracks: HashMap<Uuid, Track> = HashMap::new();
    for t in list_tracks_conn(conn)? {
        tracks.insert(t.track_id, t);
    }

    let mut memberships: HashMap<(Uuid, Uuid), PlaylistMembership> = HashMap::new();
    for m in list_playlist_memberships_conn(conn)? {
        memberships.insert((m.playlist_id, m.track_id), m);
    }

    let mut track_tags: HashMap<(Uuid, String), TrackTag> = HashMap::new();
    for tag in list_all_track_tags_conn(conn)? {
        track_tags.insert((tag.track_id, tag.field_name.clone()), tag);
    }

    let mut cover_art_blobs: HashMap<String, CoverArtBlob> = HashMap::new();
    for (blob, _) in list_cover_art_blobs_conn(conn)? {
        cover_art_blobs.insert(blob.art_hash.clone(), blob);
    }

    for item in read_pending_outbox(conn)? {
        match item.entity_type {
            CatalogEntityType::Playlist => {
                if let Ok(p) = serde_json::from_value::<Playlist>(item.payload) {
                    playlists.insert(p.playlist_id, p);
                }
            }
            CatalogEntityType::Track => {
                if let Ok(t) = serde_json::from_value::<Track>(item.payload) {
                    tracks.insert(t.track_id, t);
                }
            }
            CatalogEntityType::PlaylistMembership => {
                if let Ok(m) = serde_json::from_value::<PlaylistMembership>(item.payload) {
                    memberships.insert((m.playlist_id, m.track_id), m);
                }
            }
            CatalogEntityType::TrackTag => {
                if let Ok(tag) = serde_json::from_value::<TrackTag>(item.payload) {
                    track_tags.insert((tag.track_id, tag.field_name.clone()), tag);
                }
            }
            CatalogEntityType::CoverArt => {
                if let Ok(blob) = serde_json::from_value::<CoverArtBlob>(item.payload) {
                    cover_art_blobs.insert(blob.art_hash.clone(), blob);
                }
            }
            CatalogEntityType::DuplicateIgnore | CatalogEntityType::SyncConflict => {}
        }
    }

    let mut active_playlists: Vec<Playlist> = playlists
        .into_values()
        .filter(|p| p.deleted_at.is_none())
        .collect();
    active_playlists.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.playlist_id.cmp(&b.playlist_id))
    });
    let active_playlist_ids: HashSet<Uuid> =
        active_playlists.iter().map(|p| p.playlist_id).collect();

    let mut active_tracks: Vec<Track> = tracks
        .into_values()
        .filter(|t| t.deleted_at.is_none())
        .collect();
    active_tracks.sort_by(|a, b| {
        a.canonical_filename
            .to_lowercase()
            .cmp(&b.canonical_filename.to_lowercase())
            .then_with(|| a.canonical_filename.cmp(&b.canonical_filename))
            .then_with(|| a.track_id.cmp(&b.track_id))
    });
    let active_track_ids: HashSet<Uuid> = active_tracks.iter().map(|t| t.track_id).collect();

    let mut active_memberships: Vec<PlaylistMembership> = memberships
        .into_values()
        .filter(|m| {
            m.deleted_at.is_none()
                && active_playlist_ids.contains(&m.playlist_id)
                && active_track_ids.contains(&m.track_id)
        })
        .collect();
    active_memberships.sort_by_key(|a| (a.playlist_id, a.track_id));

    let mut active_tags: Vec<TrackTag> = track_tags
        .into_values()
        .filter(|tag| active_track_ids.contains(&tag.track_id))
        .collect();
    active_tags.sort_by(|a, b| {
        a.track_id
            .cmp(&b.track_id)
            .then_with(|| a.field_name.cmp(&b.field_name))
    });

    let mut blobs: Vec<CoverArtBlob> = cover_art_blobs.into_values().collect();
    blobs.sort_by(|a, b| a.art_hash.cmp(&b.art_hash));

    Ok(LibrarySnapshot {
        playlists: active_playlists,
        tracks: active_tracks,
        memberships: active_memberships,
        track_tags: active_tags,
        cover_art_blobs: blobs,
    })
}
