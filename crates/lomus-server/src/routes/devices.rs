use crate::AppState;
use crate::auth::{
    AuthenticatedDevice, generate_bearer_token, generate_pairing_code, hash_pairing_code,
    hash_token, normalize_pairing_code, verify_bootstrap_secret,
};
use crate::error::ServerError;
use axum::Json;
use axum::extract::{Path, State};
use chrono::{Duration, Utc};
use lomus_core::{
    CreatePairingCodeRequest, CreatePairingCodeResponse, DeviceInfo, DevicesListResponse,
    InitDeviceRequest, InitDeviceResponse, PairDeviceRequest, RevokeDeviceResponse,
    RotateTlsFingerprintRequest, UpdateDeviceEndpointRequest,
};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

const DEFAULT_PAIRING_TTL_SECS: u64 = 600;
const MIN_PAIRING_TTL_SECS: u64 = 30;
const MAX_PAIRING_TTL_SECS: u64 = 3600;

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

    let mut tx = state.pool.begin().await?;
    let resp = register_device_tx(
        &mut tx,
        &req.name,
        &req.platform,
        req.tls_fingerprint.as_deref(),
    )
    .await?;
    tx.commit().await?;

    Ok(Json(resp))
}

/// `POST /devices/pairing-codes` — mints a short-lived, single-use pairing code for onboarding.
pub async fn create_pairing_code(
    State(state): State<AppState>,
    device: AuthenticatedDevice,
    Json(req): Json<CreatePairingCodeRequest>,
) -> Result<Json<CreatePairingCodeResponse>, ServerError> {
    let ttl_secs = req.ttl_secs.unwrap_or(DEFAULT_PAIRING_TTL_SECS);
    if !(MIN_PAIRING_TTL_SECS..=MAX_PAIRING_TTL_SECS).contains(&ttl_secs) {
        return Err(ServerError::bad_request(
            "invalid_pairing_ttl",
            format!(
                "ttl_secs must be between {MIN_PAIRING_TTL_SECS} and {MAX_PAIRING_TTL_SECS} seconds"
            ),
        ));
    }

    let code_id = Uuid::new_v4();
    let code = generate_pairing_code();
    let code_hash = hash_pairing_code(&code);
    let expires_at = Utc::now() + Duration::seconds(ttl_secs as i64);

    sqlx::query!(
        "INSERT INTO pairing_codes (code_id, code_hash, created_by, expires_at)
         VALUES ($1, $2, $3, $4)",
        code_id,
        code_hash,
        device.device_id,
        expires_at,
    )
    .execute(&state.pool)
    .await?;

    Ok(Json(CreatePairingCodeResponse {
        code,
        expires_at,
        ttl_secs,
    }))
}

/// `POST /devices/pair` — atomically redeems a single-use pairing code to register a **Device**.
pub async fn pair_device(
    State(state): State<AppState>,
    Json(req): Json<PairDeviceRequest>,
) -> Result<Json<InitDeviceResponse>, ServerError> {
    if normalize_pairing_code(&req.code).is_empty() {
        return Err(ServerError::bad_request(
            "invalid_pairing_code",
            "pairing code must not be empty",
        ));
    }

    let code_hash = hash_pairing_code(&req.code);
    let mut tx = state.pool.begin().await?;

    let row = sqlx::query!(
        "SELECT code_id, expires_at, used_at
         FROM pairing_codes
         WHERE code_hash = $1
         FOR UPDATE",
        code_hash,
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| ServerError::unauthorized("invalid_pairing_code", "invalid pairing code"))?;

    if row.used_at.is_some() {
        return Err(ServerError::gone(
            "pairing_code_used",
            "pairing code has already been used",
        ));
    }
    if row.expires_at <= Utc::now() {
        return Err(ServerError::gone(
            "pairing_code_expired",
            "pairing code has expired",
        ));
    }

    let resp = register_device_tx(
        &mut tx,
        &req.name,
        &req.platform,
        req.tls_fingerprint.as_deref(),
    )
    .await?;

    sqlx::query!(
        "UPDATE pairing_codes
         SET used_at = now(), used_by = $2
         WHERE code_id = $1",
        row.code_id,
        resp.device_id,
    )
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(Json(resp))
}

