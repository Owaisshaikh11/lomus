use crate::AppState;
use crate::error::ServerError;
use axum::extract::FromRequestParts;
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;
use rand::RngCore;
use sha2::{Digest, Sha256};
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

        Ok(Self { device_id })
    }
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
