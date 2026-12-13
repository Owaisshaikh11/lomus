use super::pull::{materialize_pulled_deltas, pull_deltas};
use super::{SyncContext, SyncDiskContext, load_sync_remote};
use crate::credentials::CredentialStore;
use crate::domain::ConflictResolution;
use crate::error::CoreError;
use crate::fs_ops::RealFsOps;
use crate::protocol::{ResolveConflictRequest, ResolveConflictResponse};
use crate::store::LocalStore;
use chrono::Utc;
use uuid::Uuid;

/// Resolves a **Sync Conflict** via `POST /conflicts/{id}/resolve`, updates local SQLite
/// with the resolved conflict and any published revert delta, and prunes old resolved rows.
pub async fn resolve_conflict(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
    conflict_id: Uuid,
    action: ConflictResolution,
) -> Result<ResolveConflictResponse, CoreError> {
    let loaded = load_sync_remote(store, credentials)?;
    let ctx = SyncContext::from_loaded(store, credentials, &loaded, &RealFsOps);
    resolve_conflict_with_ctx(&ctx, conflict_id, action).await
}

pub(super) async fn resolve_conflict_with_ctx(
    ctx: &SyncContext<'_>,
    conflict_id: Uuid,
    action: ConflictResolution,
) -> Result<ResolveConflictResponse, CoreError> {
    let body = ctx
        .remote
        .resolve_conflict(conflict_id, &ResolveConflictRequest { action })
        .await?;
    ctx.store.record_sync_conflict(&body.conflict)?;
    let _ = ctx.store.prune_resolved_conflicts(Utc::now())?;
    let deltas = pull_deltas(ctx.store, ctx.remote).await?;
    let mut disk_ctx = SyncDiskContext {
        store: ctx.store,
        library_root: ctx.library_root,
        fs_ops: ctx.fs_ops,
        deferred_count: 0,
        warnings: Vec::new(),
    };
    materialize_pulled_deltas(&mut disk_ctx, &deltas)?;
    let _ = ctx.store.prune_resolved_conflicts(Utc::now())?;
    let _ = ctx.store.gc_local_cover_art(ctx.library_root)?;
    Ok(body)
}
