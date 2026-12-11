use crate::AppState;
use crate::auth::{
    AuthenticatedDevice, generate_bearer_token, hash_token, verify_bootstrap_secret,
};
use crate::error::ServerError;
use axum::Json;
use axum::extract::State;
use lomus_core::{
    DeviceInfo, DevicesListResponse, InitDeviceRequest, InitDeviceResponse,
    UpdateDeviceEndpointRequest,
};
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

    sqlx::query!(
        "INSERT INTO blob_deliveries (blob_kind, blob_id, device_id, state)
         SELECT 'track', track_id::text, $1, 'pending'
         FROM tracks
         WHERE deleted_at IS NULL
         ON CONFLICT (blob_kind, blob_id, device_id) DO NOTHING",
        device_id,
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "INSERT INTO blob_deliveries (blob_kind, blob_id, device_id, state)
         SELECT 'cover_art', art_hash, $1, 'pending'
         FROM cover_art_blobs
         ON CONFLICT (blob_kind, blob_id, device_id) DO NOTHING",
        device_id,
    )
    .execute(&mut *tx)
    .await?;

    let max_seq =
        sqlx::query_scalar!("SELECT COALESCE(MAX(seq), 0) AS \"seq!\" FROM catalog_changelog")
            .fetch_one(&mut *tx)
            .await?;
    let pruned_through_seq = sqlx::query_scalar!(
        "SELECT COALESCE((SELECT pruned_through_seq FROM catalog_retention WHERE id = 1), 0)::BIGINT AS \"seq!\""
    )
    .fetch_one(&mut *tx)
    .await?;
    let catalog_seq = max_seq.max(pruned_through_seq);

    tx.commit().await?;

    Ok(Json(InitDeviceResponse {
        device_id,
        bearer_token,
        catalog_seq,
    }))
}

/// `GET /devices` — lists active **Devices** and their registered TLS fingerprints / P2P endpoints.
pub async fn list_devices(
    State(state): State<AppState>,
    _device: AuthenticatedDevice,
) -> Result<Json<DevicesListResponse>, ServerError> {
    let devices = query_active_devices(&state.pool, None).await?;
    Ok(Json(DevicesListResponse { devices }))
}

/// `POST /devices/endpoint` — updates the calling **Device**'s `tls_fingerprint` and/or `p2p_addr`.
pub async fn update_endpoint(
    State(state): State<AppState>,
    device: AuthenticatedDevice,
    Json(req): Json<UpdateDeviceEndpointRequest>,
) -> Result<Json<DeviceInfo>, ServerError> {
    let mut tx = state.pool.begin().await?;

    if let Some(fp) = req.tls_fingerprint {
        let trimmed = fp.trim();
        if trimmed.is_empty() {
            return Err(ServerError::bad_request(
                "invalid_tls_fingerprint",
                "tls_fingerprint must not be empty",
            ));
        }
        sqlx::query!(
            "UPDATE devices SET tls_fingerprint = $2 WHERE device_id = $1",
            device.device_id,
            trimmed,
        )
        .execute(&mut *tx)
        .await?;
    }

    if req.clear_p2p_addr {
        sqlx::query!(
            "UPDATE device_sync_state
             SET p2p_addr = NULL,
                 last_sync_at = now()
             WHERE device_id = $1",
            device.device_id,
        )
        .execute(&mut *tx)
        .await?;
    } else if let Some(p2p_addr) = req.p2p_addr {
        sqlx::query!(
            "UPDATE device_sync_state
             SET p2p_addr = $2,
                 last_sync_at = now()
             WHERE device_id = $1",
            device.device_id,
            p2p_addr,
        )
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;

    let info = query_active_devices(&state.pool, Some(device.device_id))
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| ServerError::unauthorized("invalid_bearer_token", "device not found"))?;
    Ok(Json(info))
}

async fn query_active_devices(
    pool: &sqlx::PgPool,
    only_device_id: Option<Uuid>,
) -> Result<Vec<DeviceInfo>, ServerError> {
    let rows = sqlx::query!(
        "SELECT d.device_id, d.name, d.platform, d.tls_fingerprint, s.p2p_addr
         FROM devices d
         LEFT JOIN device_sync_state s ON s.device_id = d.device_id
         WHERE d.revoked_at IS NULL
           AND ($1::uuid IS NULL OR d.device_id = $1)
         ORDER BY d.created_at ASC",
        only_device_id,
    )
    .fetch_all(pool)
    .await?;

    Ok(rows
        .into_iter()
        .map(|row| DeviceInfo {
            device_id: row.device_id,
            name: row.name,
            platform: row.platform,
            tls_fingerprint: row.tls_fingerprint,
            p2p_addr: row.p2p_addr,
        })
        .collect())
}
