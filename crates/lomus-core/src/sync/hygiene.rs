use super::SyncSessionInner;
use super::pull::{materialize_pulled_deltas_filtering, pending_outbox_entity_sets, pull_deltas};
use crate::blob_transfer::place_existing_track_into_missing_playlists;
use crate::domain::{DuplicateIgnore, Track};
use crate::error::CoreError;
use crate::protocol::{
    ConsolidateDuplicatesRequest, ConsolidateDuplicatesResponse, DeleteDuplicateIgnoreResponse,
    DuplicateIgnoreRequest, DuplicateIgnoreResponse,
};
use std::collections::HashSet;
use uuid::Uuid;

async fn pull_and_materialize_with_ctx(session: &SyncSessionInner) -> Result<(), CoreError> {
    let deltas = pull_deltas(&session.store, session.remote.as_ref()).await?;
    let (pending_tracks, pending_playlists) = pending_outbox_entity_sets(&session.store)?;
    let mut disk_ctx = session.disk_context();
    let _ = materialize_pulled_deltas_filtering(
        &mut disk_ctx,
        &deltas,
        &pending_tracks,
        &pending_playlists,
    )?;
    Ok(())
}

fn place_track_into_playlists_if_local(
    session: &SyncSessionInner,
    track: &Track,
    playlist_ids: &[Uuid],
) -> Result<(), CoreError> {
    if playlist_ids.is_empty() {
        return Ok(());
    }
    let id_set: HashSet<Uuid> = playlist_ids.iter().copied().collect();
    let target_names: Vec<String> = session
        .store
        .list_playlists()?
        .into_iter()
        .filter(|p| p.deleted_at.is_none() && id_set.contains(&p.playlist_id))
        .map(|p| p.name)
        .collect();
    if target_names.is_empty() {
        return Ok(());
    }
    let existing_local = session.store.list_local_files()?.into_iter().find(|lf| {
        lf.track_id == Some(track.track_id)
            || (lf.codec == track.codec && lf.stream_hash == track.stream_hash)
    });
    if let Some(lf) = existing_local {
        let existing_abs = session.library_root.join(&lf.relative_path);
        if existing_abs.exists() {
            let mut disk_ctx = session.disk_context();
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

pub(super) async fn ignore_duplicate_pair_with_ctx(
    session: &SyncSessionInner,
    track_a_id: Uuid,
    track_b_id: Uuid,
) -> Result<DuplicateIgnoreResponse, CoreError> {
    let (a, b) = DuplicateIgnore::canonical_pair(track_a_id, track_b_id)?;
    let body = session
        .remote
        .ignore_duplicate_pair(&DuplicateIgnoreRequest {
            track_a_id: a,
            track_b_id: b,
        })
        .await?;
    session.store.record_duplicate_ignore(&body.ignore)?;
    pull_and_materialize_with_ctx(session).await?;
    Ok(body)
}

pub(super) async fn remove_duplicate_ignore_with_ctx(
    session: &SyncSessionInner,
    track_a_id: Uuid,
    track_b_id: Uuid,
) -> Result<DeleteDuplicateIgnoreResponse, CoreError> {
    let (a, b) = DuplicateIgnore::canonical_pair(track_a_id, track_b_id)?;
    let body = session
        .remote
        .remove_duplicate_ignore(&DuplicateIgnoreRequest {
            track_a_id: a,
            track_b_id: b,
        })
        .await?;
    let _ = session.store.remove_duplicate_ignore(a, b)?;
    pull_and_materialize_with_ctx(session).await?;
    Ok(body)
}

pub(super) async fn consolidate_duplicates_with_ctx(
    session: &SyncSessionInner,
    kept_track_id: Uuid,
    dropped_track_ids: &[Uuid],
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

    let (pending_tracks, _) = pending_outbox_entity_sets(&session.store)?;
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

    let body = session
        .remote
        .consolidate_duplicates(&ConsolidateDuplicatesRequest {
            kept_track_id,
            dropped_track_ids: dropped_track_ids.to_vec(),
        })
        .await?;

    pull_and_materialize_with_ctx(session).await?;
    place_track_into_playlists_if_local(session, &body.kept_track, &body.merged_playlist_ids)?;

    Ok(body)
}

pub(super) async fn restore_trashed_track_with_ctx(
    session: &SyncSessionInner,
    track_id: Uuid,
) -> Result<Track, CoreError> {
    let body = session.remote.restore_trashed_track(track_id).await?;

    pull_and_materialize_with_ctx(session).await?;
    place_track_into_playlists_if_local(session, &body.track, &body.restored_playlist_ids)?;

    session
        .store
        .list_tracks()?
        .into_iter()
        .find(|t| t.track_id == track_id)
        .ok_or(CoreError::TrackNotFound(track_id))
}
