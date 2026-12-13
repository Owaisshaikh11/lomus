use super::pull::{materialize_pulled_deltas_filtering, pending_outbox_entity_sets, pull_deltas};
use super::{SyncContext, SyncDiskContext, load_sync_remote};
use crate::blob_transfer::place_existing_track_into_missing_playlists;
use crate::credentials::CredentialStore;
use crate::domain::{DuplicateIgnore, Track};
use crate::error::CoreError;
use crate::fs_ops::{FsOps, RealFsOps};
use crate::protocol::{
    ConsolidateDuplicatesRequest, ConsolidateDuplicatesResponse, DeleteDuplicateIgnoreResponse,
    DuplicateIgnoreRequest, DuplicateIgnoreResponse,
};
use crate::store::LocalStore;
use std::collections::HashSet;
use uuid::Uuid;

async fn pull_and_materialize_with_ctx(ctx: &SyncContext<'_>) -> Result<(), CoreError> {
    let deltas = pull_deltas(ctx.store, ctx.remote).await?;
    let (pending_tracks, pending_playlists) = pending_outbox_entity_sets(ctx.store)?;
    let mut disk_ctx = SyncDiskContext {
        store: ctx.store,
        library_root: ctx.library_root,
        fs_ops: ctx.fs_ops,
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
    ctx: &SyncContext<'_>,
    track: &Track,
    playlist_ids: &[Uuid],
) -> Result<(), CoreError> {
    if playlist_ids.is_empty() {
        return Ok(());
    }
    let id_set: HashSet<Uuid> = playlist_ids.iter().copied().collect();
    let target_names: Vec<String> = ctx
        .store
        .list_playlists()?
        .into_iter()
        .filter(|p| p.deleted_at.is_none() && id_set.contains(&p.playlist_id))
        .map(|p| p.name)
        .collect();
    if target_names.is_empty() {
        return Ok(());
    }
    let existing_local = ctx.store.list_local_files()?.into_iter().find(|lf| {
        lf.track_id == Some(track.track_id)
            || (lf.codec == track.codec && lf.stream_hash == track.stream_hash)
    });
    if let Some(lf) = existing_local {
        let existing_abs = ctx.library_root.join(&lf.relative_path);
        if existing_abs.exists() {
            let mut disk_ctx = SyncDiskContext {
                store: ctx.store,
                library_root: ctx.library_root,
                fs_ops: ctx.fs_ops,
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
    let loaded = load_sync_remote(store, credentials)?;
    let ctx = SyncContext::from_loaded(store, credentials, &loaded, &RealFsOps);
    ignore_duplicate_pair_with_ctx(&ctx, track_a_id, track_b_id).await
}

pub(super) async fn ignore_duplicate_pair_with_ctx(
    ctx: &SyncContext<'_>,
    track_a_id: Uuid,
    track_b_id: Uuid,
) -> Result<DuplicateIgnoreResponse, CoreError> {
    let (a, b) = DuplicateIgnore::canonical_pair(track_a_id, track_b_id)?;
    let body = ctx
        .remote
        .ignore_duplicate_pair(&DuplicateIgnoreRequest {
            track_a_id: a,
            track_b_id: b,
        })
        .await?;
    ctx.store.record_duplicate_ignore(&body.ignore)?;
    pull_and_materialize_with_ctx(ctx).await?;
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
    let loaded = load_sync_remote(store, credentials)?;
    let ctx = SyncContext::from_loaded(store, credentials, &loaded, &RealFsOps);
    remove_duplicate_ignore_with_ctx(&ctx, track_a_id, track_b_id).await
}

pub(super) async fn remove_duplicate_ignore_with_ctx(
    ctx: &SyncContext<'_>,
    track_a_id: Uuid,
    track_b_id: Uuid,
) -> Result<DeleteDuplicateIgnoreResponse, CoreError> {
    let (a, b) = DuplicateIgnore::canonical_pair(track_a_id, track_b_id)?;
    let body = ctx
        .remote
        .remove_duplicate_ignore(&DuplicateIgnoreRequest {
            track_a_id: a,
            track_b_id: b,
        })
        .await?;
    let _ = ctx.store.remove_duplicate_ignore(a, b)?;
    pull_and_materialize_with_ctx(ctx).await?;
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
    let loaded = load_sync_remote(store, credentials)?;
    let ctx = SyncContext::from_loaded(store, credentials, &loaded, fs_ops);
    consolidate_duplicates_with_ctx(&ctx, kept_track_id, dropped_track_ids).await
}

pub(super) async fn consolidate_duplicates_with_ctx(
    ctx: &SyncContext<'_>,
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

    let (pending_tracks, _) = pending_outbox_entity_sets(ctx.store)?;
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

    let body = ctx
        .remote
        .consolidate_duplicates(&ConsolidateDuplicatesRequest {
            kept_track_id,
            dropped_track_ids: dropped_track_ids.to_vec(),
        })
        .await?;

    pull_and_materialize_with_ctx(ctx).await?;
    place_track_into_playlists_if_local(ctx, &body.kept_track, &body.merged_playlist_ids)?;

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
    let loaded = load_sync_remote(store, credentials)?;
    let ctx = SyncContext::from_loaded(store, credentials, &loaded, fs_ops);
    restore_trashed_track_with_ctx(&ctx, track_id).await
}

pub(super) async fn restore_trashed_track_with_ctx(
    ctx: &SyncContext<'_>,
    track_id: Uuid,
) -> Result<Track, CoreError> {
    let body = ctx.remote.restore_trashed_track(track_id).await?;

    pull_and_materialize_with_ctx(ctx).await?;
    place_track_into_playlists_if_local(ctx, &body.track, &body.restored_playlist_ids)?;

    ctx.store
        .list_tracks()?
        .into_iter()
        .find(|t| t.track_id == track_id)
        .ok_or(CoreError::TrackNotFound(track_id))
}
