use super::SyncDiskContext;
use super::fs_align::{
    align_local_playlist_dir, align_local_track_filenames, delete_membership_local_file,
    materialize_track_tags_on_disk, restore_track_from_trash_if_needed,
    trash_or_delete_track_files,
};
use super::parse_http_error;
use crate::audio::EMBEDDED_TAG_FIELDS;
use crate::domain::{CatalogEntityType, Playlist, PlaylistMembership, Track, TrackTag};
use crate::error::CoreError;
use crate::protocol::{CatalogDeltaEntry, CatalogDeltasResponse, CatalogSnapshotResponse};
use crate::store::{LocalStore, extract_outbox_entity_sets};
use reqwest::StatusCode;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;
use uuid::Uuid;

pub(super) async fn pull_deltas(
    store: &LocalStore,
    client: &reqwest::Client,
    server_url: &str,
    token: &str,
) -> Result<Vec<CatalogDeltaEntry>, CoreError> {
    let since_seq = store.get_last_pulled_seq()?;
    let resp = client
        .get(format!("{server_url}/catalog/deltas"))
        .query(&[("since_seq", since_seq)])
        .bearer_auth(token)
        .send()
        .await?;

    let status = resp.status();
    if status == StatusCode::GONE {
        return pull_snapshot_fallback(store, client, server_url, token).await;
    }
    if !status.is_success() {
        return Err(parse_http_error(
            status,
            resp.text().await.unwrap_or_default(),
        ));
    }

    let body: CatalogDeltasResponse = resp.json().await?;
    store.apply_deltas_and_advance_seq(&body.deltas, body.current_seq)?;
    Ok(body.deltas)
}

pub(super) async fn fetch_catalog_snapshot(
    client: &reqwest::Client,
    server_url: &str,
    token: &str,
) -> Result<CatalogSnapshotResponse, CoreError> {
    let snap_resp = client
        .get(format!("{server_url}/catalog/snapshot"))
        .bearer_auth(token)
        .send()
        .await?;
    let snap_status = snap_resp.status();
    if !snap_status.is_success() {
        return Err(parse_http_error(
            snap_status,
            snap_resp.text().await.unwrap_or_default(),
        ));
    }
    Ok(snap_resp.json().await?)
}

pub(super) async fn confirm_snapshot_deltas(
    store: &LocalStore,
    client: &reqwest::Client,
    server_url: &str,
    token: &str,
    since_seq: i64,
) -> Result<Option<Vec<CatalogDeltaEntry>>, CoreError> {
    let delta_resp = client
        .get(format!("{server_url}/catalog/deltas"))
        .query(&[("since_seq", since_seq)])
        .bearer_auth(token)
        .send()
        .await?;
    let delta_status = delta_resp.status();
    if delta_status == StatusCode::GONE {
        return Ok(None);
    }
    if !delta_status.is_success() {
        return Err(parse_http_error(
            delta_status,
            delta_resp.text().await.unwrap_or_default(),
        ));
    }
    let body: CatalogDeltasResponse = delta_resp.json().await?;
    store.apply_deltas_and_advance_seq(&body.deltas, body.current_seq)?;
    Ok(Some(body.deltas))
}

async fn pull_snapshot_fallback(
    store: &LocalStore,
    client: &reqwest::Client,
    server_url: &str,
    token: &str,
) -> Result<Vec<CatalogDeltaEntry>, CoreError> {
    for attempt in 0..2 {
        let snapshot = fetch_catalog_snapshot(client, server_url, token).await?;
        let mut combined = store.apply_snapshot_and_advance_seq(&snapshot)?;

        // Confirm the snapshot cursor to the server via /catalog/deltas so device_sync_state.last_pulled_seq
        // advances and any deltas committed concurrently during snapshot fetch are captured.
        match confirm_snapshot_deltas(store, client, server_url, token, snapshot.current_seq)
            .await?
        {
            Some(deltas) => {
                combined.extend(deltas);
                return Ok(combined);
            }
            None if attempt == 0 => continue,
            None => {
                return Err(CoreError::ServerError {
                    status: StatusCode::GONE.as_u16(),
                    body: "catalog changelog pruned repeatedly during snapshot fallback".into(),
                });
            }
        }
    }

    unreachable!("pull_snapshot_fallback returns on success or non-retryable error")
}

pub(super) fn materialize_pulled_deltas(
    ctx: &mut SyncDiskContext<'_>,
    deltas: &[CatalogDeltaEntry],
) -> Result<(), CoreError> {
    let empty = HashSet::new();
    let _ = materialize_pulled_deltas_filtering(ctx, deltas, &empty, &empty)?;
    Ok(())
}

