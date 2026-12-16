use super::SyncSessionInner;
use super::pull::{materialize_pulled_deltas, pull_deltas};
use crate::domain::ConflictResolution;
use crate::error::CoreError;
use crate::protocol::{ResolveConflictRequest, ResolveConflictResponse};
use chrono::Utc;
use uuid::Uuid;

pub(super) async fn resolve_conflict_with_ctx(
    session: &SyncSessionInner,
    conflict_id: Uuid,
    action: ConflictResolution,
) -> Result<ResolveConflictResponse, CoreError> {
    let body = session
        .remote
        .resolve_conflict(conflict_id, &ResolveConflictRequest { action })
        .await?;
    session.store.record_sync_conflict(&body.conflict)?;
    let _ = session.store.prune_resolved_conflicts(Utc::now())?;
    let deltas = pull_deltas(&session.store, session.remote.as_ref()).await?;
    let mut disk_ctx = session.disk_context();
    materialize_pulled_deltas(&mut disk_ctx, &deltas)?;
    let _ = session.store.prune_resolved_conflicts(Utc::now())?;
    let _ = session.store.gc_local_cover_art(&session.library_root)?;
    Ok(body)
}
