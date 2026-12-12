use super::parse_http_error;
use crate::credentials::{CredentialStore, TlsIdentity};
use crate::error::CoreError;
use crate::p2p::generate_tls_identity;
use crate::protocol::{
    CreatePairingCodeRequest, CreatePairingCodeResponse, DeviceInfo, DevicesListResponse,
    InitDeviceRequest, InitDeviceResponse, PairDeviceRequest, RevokeDeviceResponse,
    RotateTlsFingerprintRequest,
};
use crate::store::LocalStore;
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

async fn complete_device_registration(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
    base_url: &str,
    library_root: &Path,
    tls_identity: &TlsIdentity,
    resp: reqwest::Response,
) -> Result<InitDeviceResponse, CoreError> {
    let status = resp.status();
    if !status.is_success() {
        return Err(parse_http_error(
            status,
            resp.text().await.unwrap_or_default(),
        ));
    }

    let body: InitDeviceResponse = resp.json().await?;
    credentials.save_token(body.device_id, &body.bearer_token)?;
    credentials.save_tls_identity(body.device_id, tls_identity)?;
    store.set_device_registration(body.device_id, base_url, library_root)?;

    Ok(body)
}

/// Registers a **Device** with `lomus-server` via bootstrap secret and persists credentials + registration locally.
pub async fn init_device(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
    opts: InitOptions<'_>,
) -> Result<InitDeviceResponse, CoreError> {
    let base_url = opts.server_url.trim_end_matches('/');
    let tls_identity = generate_tls_identity(opts.name)?;
    let client = reqwest::Client::new();
    let resp = client
        .post(format!("{base_url}/devices/init"))
        .json(&InitDeviceRequest {
            name: opts.name.to_string(),
            platform: opts.platform.to_string(),
            bootstrap_secret: opts.bootstrap_secret.to_string(),
            tls_fingerprint: Some(tls_identity.fingerprint.clone()),
        })
        .send()
        .await?;

    complete_device_registration(
        store,
        credentials,
        base_url,
        opts.library_root,
        &tls_identity,
        resp,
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

    let status = resp.status();
    if !status.is_success() {
        return Err(parse_http_error(
            status,
            resp.text().await.unwrap_or_default(),
        ));
    }
    Ok(resp.json().await?)
}

/// Redeems a single-use pairing code to register a new **Device** and persist its credentials locally.
pub async fn pair_device(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
    opts: PairOptions<'_>,
) -> Result<InitDeviceResponse, CoreError> {
    let base_url = opts.server_url.trim_end_matches('/');
    let tls_identity = generate_tls_identity(opts.name)?;
    let client = reqwest::Client::new();
    let resp = client
        .post(format!("{base_url}/devices/pair"))
        .json(&PairDeviceRequest {
            code: opts.code.to_string(),
            name: opts.name.to_string(),
            platform: opts.platform.to_string(),
            tls_fingerprint: Some(tls_identity.fingerprint.clone()),
        })
        .send()
        .await?;

    complete_device_registration(
        store,
        credentials,
        base_url,
        opts.library_root,
        &tls_identity,
        resp,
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

    let status = resp.status();
    if !status.is_success() {
        return Err(parse_http_error(
            status,
            resp.text().await.unwrap_or_default(),
        ));
    }
    let body: DevicesListResponse = resp.json().await?;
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

    let status = resp.status();
    if !status.is_success() {
        return Err(parse_http_error(
            status,
            resp.text().await.unwrap_or_default(),
        ));
    }
    let info: DeviceInfo = resp.json().await?;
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

    let status = resp.status();
    if !status.is_success() {
        return Err(parse_http_error(
            status,
            resp.text().await.unwrap_or_default(),
        ));
    }
    Ok(resp.json().await?)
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
