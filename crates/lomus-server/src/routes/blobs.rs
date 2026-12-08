use crate::AppState;
use crate::auth::AuthenticatedDevice;
use crate::error::ServerError;
use axum::Json;
use axum::extract::State;
use lomus_core::{
    BlobDeliveryState, BlobKind, BlobsAckRequest, BlobsAckResponse, PendingBlobSource,
    PendingBlobsResponse,
};
use std::collections::BTreeMap;
use uuid::Uuid;

/// `GET /blobs/pending` — lists pending Track and Cover Art blobs for the calling **Device**
/// along with active remote **Devices** holding a `delivered` copy.
pub async fn get_pending_blobs(
    State(state): State<AppState>,
    device: AuthenticatedDevice,
) -> Result<Json<PendingBlobsResponse>, ServerError> {
    let rows = sqlx::query!(
        "SELECT me.blob_kind, me.blob_id, holder.device_id AS \"holder_device_id?\"
         FROM blob_deliveries me
         LEFT JOIN blob_deliveries holder
           ON holder.blob_kind = me.blob_kind
          AND holder.blob_id = me.blob_id
          AND holder.state = 'delivered'
          AND holder.device_id <> me.device_id
         LEFT JOIN devices holder_dev
           ON holder_dev.device_id = holder.device_id
          AND holder_dev.revoked_at IS NULL
         WHERE me.device_id = $1
           AND me.state = 'pending'
         ORDER BY me.blob_kind ASC, me.blob_id ASC",
        device.device_id,
    )
    .fetch_all(&state.pool)
    .await?;

    let mut grouped: BTreeMap<(String, String), Vec<Uuid>> = BTreeMap::new();
    for row in rows {
        let holders = grouped.entry((row.blob_kind, row.blob_id)).or_default();
        if let Some(holder_id) = row.holder_device_id
            && !holders.contains(&holder_id)
        {
            holders.push(holder_id);
        }
    }

    let mut pending = Vec::with_capacity(grouped.len());
    for ((kind_str, blob_id), holder_device_ids) in grouped {
        let blob_kind = BlobKind::parse(&kind_str).ok_or_else(|| {
            ServerError::bad_request(
                "invalid_blob_kind",
                format!("unknown blob_kind: {kind_str}"),
            )
        })?;
        pending.push(PendingBlobSource {
            blob_kind,
            blob_id,
            holder_device_ids,
        });
    }

    Ok(Json(PendingBlobsResponse { pending }))
}

/// `POST /blobs/ack` — records per-**Device** blob delivery receipts (`delivered` | `not_needed`).
pub async fn post_blobs_ack(
    State(state): State<AppState>,
    device: AuthenticatedDevice,
    Json(req): Json<BlobsAckRequest>,
) -> Result<Json<BlobsAckResponse>, ServerError> {
    for item in &req.acks {
        if item.blob_id.trim().is_empty() {
            return Err(ServerError::bad_request(
                "invalid_blob_id",
                "blob_id must be non-empty",
            ));
        }
        if item.state == BlobDeliveryState::Pending {
            return Err(ServerError::bad_request(
                "invalid_ack_state",
                "POST /blobs/ack only accepts 'delivered' or 'not_needed'",
            ));
        }
        if item.blob_kind == BlobKind::Track && Uuid::parse_str(&item.blob_id).is_err() {
            return Err(ServerError::bad_request(
                "invalid_blob_id",
                "track blob_id must be a valid UUID",
            ));
        }
    }

    let mut tx = state.pool.begin().await?;
    let mut updated = 0usize;

    for item in &req.acks {
        let res = sqlx::query!(
            "INSERT INTO blob_deliveries (blob_kind, blob_id, device_id, state, updated_at)
             VALUES ($1, $2, $3, $4, now())
             ON CONFLICT (blob_kind, blob_id, device_id) DO UPDATE SET
                state = excluded.state,
                updated_at = now()",
            item.blob_kind.as_str(),
            item.blob_id,
            device.device_id,
            item.state.as_str(),
        )
        .execute(&mut *tx)
        .await?;
        updated += res.rows_affected() as usize;

        if item.blob_kind == BlobKind::Track
            && let Ok(track_id) = Uuid::parse_str(&item.blob_id)
        {
            let still_pending = sqlx::query_scalar!(
                "SELECT EXISTS (
                    SELECT 1
                    FROM devices d
                    LEFT JOIN blob_deliveries bd
                      ON bd.blob_kind = 'track'
                     AND bd.blob_id = $1
                     AND bd.device_id = d.device_id
                    WHERE d.revoked_at IS NULL
                      AND COALESCE(bd.state, 'pending') = 'pending'
                ) AS \"still_pending!\"",
                item.blob_id,
            )
            .fetch_one(&mut *tx)
            .await?;

            if !still_pending {
                sqlx::query!(
                    "UPDATE tracks
                     SET blob_state = 'delivered'
                     WHERE track_id = $1 AND blob_state = 'pending'",
                    track_id,
                )
                .execute(&mut *tx)
                .await?;
            }
        }
    }

    tx.commit().await?;

    Ok(Json(BlobsAckResponse { updated }))
}