async fn register_device_tx(
    tx: &mut Transaction<'_, Postgres>,
    raw_name: &str,
    raw_platform: &str,
    tls_fingerprint: Option<&str>,
) -> Result<InitDeviceResponse, ServerError> {
    let name = raw_name.trim();
    let platform = raw_platform.trim();
    if name.is_empty() || platform.is_empty() {
        return Err(ServerError::bad_request(
            "invalid_device_metadata",
            "device name and platform must be non-empty",
        ));
    }

    let device_id = Uuid::new_v4();
    let bearer_token = generate_bearer_token();
    let token_hash = hash_token(&bearer_token);

    sqlx::query!(
        "INSERT INTO devices (device_id, name, platform, token_hash, tls_fingerprint)
         VALUES ($1, $2, $3, $4, $5)",
        device_id,
        name,
        platform,
        token_hash,
        tls_fingerprint,
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        "INSERT INTO device_sync_state (device_id, last_pulled_seq) VALUES ($1, 0)",
        device_id,
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        "INSERT INTO blob_deliveries (blob_kind, blob_id, device_id, state)
         SELECT 'track', track_id::text, $1, 'pending'
         FROM tracks
         WHERE deleted_at IS NULL
         ON CONFLICT (blob_kind, blob_id, device_id) DO NOTHING",
        device_id,
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        "INSERT INTO blob_deliveries (blob_kind, blob_id, device_id, state)
         SELECT 'cover_art', art_hash, $1, 'pending'
         FROM cover_art_blobs
         ON CONFLICT (blob_kind, blob_id, device_id) DO NOTHING",
        device_id,
    )
    .execute(&mut **tx)
    .await?;

    let (_, catalog_seq) = crate::routes::catalog::current_catalog_seq(tx).await?;

    Ok(InitDeviceResponse {
        device_id,
        bearer_token,
        catalog_seq,
    })
}

/// `GET /devices` — lists active **Devices**, their TLS fingerprints / P2P endpoints, and authoritative **Catalog** `seq`.
pub async fn list_devices(
    State(state): State<AppState>,
    _device: AuthenticatedDevice,
) -> Result<Json<DevicesListResponse>, ServerError> {
    let mut tx = state.pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *tx)
        .await?;
    let (_, current_seq) = crate::routes::catalog::current_catalog_seq(&mut tx).await?;
    let devices = query_active_devices(&mut *tx, None).await?;
    tx.commit().await?;
    Ok(Json(DevicesListResponse {
        devices,
        current_seq: Some(current_seq),
    }))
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

/// `POST /devices/{id}/tls-fingerprint` — rotates the calling **Device**'s LAN TLS fingerprint.
pub async fn rotate_tls_fingerprint(
    State(state): State<AppState>,
    device: AuthenticatedDevice,
    Path(target_id): Path<Uuid>,
    Json(req): Json<RotateTlsFingerprintRequest>,
) -> Result<Json<DeviceInfo>, ServerError> {
    if target_id != device.device_id {
        return Err(ServerError::forbidden(
            "device_mismatch",
            "a device can only rotate its own TLS fingerprint",
        ));
    }
    let trimmed = req.tls_fingerprint.trim();
    if trimmed.is_empty() {
        return Err(ServerError::bad_request(
            "invalid_tls_fingerprint",
            "tls_fingerprint must not be empty",
        ));
    }

    let updated = sqlx::query_scalar!(
        "UPDATE devices
         SET tls_fingerprint = $2
         WHERE device_id = $1 AND revoked_at IS NULL
         RETURNING device_id",
        device.device_id,
        trimmed,
    )
    .fetch_optional(&state.pool)
    .await?;

    if updated.is_none() {
        return Err(ServerError::unauthorized(
            "invalid_bearer_token",
            "device not found or revoked",
        ));
    }

    let info = query_active_devices(&state.pool, Some(device.device_id))
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| ServerError::unauthorized("invalid_bearer_token", "device not found"))?;
    Ok(Json(info))
}

