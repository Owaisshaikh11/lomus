use crate::AppState;
use crate::error::ServerError;
use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;
use rand::RngCore;
use sha2::{Digest, Sha256};
use std::net::{IpAddr, SocketAddr};
use subtle::ConstantTimeEq;
use uuid::Uuid;

/// Authenticated **Device** extracted from `Authorization: Bearer <token>`.
#[derive(Debug, Clone, Copy)]
pub struct AuthenticatedDevice {
    pub device_id: Uuid,
}

impl FromRequestParts<AppState> for AuthenticatedDevice {
    type Rejection = ServerError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let header = parts
            .headers
            .get(AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| {
                ServerError::unauthorized("missing_bearer_token", "missing authorization header")
            })?;

        let token = header.strip_prefix("Bearer ").ok_or_else(|| {
            ServerError::unauthorized("invalid_bearer_token", "expected Bearer token")
        })?;
        if token.trim().is_empty() {
            return Err(ServerError::unauthorized(
                "invalid_bearer_token",
                "empty Bearer token",
            ));
        }

        let token_hash = hash_token(token);
        let device_id = sqlx::query_scalar!(
            "SELECT device_id FROM devices WHERE token_hash = $1 AND revoked_at IS NULL",
            token_hash
        )
        .fetch_optional(&state.pool)
        .await?
        .ok_or_else(|| {
            ServerError::unauthorized("invalid_bearer_token", "invalid or revoked device token")
        })?;

        if let Some(ip) = extract_device_ip(parts) {
            sqlx::query!(
                "UPDATE device_sync_state SET last_seen_ip = $2 WHERE device_id = $1",
                device_id,
                ip,
            )
            .execute(&state.pool)
            .await?;
        }

        Ok(Self { device_id })
    }
}

fn extract_device_ip(parts: &Parts) -> Option<String> {
    if let Some(forwarded) = parts
        .headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        && let Some(first) = forwarded.split(',').next()
        && let Ok(ip) = first.trim().parse::<IpAddr>()
    {
        return Some(ip.to_string());
    }
    if let Some(real_ip) = parts.headers.get("x-real-ip").and_then(|v| v.to_str().ok())
        && let Ok(ip) = real_ip.trim().parse::<IpAddr>()
    {
        return Some(ip.to_string());
    }
    parts
        .extensions
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(addr)| addr.ip().to_string())
}

pub fn verify_bootstrap_secret(provided: &str, expected: &str) -> bool {
    if expected.is_empty() {
        return false;
    }
    let a = Sha256::digest(provided.as_bytes());
    let b = Sha256::digest(expected.as_bytes());
    bool::from(a.ct_eq(&b))
}

pub fn generate_bearer_token() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

pub fn hash_token(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    hex::encode(digest)
}

const PAIRING_ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

pub fn generate_pairing_code() -> String {
    let mut bytes = [0u8; 10];
    rand::thread_rng().fill_bytes(&mut bytes);
    let chars: Vec<char> = bytes
        .iter()
        .map(|b| PAIRING_ALPHABET[(b & 0x1F) as usize] as char)
        .collect();
    let first: String = chars[..5].iter().collect();
    let second: String = chars[5..].iter().collect();
    format!("{first}-{second}")
}

pub fn normalize_pairing_code(raw: &str) -> String {
    raw.chars()
        .filter(|c| !c.is_ascii_whitespace() && *c != '-')
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

pub fn hash_pairing_code(raw: &str) -> String {
    hash_token(&normalize_pairing_code(raw))
}
