use crate::credentials::CredentialStore;
use crate::domain::ScanSummary;
use crate::error::CoreError;
use crate::protocol::{
    ApiErrorBody, CatalogDeltasResponse, CatalogMutationsRequest, CatalogMutationsResponse,
    InitDeviceRequest, InitDeviceResponse, MutationItem,
};
use crate::scanner::scan_library;
use crate::store::LocalStore;
use reqwest::StatusCode;
use std::collections::HashSet;
use std::path::Path;

/// Arguments for initializing a **Device** via `POST /devices/init`.
pub struct InitOptions<'a> {
    pub server_url: &'a str,
    pub name: &'a str,
    pub platform: &'a str,
    pub bootstrap_secret: &'a str,
    pub library_root: &'a Path,
}

/// Summary returned by [`sync_device`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SyncSummary {
    pub scan: ScanSummary,
    pub pushed_mutations: usize,
    pub pulled_deltas: usize,
    pub last_pulled_seq: i64,
}

/// Registers a **Device** with `lomus-server` and persists credentials + registration locally.
pub async fn init_device(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
    opts: InitOptions<'_>,
) -> Result<InitDeviceResponse, CoreError> {
    let base_url = opts.server_url.trim_end_matches('/');
    let client = reqwest::Client::new();
    let resp = client
        .post(format!("{base_url}/devices/init"))
        .json(&InitDeviceRequest {
            name: opts.name.to_string(),
            platform: opts.platform.to_string(),
            bootstrap_secret: opts.bootstrap_secret.to_string(),
            tls_fingerprint: None,
        })
        .send()
        .await?;

    let status = resp.status();
    if !status.is_success() {
        return Err(parse_http_error(
            status,
            resp.text().await.unwrap_or_default(),
        ));
    }

    let body: InitDeviceResponse = resp.json().await?;
    credentials.save_token(body.device_id, &body.bearer_token)?;
    store.set_device_registration(body.device_id, base_url, opts.library_root)?;

    Ok(body)
}

/// Pulls monotonic `catalog_seq` deltas, scans local FLAC files, and pushes `sync_outbox`.
pub async fn sync_device(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
) -> Result<SyncSummary, CoreError> {
    let device_id = store.get_device_id()?.ok_or(CoreError::NotInitialized)?;
    let server_url = store.get_server_url()?.ok_or(CoreError::NotInitialized)?;
    let library_root = store.get_library_root()?.ok_or(CoreError::NotInitialized)?;
    let token = credentials
        .load_token(device_id)?
        .ok_or(CoreError::NotInitialized)?;

    let client = reqwest::Client::new();

    // Pull Catalog deltas before scanning so local files match existing Catalog identities.
    let mut pulled_deltas = pull_deltas(store, &client, &server_url, &token).await?;

    // Scan <Library Root>/<Playlist>/<Track>.flac and enqueue pending mutations.
    let scan = scan_library(store, &library_root)?;

    // Push pending sync_outbox batches, retiring only mutations confirmed in `applied`.
    let mut pushed_mutations = 0;
    loop {
        let outbox = store.pending_outbox()?;
        if outbox.is_empty() {
            break;
        }

        let batch_idempotency_key = outbox[0].idempotency_key;
        let all_outbox_ids: Vec<i64> = outbox.iter().map(|item| item.outbox_id).collect();
        let mutations: Vec<MutationItem> = outbox
            .iter()
            .map(|item| MutationItem {
                entity_type: item.entity_type,
                entity_id: item.entity_id.clone(),
                op: item.op,
                base_version: item.base_version,
                payload: item.payload.clone(),
            })
            .collect();

        let push_resp = client
            .post(format!("{server_url}/catalog/mutations"))
            .bearer_auth(&token)
            .json(&CatalogMutationsRequest {
                idempotency_key: batch_idempotency_key,
                mutations,
            })
            .send()
            .await;

        match push_resp {
            Ok(resp) if resp.status().is_success() => {
                let committed: CatalogMutationsResponse = resp.json().await?;
                let applied_keys: HashSet<(crate::domain::CatalogEntityType, &str)> = committed
                    .applied
                    .iter()
                    .map(|a| (a.entity_type, a.entity_id.as_str()))
                    .collect();
                let committed_ids: Vec<i64> = outbox
                    .iter()
                    .filter(|item| applied_keys.contains(&(item.entity_type, item.entity_id.as_str())))
                    .map(|item| item.outbox_id)
                    .collect();

                if committed_ids.is_empty() {
                    break;
                }
                pushed_mutations += committed_ids.len();
                store.remove_outbox_items(&committed_ids)?;
            }
            Ok(resp) => {
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                let err = parse_http_error(status, body);
                store.record_outbox_error(&all_outbox_ids, &err.to_string())?;
                return Err(err);
            }
            Err(err) => {
                let core_err = CoreError::from(err);
                store.record_outbox_error(&all_outbox_ids, &core_err.to_string())?;
                return Err(core_err);
            }
        }
    }

    if pushed_mutations > 0 {
        pulled_deltas += pull_deltas(store, &client, &server_url, &token).await?;
    }

    let last_pulled_seq = store.get_last_pulled_seq()?;
    Ok(SyncSummary {
        scan,
        pushed_mutations,
        pulled_deltas,
        last_pulled_seq,
    })
}

async fn pull_deltas(
    store: &LocalStore,
    client: &reqwest::Client,
    server_url: &str,
    token: &str,
) -> Result<usize, CoreError> {
    let since_seq = store.get_last_pulled_seq()?;
    let resp = client
        .get(format!("{server_url}/catalog/deltas"))
        .query(&[("since_seq", since_seq)])
        .bearer_auth(token)
        .send()
        .await?;

    let status = resp.status();
    if !status.is_success() {
        return Err(parse_http_error(
            status,
            resp.text().await.unwrap_or_default(),
        ));
    }

    let body: CatalogDeltasResponse = resp.json().await?;
    let count = body.deltas.len();
    store.apply_deltas_and_advance_seq(&body.deltas, body.current_seq)?;
    Ok(count)
}

fn parse_http_error(status: StatusCode, body: String) -> CoreError {
    if status == StatusCode::CONFLICT {
        if let Ok(parsed) = serde_json::from_str::<ApiErrorBody>(&body) {
            return CoreError::Conflict(format!("{}: {}", parsed.code, parsed.message));
        }
        return CoreError::Conflict(body);
    }
    CoreError::ServerError {
        status: status.as_u16(),
        body,
    }
}
