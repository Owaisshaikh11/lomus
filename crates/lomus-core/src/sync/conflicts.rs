use super::SyncDiskContext;
use super::pull::{materialize_pulled_deltas, pull_deltas};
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
    let device_id = store.get_device_id()?.ok_or(CoreError::NotInitialized)?;
    let server_url = store.get_server_url()?.ok_or(CoreError::NotInitialized)?;
    let library_root = store.get_library_root()?.ok_or(CoreError::NotInitialized)?;
    let token = credentials
        .load_token(device_id)?
        .ok_or(CoreError::NotInitialized)?;

    let client = reqwest::Client::new();
    let url = format!(
        "{}/conflicts/{}/resolve",
        server_url.trim_end_matches('/'),
        conflict_id
    );
    let resp = client
        .post(&url)
        .bearer_auth(&token)
        .json(&ResolveConflictRequest { action })
        .send()
        .await?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(CoreError::ServerError {
            status: status.as_u16(),
            body,
        });
    }
    let body: ResolveConflictResponse = resp.json().await?;
    store.record_sync_conflict(&body.conflict)?;
    let _ = store.prune_resolved_conflicts(Utc::now())?;
    let deltas = pull_deltas(store, &client, &server_url, &token).await?;
    let mut ctx = SyncDiskContext {
        store,
        library_root: &library_root,
        fs_ops: &RealFsOps,
        deferred_count: 0,
        warnings: Vec::new(),
    };
    materialize_pulled_deltas(&mut ctx, &deltas)?;
    let _ = store.prune_resolved_conflicts(Utc::now())?;
    let _ = store.gc_local_cover_art(&library_root)?;
    Ok(body)
}
