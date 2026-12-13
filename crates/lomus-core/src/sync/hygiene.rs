use super::SyncDiskContext;
use super::parse_http_error;
use super::pull::{materialize_pulled_deltas_filtering, pending_outbox_entity_sets, pull_deltas};
use crate::blob_transfer::place_existing_track_into_missing_playlists;
use crate::credentials::CredentialStore;
use crate::domain::{DuplicateIgnore, Track};
use crate::error::CoreError;
use crate::fs_ops::{FsOps, RealFsOps};
use crate::protocol::{
    ConsolidateDuplicatesRequest, ConsolidateDuplicatesResponse, DeleteDuplicateIgnoreResponse,
    DuplicateIgnoreRequest, DuplicateIgnoreResponse, RestoreTrashedTrackResponse,
};
use crate::store::LocalStore;
use serde::de::DeserializeOwned;
use std::collections::HashSet;
use std::path::PathBuf;
use uuid::Uuid;

struct HygieneDeviceContext {
    server_url: String,
    library_root: PathBuf,
    token: String,
    http: reqwest::Client,
}

fn load_hygiene_device_context(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
) -> Result<HygieneDeviceContext, CoreError> {
    let device_id = store.get_device_id()?.ok_or(CoreError::NotInitialized)?;
    let server_url = store.get_server_url()?.ok_or(CoreError::NotInitialized)?;
    let library_root = store.get_library_root()?.ok_or(CoreError::NotInitialized)?;
    let token = credentials
        .load_token(device_id)?
        .ok_or(CoreError::NotInitialized)?;
    Ok(HygieneDeviceContext {
        server_url,
        library_root,
        token,
        http: reqwest::Client::new(),
    })
}

async fn send_hygiene_request<T: DeserializeOwned>(
    device: &HygieneDeviceContext,
    path: &str,
    build_req: impl FnOnce(&reqwest::Client, &str) -> reqwest::RequestBuilder,
) -> Result<T, CoreError> {
    let url = format!("{}{}", device.server_url.trim_end_matches('/'), path);
    let resp = build_req(&device.http, &url)
        .bearer_auth(&device.token)
        .send()
        .await?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(parse_http_error(status, body));
    }
    Ok(resp.json().await?)
}

async fn pull_and_materialize_with_fs(
    store: &LocalStore,
    device: &HygieneDeviceContext,
    fs_ops: &dyn FsOps,
) -> Result<(), CoreError> {
    let deltas = pull_deltas(store, &device.http, &device.server_url, &device.token).await?;
    let (pending_tracks, pending_playlists) = pending_outbox_entity_sets(store)?;
    let mut disk_ctx = SyncDiskContext {
        store,
        library_root: &device.library_root,
        fs_ops,
        deferred_count: 0,
        warnings: Vec::new(),
    };
    let _ = materialize_pulled_deltas_filtering(
        &mut disk_ctx,
        &deltas,
        &pending_tracks,
        &pending_playlists,
    )?;
    Ok(())
}

fn place_track_into_playlists_if_local(
    store: &LocalStore,
    device: &HygieneDeviceContext,
    fs_ops: &dyn FsOps,
    track: &Track,
    playlist_ids: &[Uuid],
) -> Result<(), CoreError> {
    if playlist_ids.is_empty() {
        return Ok(());
    }
    let id_set: HashSet<Uuid> = playlist_ids.iter().copied().collect();
    let target_names: Vec<String> = store
        .list_playlists()?
        .into_iter()
        .filter(|p| p.deleted_at.is_none() && id_set.contains(&p.playlist_id))
        .map(|p| p.name)
        .collect();
    if target_names.is_empty() {
        return Ok(());
    }
    let existing_local = store.list_local_files()?.into_iter().find(|lf| {
        lf.track_id == Some(track.track_id)
            || (lf.codec == track.codec && lf.stream_hash == track.stream_hash)
    });
    if let Some(lf) = existing_local {
        let existing_abs = device.library_root.join(&lf.relative_path);
        if existing_abs.exists() {
            let mut disk_ctx = SyncDiskContext {
                store,
                library_root: &device.library_root,
                fs_ops,
                deferred_count: 0,
                warnings: Vec::new(),
            };
            place_existing_track_into_missing_playlists(
                &mut disk_ctx,
                track,
                &existing_abs,
                &target_names,
            )?;
        }
    }
    Ok(())
}

