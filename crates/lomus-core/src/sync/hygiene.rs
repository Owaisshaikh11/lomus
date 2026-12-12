use super::SyncDiskContext;
use super::pull::{materialize_pulled_deltas, pull_deltas};
use crate::credentials::CredentialStore;
use crate::domain::DuplicateIgnore;
use crate::error::CoreError;
use crate::fs_ops::RealFsOps;
use crate::protocol::{
    DeleteDuplicateIgnoreResponse, DuplicateIgnoreRequest, DuplicateIgnoreResponse,
};
use crate::store::LocalStore;
use serde::de::DeserializeOwned;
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
    build_req: impl FnOnce(&reqwest::Client, &str) -> reqwest::RequestBuilder,
) -> Result<T, CoreError> {
    let url = format!(
        "{}/hygiene/duplicate-ignores",
        device.server_url.trim_end_matches('/')
    );
    let resp = build_req(&device.http, &url)
        .bearer_auth(&device.token)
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
    Ok(resp.json().await?)
}

async fn pull_and_materialize(
    store: &LocalStore,
    device: &HygieneDeviceContext,
) -> Result<(), CoreError> {
    let deltas = pull_deltas(store, &device.http, &device.server_url, &device.token).await?;
    let mut disk_ctx = SyncDiskContext {
        store,
        library_root: &device.library_root,
        fs_ops: &RealFsOps,
        deferred_count: 0,
        warnings: Vec::new(),
    };
    materialize_pulled_deltas(&mut disk_ctx, &deltas)?;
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
    let body: DuplicateIgnoreResponse = send_hygiene_request(&device, |http, url| {
        http.post(url).json(&DuplicateIgnoreRequest {
            track_a_id: a,
            track_b_id: b,
        })
    })
    .await?;
    store.record_duplicate_ignore(&body.ignore)?;
    pull_and_materialize(store, &device).await?;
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
    let body: DeleteDuplicateIgnoreResponse = send_hygiene_request(&device, |http, url| {
        http.delete(url)
            .query(&[("track_a_id", a), ("track_b_id", b)])
    })
    .await?;
    let _ = store.remove_duplicate_ignore(a, b)?;
    pull_and_materialize(store, &device).await?;
    Ok(body)
}
