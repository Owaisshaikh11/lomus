use super::parse_http_error;
use crate::credentials::CredentialStore;
use crate::error::CoreError;
use crate::p2p::generate_tls_identity;
use crate::protocol::{
    CreatePairingCodeRequest, CreatePairingCodeResponse, DeviceInfo, DevicesListResponse,
    InitDeviceRequest, InitDeviceResponse, PairDeviceRequest, RevokeDeviceResponse,
    RotateTlsFingerprintRequest,
};
use crate::store::LocalStore;
use serde::{Serialize, de::DeserializeOwned};
use std::path::Path;
use uuid::Uuid;

/// Arguments for initializing a **Device** via `POST /devices/init`.
pub struct InitOptions<'a> {
    pub server_url: &'a str,
    pub name: &'a str,
    pub platform: &'a str,
    pub bootstrap_secret: &'a str,
    pub library_root: &'a Path,
}

/// Arguments for pairing a new **Device** via `POST /devices/pair`.
pub struct PairOptions<'a> {
    pub server_url: &'a str,
    pub code: &'a str,
    pub name: &'a str,
    pub platform: &'a str,
    pub library_root: &'a Path,
}

pub(crate) struct AuthDeviceContext {
    pub device_id: Uuid,
    pub server_url: String,
    pub token: String,
    pub http: reqwest::Client,
}

pub(crate) fn load_auth_device_context(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
) -> Result<AuthDeviceContext, CoreError> {
    let device_id = store.get_device_id()?.ok_or(CoreError::NotInitialized)?;
    let server_url = store
        .get_server_url()?
        .ok_or(CoreError::NotInitialized)?
        .trim_end_matches('/')
        .to_string();
    let token = credentials
        .load_token(device_id)?
        .ok_or(CoreError::NotInitialized)?;
    Ok(AuthDeviceContext {
        device_id,
        server_url,
        token,
        http: reqwest::Client::new(),
    })
}

async fn decode_json_response<T: DeserializeOwned>(
    resp: reqwest::Response,
) -> Result<T, CoreError> {
    let status = resp.status();
    if !status.is_success() {
        return Err(parse_http_error(
            status,
            resp.text().await.unwrap_or_default(),
        ));
    }
    Ok(resp.json().await?)
}

async fn post_device_registration<B: Serialize>(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
    server_url: &str,
    name: &str,
    library_root: &Path,
    endpoint_path: &str,
    build_body: impl FnOnce(String) -> B,
) -> Result<InitDeviceResponse, CoreError> {
    let base_url = server_url.trim_end_matches('/');
    let tls_identity = generate_tls_identity(name)?;
    let req_body = build_body(tls_identity.fingerprint.clone());
    let resp = reqwest::Client::new()
        .post(format!("{base_url}{endpoint_path}"))
        .json(&req_body)
        .send()
        .await?;

    let body: InitDeviceResponse = decode_json_response(resp).await?;
    credentials.save_token(body.device_id, &body.bearer_token)?;
    credentials.save_tls_identity(body.device_id, &tls_identity)?;
    store.set_device_registration(body.device_id, base_url, library_root)?;

    Ok(body)
}

/// Registers a **Device** with `lomus-server` via bootstrap secret and persists credentials + registration locally.
pub async fn init_device(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
    opts: InitOptions<'_>,
) -> Result<InitDeviceResponse, CoreError> {
    post_device_registration(
        store,
        credentials,
        opts.server_url,
        opts.name,
        opts.library_root,
        "/devices/init",
        |fp| InitDeviceRequest {
            name: opts.name.to_string(),
            platform: opts.platform.to_string(),
            bootstrap_secret: opts.bootstrap_secret.to_string(),
            tls_fingerprint: Some(fp),
        },
    )
    .await
}

/// Mints a short-lived, single-use pairing code from an already-paired **Device**.
pub async fn mint_pairing_code(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
    ttl_secs: Option<u64>,
) -> Result<CreatePairingCodeResponse, CoreError> {
    let ctx = load_auth_device_context(store, credentials)?;
    let resp = ctx
        .http
        .post(format!("{}/devices/pairing-codes", ctx.server_url))
        .bearer_auth(&ctx.token)
        .json(&CreatePairingCodeRequest { ttl_secs })
        .send()
        .await?;
    decode_json_response(resp).await
}

/// Redeems a single-use pairing code to register a new **Device** and persist its credentials locally.
pub async fn pair_device(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
    opts: PairOptions<'_>,
) -> Result<InitDeviceResponse, CoreError> {
    post_device_registration(
        store,
        credentials,
        opts.server_url,
        opts.name,
        opts.library_root,
        "/devices/pair",
        |fp| PairDeviceRequest {
            code: opts.code.to_string(),
            name: opts.name.to_string(),
            platform: opts.platform.to_string(),
            tls_fingerprint: Some(fp),
        },
    )
    .await
}

/// Lists all active **Devices** and their fleet health from `GET /devices`.
pub async fn list_devices(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
) -> Result<Vec<DeviceInfo>, CoreError> {
    let ctx = load_auth_device_context(store, credentials)?;
    let resp = ctx
        .http
        .get(format!("{}/devices", ctx.server_url))
        .bearer_auth(&ctx.token)
        .send()
        .await?;
    let body: DevicesListResponse = decode_json_response(resp).await?;
    Ok(body.devices)
}

/// Generates a new LAN TLS keypair, registers its fingerprint via `POST /devices/{id}/tls-fingerprint`,
/// and persists the rotated identity locally.
pub async fn rotate_tls_identity(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
) -> Result<DeviceInfo, CoreError> {
    let ctx = load_auth_device_context(store, credentials)?;
    let cert_name = format!("device-{}", ctx.device_id);
    let new_identity = generate_tls_identity(&cert_name)?;
    let resp = ctx
        .http
        .post(format!(
            "{}/devices/{}/tls-fingerprint",
            ctx.server_url, ctx.device_id
        ))
        .bearer_auth(&ctx.token)
        .json(&RotateTlsFingerprintRequest {
            tls_fingerprint: new_identity.fingerprint.clone(),
        })
        .send()
        .await?;

    let info: DeviceInfo = decode_json_response(resp).await?;
    credentials.save_tls_identity(ctx.device_id, &new_identity)?;
    Ok(info)
}

/// Revokes `target_device_id` via `DELETE /devices/{id}`, cleaning its sync state and unblocking cleanup.
pub async fn revoke_device(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
    target_device_id: Uuid,
) -> Result<RevokeDeviceResponse, CoreError> {
    let ctx = load_auth_device_context(store, credentials)?;
    let resp = ctx
        .http
        .delete(format!("{}/devices/{}", ctx.server_url, target_device_id))
        .bearer_auth(&ctx.token)
        .send()
        .await?;
    decode_json_response(resp).await
}

/// Builds a compact `lomus://pair?...` payload URI suitable for QR encoding.
pub fn build_pairing_uri(server_url: &str, code: &str) -> String {
    let base = server_url.trim_end_matches('/');
    format!(
        "lomus://pair?server={}&code={}",
        percent_encode_query(base),
        percent_encode_query(code),
    )
}

fn percent_encode_query(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => {
                out.push('%');
                out.push_str(&format!("{byte:02X}"));
            }
        }
    }
    out
}