/// Dismisses a near-duplicate **Track** pair via `POST /hygiene/duplicate-ignores`,
/// persists it in local SQLite, and pulls pending **Catalog** deltas.
pub async fn ignore_duplicate_pair(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
    track_a_id: Uuid,
    track_b_id: Uuid,
) -> Result<DuplicateIgnoreResponse, CoreError> {
    let (a, b) = DuplicateIgnore::canonical_pair(track_a_id, track_b_id)?;
    let device = load_hygiene_device_context(store, credentials)?;
    let body: DuplicateIgnoreResponse =
        send_hygiene_request(&device, "/hygiene/duplicate-ignores", |http, url| {
            http.post(url).json(&DuplicateIgnoreRequest {
                track_a_id: a,
                track_b_id: b,
            })
        })
        .await?;
    store.record_duplicate_ignore(&body.ignore)?;
    pull_and_materialize_with_fs(store, &device, &RealFsOps).await?;
    Ok(body)
}

/// Removes a dismissed near-duplicate **Track** pair via `DELETE /hygiene/duplicate-ignores`,
/// deletes it from local SQLite, and pulls pending **Catalog** deltas.
pub async fn remove_duplicate_ignore(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
    track_a_id: Uuid,
    track_b_id: Uuid,
) -> Result<DeleteDuplicateIgnoreResponse, CoreError> {
    let (a, b) = DuplicateIgnore::canonical_pair(track_a_id, track_b_id)?;
    let device = load_hygiene_device_context(store, credentials)?;
    let body: DeleteDuplicateIgnoreResponse =
        send_hygiene_request(&device, "/hygiene/duplicate-ignores", |http, url| {
            http.delete(url)
                .query(&[("track_a_id", a), ("track_b_id", b)])
        })
        .await?;
    let _ = store.remove_duplicate_ignore(a, b)?;
    pull_and_materialize_with_fs(store, &device, &RealFsOps).await?;
    Ok(body)
}

/// Consolidates near-duplicate **Tracks** via `POST /hygiene/consolidate`, pulls/materializes
/// the resulting **Catalog** deltas (moving dropped files to `.lomus/trash/` and writing
/// backfilled embedded tags), and copies `kept_track_id` into any newly merged local **Playlists**.
pub async fn consolidate_duplicates(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
    kept_track_id: Uuid,
    dropped_track_ids: &[Uuid],
    fs_ops: &dyn FsOps,
) -> Result<ConsolidateDuplicatesResponse, CoreError> {
    if dropped_track_ids.is_empty() {
        return Err(CoreError::InvalidArgument(
            "dropped_track_ids must contain at least one track_id".to_string(),
        ));
    }
    if dropped_track_ids.contains(&kept_track_id) {
        return Err(CoreError::InvalidArgument(
            "kept_track_id cannot appear in dropped_track_ids".to_string(),
        ));
    }

    let (pending_tracks, _) = pending_outbox_entity_sets(store)?;
    if pending_tracks.contains(&kept_track_id)
        || dropped_track_ids
            .iter()
            .any(|id| pending_tracks.contains(id))
    {
        return Err(CoreError::Conflict(
            "pending local edits exist for consolidated tracks; sync before consolidating"
                .to_string(),
        ));
    }

    let device = load_hygiene_device_context(store, credentials)?;
    let body: ConsolidateDuplicatesResponse =
        send_hygiene_request(&device, "/hygiene/consolidate", |http, url| {
            http.post(url).json(&ConsolidateDuplicatesRequest {
                kept_track_id,
                dropped_track_ids: dropped_track_ids.to_vec(),
            })
        })
        .await?;

    pull_and_materialize_with_fs(store, &device, fs_ops).await?;
    place_track_into_playlists_if_local(
        store,
        &device,
        fs_ops,
        &body.kept_track,
        &body.merged_playlist_ids,
    )?;

    Ok(body)
}

/// Reversibly restores a tombstoned/trashed **Track** from `<Library Root>/.lomus/trash/`
/// via `POST /hygiene/trash/{track_id}/restore`, restoring its tombstoned **Playlist Memberships**
/// without creating a false **Sync Conflict**, and materializes local files from trash.
pub async fn restore_trashed_track(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
    track_id: Uuid,
    fs_ops: &dyn FsOps,
) -> Result<Track, CoreError> {
    let device = load_hygiene_device_context(store, credentials)?;
    let path = format!("/hygiene/trash/{track_id}/restore");
    let body: RestoreTrashedTrackResponse =
        send_hygiene_request(&device, &path, |http, url| http.post(url)).await?;

    pull_and_materialize_with_fs(store, &device, fs_ops).await?;
    place_track_into_playlists_if_local(
        store,
        &device,
        fs_ops,
        &body.track,
        &body.restored_playlist_ids,
    )?;

    store
        .list_tracks()?
        .into_iter()
        .find(|t| t.track_id == track_id)
        .ok_or(CoreError::TrackNotFound(track_id))
}
