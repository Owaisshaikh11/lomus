use super::queries::{
    list_playlist_memberships_conn, list_playlists_conn, list_tracks_conn, upsert_local_cover_art,
    upsert_local_membership, upsert_local_playlist, upsert_local_track, upsert_local_track_tag,
};
use super::{extract_outbox_entity_sets, read_pending_outbox};
use crate::domain::{
    CatalogEntityType, CoverArtBlob, MutationOp, Playlist, PlaylistMembership, SyncConflict, Track,
    TrackTag,
};
use crate::error::CoreError;
use crate::protocol::{CatalogDeltaEntry, CatalogSnapshotResponse};
use crate::store::{LocalStore, get_kv, set_kv, upsert_local_sync_conflict};
use chrono::Utc;
use rusqlite::params;
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

impl LocalStore {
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

    /// Applies a full **Catalog** snapshot (`GET /catalog/snapshot`) atomically after `410 Gone`,
    /// preserving pending `sync_outbox` items and returning synthetic deltas for disk materialization.
    pub fn apply_snapshot_and_advance_seq(
        &self,
        snapshot: &CatalogSnapshotResponse,
    ) -> Result<Vec<CatalogDeltaEntry>, CoreError> {
        self.with_tx(|conn| {
            let previous_seq = get_kv(conn, "last_pulled_seq")?
                .and_then(|s| s.parse::<i64>().ok())
                .unwrap_or(0);
            let now = Utc::now();
            let device_id = get_kv(conn, "device_id")?
                .and_then(|raw| Uuid::parse_str(&raw).ok())
                .unwrap_or_else(Uuid::nil);

            let outbox = read_pending_outbox(conn)?;
            let pending = extract_outbox_entity_sets(&outbox);
            let mut pending_playlists = pending.playlists;
            for &(pid, _) in &pending.memberships {
                pending_playlists.insert(pid);
            }
            let pending_tracks = pending.tracks;
            let pending_memberships = pending.memberships;
            let pending_tags = pending.tags;

            let snap_playlists: HashSet<Uuid> =
                snapshot.playlists.iter().map(|p| p.playlist_id).collect();
            let snap_tracks: HashSet<Uuid> = snapshot.tracks.iter().map(|t| t.track_id).collect();
            let snap_memberships: HashSet<(Uuid, Uuid)> = snapshot
                .playlist_memberships
                .iter()
                .map(|m| (m.playlist_id, m.track_id))
                .collect();
            let snap_tags: HashSet<(Uuid, String)> = snapshot
                .track_tags
                .iter()
                .map(|t| (t.track_id, t.field_name.clone()))
                .collect();

            let mut existing_playlists: HashMap<Uuid, Playlist> = HashMap::new();
            for p in list_playlists_conn(conn)? {
                existing_playlists.insert(p.playlist_id, p);
            }
            let mut existing_tracks: HashMap<Uuid, Track> = HashMap::new();
            for t in list_tracks_conn(conn)? {
                existing_tracks.insert(t.track_id, t);
            }
            let existing_memberships = list_playlist_memberships_conn(conn)?;

            let mut synthetic = Vec::new();
            let mut push_synthetic =
                |entity_type: CatalogEntityType,
                 entity_id: String,
                 op: MutationOp,
                 payload: serde_json::Value| {
                    synthetic.push(CatalogDeltaEntry {
                        seq: snapshot.current_seq,
                        entity_type,
                        entity_id,
                        op,
                        payload,
                        origin_device_id: device_id,
                        created_at: now,
                    });
                };

            for m in existing_memberships {
                let key = (m.playlist_id, m.track_id);
                if m.deleted_at.is_none()
                    && !snap_memberships.contains(&key)
                    && !pending_memberships.contains(&key)
                {
                    let mut tomb = m;
                    tomb.deleted_at = Some(now);
                    tomb.deleted_by = Some(device_id);
                    upsert_local_membership(conn, &tomb)?;
                    push_synthetic(
                        CatalogEntityType::PlaylistMembership,
                        format!("{}:{}", tomb.playlist_id, tomb.track_id),
                        MutationOp::Tombstone,
                        serde_json::to_value(&tomb)?,
                    );
                }
            }

            for t in existing_tracks.values() {
                if t.deleted_at.is_none()
                    && !snap_tracks.contains(&t.track_id)
                    && !pending_tracks.contains(&t.track_id)
                {
                    let mut tomb = t.clone();
                    tomb.deleted_at = Some(now);
                    tomb.deleted_by = Some(device_id);
                    upsert_local_track(conn, &tomb)?;
                    push_synthetic(
                        CatalogEntityType::Track,
                        tomb.track_id.to_string(),
                        MutationOp::Tombstone,
                        serde_json::to_value(&tomb)?,
                    );
                }
            }

            for p in existing_playlists.values() {
                if p.deleted_at.is_none()
                    && !snap_playlists.contains(&p.playlist_id)
                    && !pending_playlists.contains(&p.playlist_id)
                {
                    let mut tomb = p.clone();
                    tomb.deleted_at = Some(now);
                    tomb.deleted_by = Some(device_id);
                    upsert_local_playlist(conn, &tomb)?;
                    push_synthetic(
                        CatalogEntityType::Playlist,
                        tomb.playlist_id.to_string(),
                        MutationOp::Tombstone,
                        serde_json::to_value(&tomb)?,
                    );
                }
            }

            for p in &snapshot.playlists {
                let was_deleted = existing_playlists
                    .get(&p.playlist_id)
                    .is_some_and(|e| e.deleted_at.is_some());
                upsert_local_playlist(conn, p)?;
                push_synthetic(
                    CatalogEntityType::Playlist,
                    p.playlist_id.to_string(),
                    if was_deleted {
                        MutationOp::Resurrect
                    } else {
                        MutationOp::Upsert
                    },
                    serde_json::to_value(p)?,
                );
            }

            for t in &snapshot.tracks {
                let was_deleted = existing_tracks
                    .get(&t.track_id)
                    .is_some_and(|e| e.deleted_at.is_some());
                upsert_local_track(conn, t)?;
                push_synthetic(
                    CatalogEntityType::Track,
                    t.track_id.to_string(),
                    if was_deleted {
                        MutationOp::Resurrect
                    } else {
                        MutationOp::Upsert
                    },
                    serde_json::to_value(t)?,
                );
            }

            for m in &snapshot.playlist_memberships {
                upsert_local_membership(conn, m)?;
                push_synthetic(
                    CatalogEntityType::PlaylistMembership,
                    format!("{}:{}", m.playlist_id, m.track_id),
                    MutationOp::Upsert,
                    serde_json::to_value(m)?,
                );
            }

            for tag in &snapshot.track_tags {
                upsert_local_track_tag(conn, tag)?;
                push_synthetic(
                    CatalogEntityType::TrackTag,
                    format!("{}:{}", tag.track_id, tag.field_name),
                    MutationOp::Upsert,
                    serde_json::to_value(tag)?,
                );
            }

            // Remove stale track_tags cleared on the server for snapshot tracks unless pending locally.
            let mut existing_tag_rows = Vec::new();
            {
                let mut stmt = conn.prepare("SELECT track_id, field_name FROM track_tags")?;
                let rows = stmt.query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?;
                for row in rows {
                    existing_tag_rows.push(row?);
                }
            }
            for (tid_raw, field_name) in existing_tag_rows {
                let Ok(tid) = Uuid::parse_str(&tid_raw) else {
                    continue;
                };
                if snap_tracks.contains(&tid)
                    && !snap_tags.contains(&(tid, field_name.clone()))
                    && !pending_tags.contains(&(tid, field_name.clone()))
                {
                    conn.execute(
                        "DELETE FROM track_tags WHERE track_id = ?1 AND field_name = ?2",
                        params![tid_raw, field_name],
                    )?;
                }
            }

            for art in &snapshot.cover_art_blobs {
                upsert_local_cover_art(conn, art)?;
            }
            for conflict in &snapshot.sync_conflicts {
                upsert_local_sync_conflict(conn, conflict)?;
            }

            let target_seq = snapshot.current_seq.max(previous_seq);
            set_kv(conn, "last_pulled_seq", &target_seq.to_string())?;
            Ok(synthetic)
        })
    }
}
