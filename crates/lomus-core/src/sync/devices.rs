use super::load_auth_remote;
use crate::credentials::CredentialStore;
use crate::error::CoreError;
use crate::p2p::generate_tls_identity;
use crate::protocol::{
    CreatePairingCodeRequest, CreatePairingCodeResponse, DeviceInfo, InitDeviceRequest,
    InitDeviceResponse, PairDeviceRequest, RevokeDeviceResponse, RotateTlsFingerprintRequest,
};
use crate::remote::{CatalogRemote, DeviceRegistration, HttpDeviceRegistration};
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

pub(super) enum OnboardingOptions<'a> {
    Init(InitOptions<'a>),
    Pair(PairOptions<'a>),
}

impl<'a> OnboardingOptions<'a> {
    pub fn server_url(&self) -> &'a str {
        match self {
            Self::Init(opts) => opts.server_url,
            Self::Pair(opts) => opts.server_url,
        }
    }

    pub fn name(&self) -> &'a str {
        match self {
            Self::Init(opts) => opts.name,
            Self::Pair(opts) => opts.name,
        }
    }

    pub fn library_root(&self) -> &'a Path {
        match self {
            Self::Init(opts) => opts.library_root,
            Self::Pair(opts) => opts.library_root,
        }
    }
}

pub(super) async fn register_device_with(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
    registration: &dyn DeviceRegistration,
    opts: OnboardingOptions<'_>,
) -> Result<(String, InitDeviceResponse), CoreError> {
    let base_url = opts.server_url().trim_end_matches('/').to_string();
    let tls_identity = generate_tls_identity(opts.name())?;
    let fp = tls_identity.fingerprint.clone();
    let body = match &opts {
        OnboardingOptions::Init(init) => {
            registration
                .init_device(
                    &base_url,
                    &InitDeviceRequest {
                        name: init.name.to_string(),
                        platform: init.platform.to_string(),
                        bootstrap_secret: init.bootstrap_secret.to_string(),
                        tls_fingerprint: Some(fp),
                    },
                )
                .await?
        }
        OnboardingOptions::Pair(pair) => {
            registration
                .pair_device(
                    &base_url,
                    &PairDeviceRequest {
                        code: pair.code.to_string(),
                        name: pair.name.to_string(),
                        platform: pair.platform.to_string(),
                        tls_fingerprint: Some(fp),
                    },
                )
                .await?
        }
    };

    credentials.save_token(body.device_id, &body.bearer_token)?;
    credentials.save_tls_identity(body.device_id, &tls_identity)?;
    store.set_device_registration(body.device_id, &base_url, opts.library_root())?;

    Ok((base_url, body))
}

/// Registers a **Device** with `lomus-server` via bootstrap secret and persists credentials + registration locally.
pub async fn init_device(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
    opts: InitOptions<'_>,
) -> Result<InitDeviceResponse, CoreError> {
    let registration = HttpDeviceRegistration::new();
    let (_, body) = register_device_with(
        store,
        credentials,
        &registration,
        OnboardingOptions::Init(opts),
    )
    .await?;
    Ok(body)
}

/// Mints a short-lived, single-use pairing code from an already-paired **Device**.
pub async fn mint_pairing_code(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
    ttl_secs: Option<u64>,
) -> Result<CreatePairingCodeResponse, CoreError> {
    let (_device_id, remote) = load_auth_remote(store, credentials)?;
    remote
        .create_pairing_code(&CreatePairingCodeRequest { ttl_secs })
        .await
}

/// Redeems a single-use pairing code to register a new **Device** and persist its credentials locally.
pub async fn pair_device(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
    opts: PairOptions<'_>,
) -> Result<InitDeviceResponse, CoreError> {
    let registration = HttpDeviceRegistration::new();
    let (_, body) = register_device_with(
        store,
        credentials,
        &registration,
        OnboardingOptions::Pair(opts),
    )
    .await?;
    Ok(body)
}

/// Lists all active **Devices** and their fleet health from `GET /devices`.
pub async fn list_devices(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
) -> Result<Vec<DeviceInfo>, CoreError> {
    let (_device_id, remote) = load_auth_remote(store, credentials)?;
    let body = remote.list_devices().await?;
    Ok(body.devices)
}

/// Generates a new LAN TLS keypair, registers its fingerprint via `POST /devices/{id}/tls-fingerprint`,
/// and persists the rotated identity locally.
pub async fn rotate_tls_identity(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
) -> Result<DeviceInfo, CoreError> {
    let (device_id, remote) = load_auth_remote(store, credentials)?;
    rotate_tls_identity_with(device_id, credentials, &remote).await
}

pub(super) async fn rotate_tls_identity_with(
    device_id: Uuid,
    credentials: &dyn CredentialStore,
    remote: &dyn CatalogRemote,
) -> Result<DeviceInfo, CoreError> {
    let cert_name = format!("device-{device_id}");
    let new_identity = generate_tls_identity(&cert_name)?;
    let info = remote
        .rotate_tls_fingerprint(
            device_id,
            &RotateTlsFingerprintRequest {
                tls_fingerprint: new_identity.fingerprint.clone(),
            },
        )
        .await?;
    credentials.save_tls_identity(device_id, &new_identity)?;
    Ok(info)
}

/// Revokes `target_device_id` via `DELETE /devices/{id}`, cleaning its sync state and unblocking cleanup.
pub async fn revoke_device(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
    target_device_id: Uuid,
) -> Result<RevokeDeviceResponse, CoreError> {
    let (_device_id, remote) = load_auth_remote(store, credentials)?;
    remote.revoke_device(target_device_id).await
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