/// `DELETE /devices/{id}` — revokes a **Device**, cleans its `device_sync_state` and
/// `blob_deliveries`, and deletes any `r2_staged_blobs` / R2 objects no longer needed by active **Devices**.
pub async fn revoke_device(
    State(state): State<AppState>,
    device: AuthenticatedDevice,
    Path(target_id): Path<Uuid>,
) -> Result<Json<RevokeDeviceResponse>, ServerError> {
    if target_id == device.device_id {
        return Err(ServerError::bad_request(
            "cannot_revoke_self",
            "a device cannot revoke itself",
        ));
    }

    let mut tx = state.pool.begin().await?;
    let revoked_at = sqlx::query_scalar!(
        "UPDATE devices
         SET revoked_at = now()
         WHERE device_id = $1 AND revoked_at IS NULL
         RETURNING revoked_at",
        target_id,
    )
    .fetch_optional(&mut *tx)
    .await?;

    let Some(Some(revoked_at)) = revoked_at else {
        let exists = sqlx::query_scalar!(
            "SELECT EXISTS (SELECT 1 FROM devices WHERE device_id = $1) AS \"exists!\"",
            target_id,
        )
        .fetch_one(&mut *tx)
        .await?;
        if exists {
            return Err(ServerError::conflict(
                "device_already_revoked",
                "device is already revoked",
            ));
        }
        return Err(ServerError::not_found(
            "device_not_found",
            "device not found",
        ));
    };

    sqlx::query!(
        "DELETE FROM device_sync_state WHERE device_id = $1",
        target_id,
    )
    .execute(&mut *tx)
    .await?;

    let deleted_deliveries = sqlx::query!(
        "DELETE FROM blob_deliveries WHERE device_id = $1",
        target_id,
    )
    .execute(&mut *tx)
    .await?;

    let r2_keys_to_delete = crate::routes::blobs::cleanup_unneeded_staged_blobs(&mut tx).await?;
    tx.commit().await?;

    let cleaned_r2_objects = r2_keys_to_delete.len();
    if let Some(r2) = &state.r2 {
        crate::routes::blobs::delete_r2_objects(r2, &r2_keys_to_delete).await;
    }

    Ok(Json(RevokeDeviceResponse {
        device_id: target_id,
        revoked_at,
        cleaned_blob_deliveries: deleted_deliveries.rows_affected(),
        cleaned_r2_objects,
    }))
}

async fn query_active_devices<'e, E>(
    executor: E,
    only_device_id: Option<Uuid>,
) -> Result<Vec<DeviceInfo>, ServerError>
where
    E: sqlx::PgExecutor<'e>,
{
    let rows = sqlx::query!(
        "SELECT
             d.device_id,
             d.name,
             d.platform,
             d.tls_fingerprint,
             d.created_at,
             s.p2p_addr,
             COALESCE(s.last_pulled_seq, 0)::BIGINT AS \"last_pulled_seq!\",
             s.last_sync_at,
             s.last_seen_ip,
             COALESCE(pending.pending_blob_deliveries, 0)::BIGINT AS \"pending_blob_deliveries!\",
             COALESCE(pending.pending_blob_bytes, 0)::BIGINT AS \"pending_blob_bytes!\"
         FROM devices d
         LEFT JOIN device_sync_state s ON s.device_id = d.device_id
         LEFT JOIN (
             SELECT
                 bd.device_id,
                 COUNT(*)::BIGINT AS pending_blob_deliveries,
                 COALESCE(SUM(
                     CASE
                         WHEN bd.blob_kind = 'track' THEN COALESCE(t.byte_size, 0)
                         WHEN bd.blob_kind = 'cover_art' THEN COALESCE(c.byte_size, 0)
                         ELSE 0
                     END
                 ), 0)::BIGINT AS pending_blob_bytes
             FROM blob_deliveries bd
             LEFT JOIN tracks t
               ON bd.blob_kind = 'track' AND t.track_id::text = bd.blob_id
             LEFT JOIN cover_art_blobs c
               ON bd.blob_kind = 'cover_art' AND c.art_hash = bd.blob_id
             WHERE bd.state = 'pending'
             GROUP BY bd.device_id
         ) pending ON pending.device_id = d.device_id
         WHERE d.revoked_at IS NULL
           AND ($1::uuid IS NULL OR d.device_id = $1)
         ORDER BY d.created_at ASC",
        only_device_id,
    )
    .fetch_all(executor)
    .await?;

    Ok(rows
        .into_iter()
        .map(|row| DeviceInfo {
            device_id: row.device_id,
            name: row.name,
            platform: row.platform,
            tls_fingerprint: row.tls_fingerprint,
            p2p_addr: row.p2p_addr,
            last_pulled_seq: row.last_pulled_seq,
            last_sync_at: row.last_sync_at,
            pending_blob_deliveries: row.pending_blob_deliveries,
            pending_blob_bytes: row.pending_blob_bytes,
            last_seen_ip: row.last_seen_ip,
            created_at: Some(row.created_at),
        })
        .collect())
}
