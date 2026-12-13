use super::SyncDiskContext;
use super::load_sync_remote;
use super::pull::{materialize_pulled_deltas, pull_deltas};
use crate::credentials::CredentialStore;
use crate::domain::ConflictResolution;
use crate::error::CoreError;
use crate::fs_ops::RealFsOps;
use crate::protocol::{ResolveConflictRequest, ResolveConflictResponse};
use crate::remote::CatalogRemote;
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
    let body = loaded
        .remote
        .resolve_conflict(conflict_id, &ResolveConflictRequest { action })
        .await?;
    store.record_sync_conflict(&body.conflict)?;
    let _ = store.prune_resolved_conflicts(Utc::now())?;
    let deltas = pull_deltas(store, &loaded.remote).await?;
    let mut ctx = SyncDiskContext {
        store,
        library_root: &loaded.library_root,
        fs_ops: &RealFsOps,
        deferred_count: 0,
        warnings: Vec::new(),
    };
    materialize_pulled_deltas(&mut ctx, &deltas)?;
    let _ = store.prune_resolved_conflicts(Utc::now())?;
    let _ = store.gc_local_cover_art(&loaded.library_root)?;
    Ok(body)
}
