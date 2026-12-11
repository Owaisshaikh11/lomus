use crate::AppState;
use crate::auth::AuthenticatedDevice;
use crate::error::ServerError;
use axum::Json;
use axum::extract::{Query, State};
use lomus_core::{CatalogDeltaEntry, CatalogDeltasResponse, CatalogEntityType, MutationOp};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct DeltasQuery {
    pub since_seq: Option<i64>,
}

/// `GET /catalog/deltas?since_seq=<n>` — returns ordered changelog entries after `since_seq`.
pub async fn get_deltas(
    State(state): State<AppState>,
    device: AuthenticatedDevice,
    Query(query): Query<DeltasQuery>,
) -> Result<Json<CatalogDeltasResponse>, ServerError> {
    let since_seq = query.since_seq.unwrap_or(0).max(0);

    let mut tx = state.pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *tx)
        .await?;

    let pruned_through_seq = sqlx::query_scalar!(
        "SELECT COALESCE((SELECT pruned_through_seq FROM catalog_retention WHERE id = 1), 0)::BIGINT AS \"seq!\""
    )
    .fetch_one(&mut *tx)
    .await?;

    if since_seq < pruned_through_seq {
        return Err(ServerError::gone(
            "changelog_pruned",
            format!(
                "since_seq {since_seq} is behind catalog retention floor {pruned_through_seq}; fetch /catalog/snapshot"
            ),
        ));
    }

    let max_seq =
        sqlx::query_scalar!("SELECT COALESCE(MAX(seq), 0) AS \"seq!\" FROM catalog_changelog")
            .fetch_one(&mut *tx)
            .await?;
    let current_seq = max_seq.max(pruned_through_seq);

    let rows = sqlx::query!(
        "SELECT seq, entity_type, entity_id, op, payload, origin_device_id, created_at
         FROM catalog_changelog
         WHERE seq > $1
         ORDER BY seq ASC",
        since_seq
    )
    .fetch_all(&mut *tx)
    .await?;

    // Only advance server-side last_pulled_seq up to `since_seq`, which the Device already persisted.
    sqlx::query!(
        "UPDATE device_sync_state
         SET last_pulled_seq = GREATEST(last_pulled_seq, $2),
             last_sync_at = now()
         WHERE device_id = $1",
        device.device_id,
        since_seq,
    )
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    let mut deltas = Vec::with_capacity(rows.len());
    for row in rows {
        let entity_type = CatalogEntityType::parse(&row.entity_type).ok_or_else(|| {
            ServerError::bad_request(
                "invalid_changelog",
                format!("unknown entity_type: {}", row.entity_type),
            )
        })?;
        let op = MutationOp::parse(&row.op).ok_or_else(|| {
            ServerError::bad_request("invalid_changelog", format!("unknown op: {}", row.op))
        })?;
        deltas.push(CatalogDeltaEntry {
            seq: row.seq,
            entity_type,
            entity_id: row.entity_id,
            op,
            payload: row.payload,
            origin_device_id: row.origin_device_id,
            created_at: row.created_at,
        });
    }

    Ok(Json(CatalogDeltasResponse {
        current_seq,
        deltas,
    }))
}