pub(super) fn materialize_pulled_deltas_filtering(
    ctx: &mut SyncDiskContext<'_>,
    deltas: &[CatalogDeltaEntry],
    skip_tracks: &HashSet<Uuid>,
    skip_playlists: &HashSet<Uuid>,
) -> Result<(Vec<Uuid>, Vec<Uuid>), CoreError> {
    if deltas.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }

    let mut touched_tracks = HashSet::new();
    let mut tagged_tracks = HashSet::new();
    let mut touched_memberships = HashSet::new();
    let mut deferred_tracks = Vec::new();
    let mut deferred_playlists = Vec::new();

    for delta in deltas {
        match delta.entity_type {
            CatalogEntityType::Track => {
                let t: Track = serde_json::from_value(delta.payload.clone())?;
                if skip_tracks.contains(&t.track_id) {
                    if !deferred_tracks.contains(&t.track_id) {
                        deferred_tracks.push(t.track_id);
                    }
                } else {
                    touched_tracks.insert(t.track_id);
                }
            }
            CatalogEntityType::TrackTag => {
                let tag: TrackTag = serde_json::from_value(delta.payload.clone())?;
                if EMBEDDED_TAG_FIELDS.contains(&tag.field_name.as_str()) {
                    if skip_tracks.contains(&tag.track_id) {
                        if !deferred_tracks.contains(&tag.track_id) {
                            deferred_tracks.push(tag.track_id);
                        }
                    } else {
                        tagged_tracks.insert(tag.track_id);
                        touched_tracks.insert(tag.track_id);
                    }
                }
            }
            CatalogEntityType::Playlist => {
                let playlist: Playlist = serde_json::from_value(delta.payload.clone())?;
                if skip_playlists.contains(&playlist.playlist_id) {
                    if !deferred_playlists.contains(&playlist.playlist_id) {
                        deferred_playlists.push(playlist.playlist_id);
                    }
                } else {
                    align_local_playlist_dir(ctx, &playlist)?;
                }
            }
            CatalogEntityType::PlaylistMembership => {
                let m: PlaylistMembership = serde_json::from_value(delta.payload.clone())?;
                if skip_tracks.contains(&m.track_id) {
                    if !deferred_tracks.contains(&m.track_id) {
                        deferred_tracks.push(m.track_id);
                    }
                } else if skip_playlists.contains(&m.playlist_id) {
                    if !deferred_playlists.contains(&m.playlist_id) {
                        deferred_playlists.push(m.playlist_id);
                    }
                } else {
                    touched_memberships.insert((m.playlist_id, m.track_id));
                    touched_tracks.insert(m.track_id);
                }
            }
            CatalogEntityType::CoverArt
            | CatalogEntityType::SyncConflict
            | CatalogEntityType::DuplicateIgnore => {}
        }
    }

    let tracks_by_id: HashMap<Uuid, Track> = ctx
        .store
        .list_tracks()?
        .into_iter()
        .map(|t| (t.track_id, t))
        .collect();
    let memberships_by_key: HashMap<(Uuid, Uuid), PlaylistMembership> = ctx
        .store
        .list_playlist_memberships()?
        .into_iter()
        .map(|m| ((m.playlist_id, m.track_id), m))
        .collect();

    for (playlist_id, track_id) in touched_memberships {
        let track_live = tracks_by_id
            .get(&track_id)
            .is_some_and(|t| t.deleted_at.is_none());
        let membership_deleted = memberships_by_key
            .get(&(playlist_id, track_id))
            .is_some_and(|m| m.deleted_at.is_some());
        if track_live && membership_deleted {
            delete_membership_local_file(ctx, playlist_id, track_id)?;
        }
    }

    for track_id in touched_tracks {
        let Some(track) = tracks_by_id.get(&track_id) else {
            continue;
        };
        if track.deleted_at.is_some() {
            trash_or_delete_track_files(ctx, track)?;
        } else {
            let restored = restore_track_from_trash_if_needed(ctx, track_id)?;
            align_local_track_filenames(ctx, track_id)?;
            if tagged_tracks.contains(&track_id) || restored {
                materialize_track_tags_on_disk(ctx, track_id)?;
            }
        }
    }

    Ok((deferred_tracks, deferred_playlists))
}

pub(super) fn tracks_with_unscanned_disk_edits(
    store: &LocalStore,
    library_root: &Path,
) -> Result<HashSet<Uuid>, CoreError> {
    let mut modified = HashSet::new();
    for lf in store.list_local_files()? {
        let Some(track_id) = lf.track_id else {
            continue;
        };
        let path = library_root.join(&lf.relative_path);
        if let Ok(meta) = fs::metadata(&path) {
            let file_size = meta.len() as i64;
            let mtime_ns = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_nanos() as i64)
                .unwrap_or(0);
            if file_size != lf.file_size || mtime_ns != lf.mtime_ns {
                modified.insert(track_id);
            }
        }
    }
    Ok(modified)
}

pub(super) fn pending_outbox_entity_sets(
    store: &LocalStore,
) -> Result<(HashSet<Uuid>, HashSet<Uuid>), CoreError> {
    let outbox = store.pending_outbox()?;
    let sets = extract_outbox_entity_sets(&outbox);
    Ok((sets.tracks, sets.playlists))
}
