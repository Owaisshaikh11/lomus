use crate::AppState;
use crate::auth::{generate_bearer_token, hash_token, verify_bootstrap_secret};
use crate::error::ServerError;
use axum::Json;
use axum::extract::State;
use lomus_core::{InitDeviceRequest, InitDeviceResponse};
use uuid::Uuid;

/// `POST /devices/init` — verifies `LOMUS_BOOTSTRAP_SECRET` and registers a **Device**.
pub async fn init_device(
    State(state): State<AppState>,
    Json(req): Json<InitDeviceRequest>,
) -> Result<Json<InitDeviceResponse>, ServerError> {
    if !verify_bootstrap_secret(&req.bootstrap_secret, &state.config.bootstrap_secret) {
        return Err(ServerError::unauthorized(
            "invalid_bootstrap_secret",
            "invalid bootstrap secret",
        ));
    }

    let name = req.name.trim();
    let platform = req.platform.trim();
    if name.is_empty() || platform.is_empty() {
        return Err(ServerError::bad_request(
            "invalid_device_metadata",
            "device name and platform must be non-empty",
        ));
    }

    let device_id = Uuid::new_v4();
    let bearer_token = generate_bearer_token();
    let token_hash = hash_token(&bearer_token);

    let mut tx = state.pool.begin().await?;

    sqlx::query!(
        "INSERT INTO devices (device_id, name, platform, token_hash, tls_fingerprint)
         VALUES ($1, $2, $3, $4, $5)",
        device_id,
        name,
        platform,
        token_hash,
        req.tls_fingerprint,
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "INSERT INTO device_sync_state (device_id, last_pulled_seq) VALUES ($1, 0)",
        device_id,
    )
    .execute(&mut *tx)
    .await?;

    let catalog_seq =
        sqlx::query_scalar!("SELECT COALESCE(MAX(seq), 0) AS \"seq!\" FROM catalog_changelog")
            .fetch_one(&mut *tx)
            .await?;

    tx.commit().await?;

    Ok(Json(InitDeviceResponse {
        device_id,
        bearer_token,
        catalog_seq,
    }))
}
