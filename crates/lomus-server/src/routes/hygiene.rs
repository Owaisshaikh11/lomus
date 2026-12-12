use crate::AppState;
use crate::auth::AuthenticatedDevice;
use crate::error::ServerError;
use crate::routes::catalog::{append_changelog, current_catalog_seq};
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Query, State};
use chrono::{DateTime, Utc};
use lomus_core::{
    CatalogEntityType, DeleteDuplicateIgnoreResponse, DuplicateIgnore, DuplicateIgnoreRequest,
    DuplicateIgnoreResponse, MutationOp, truncate_utc_micros,
};
use serde::Deserialize;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

#[derive(Debug, Deserialize)]
pub struct OptionalDuplicateIgnoreQuery {
    pub track_a_id: Option<Uuid>,
    pub track_b_id: Option<Uuid>,
}

fn canonicalize_pair(a: Uuid, b: Uuid) -> Result<(Uuid, Uuid), ServerError> {
    DuplicateIgnore::canonical_pair(a, b)
        .map_err(|err| ServerError::bad_request("invalid_duplicate_ignore_pair", err.to_string()))
}

fn parse_delete_pair(
    query: OptionalDuplicateIgnoreQuery,
    body: &Bytes,
) -> Result<(Uuid, Uuid), ServerError> {
    match (query.track_a_id, query.track_b_id) {
        (Some(a), Some(b)) => canonicalize_pair(a, b),
        (None, None) if !body.is_empty() => {
            let req: DuplicateIgnoreRequest = serde_json::from_slice(body)?;
            canonicalize_pair(req.track_a_id, req.track_b_id)
        }
        _ => Err(ServerError::bad_request(
            "invalid_duplicate_ignore_pair",
            "provide both track_a_id and track_b_id via query parameters or JSON body",
        )),
    }
}

async fn append_ignore_changelog(
    tx: &mut Transaction<'_, Postgres>,
    track_a_id: Uuid,
    track_b_id: Uuid,
    created_at: DateTime<Utc>,
    op: MutationOp,
    device_id: Uuid,
) -> Result<(DuplicateIgnore, i64), ServerError> {
    let ignore = DuplicateIgnore {
        track_a_id,
        track_b_id,
        created_at,
    };
    let payload = serde_json::to_value(&ignore)?;
    let seq = append_changelog(
        tx,
        CatalogEntityType::DuplicateIgnore,
        &format!("{track_a_id}:{track_b_id}"),
        op,
        &payload,
        device_id,
    )
    .await?;
    Ok((ignore, seq))
}

/// `POST /hygiene/duplicate-ignores` — persists a `"Not a Duplicate"` pair monotonically
/// (`track_a_id < track_b_id`) and appends an `Upsert` delta to `catalog_changelog`.
pub async fn post_duplicate_ignore(
    State(state): State<AppState>,
    device: AuthenticatedDevice,
    Json(req): Json<DuplicateIgnoreRequest>,
) -> Result<Json<DuplicateIgnoreResponse>, ServerError> {
    let (track_a_id, track_b_id) = canonicalize_pair(req.track_a_id, req.track_b_id)?;
    let server_now = truncate_utc_micros(Utc::now());
    let mut tx = state.pool.begin().await?;

    // Lock both referenced tracks in canonical UUID order before inserting into duplicate_ignores.
    let live_count = sqlx::query_scalar!(
        "SELECT COUNT(*) FROM (
             SELECT track_id
             FROM tracks
             WHERE track_id IN ($1, $2) AND deleted_at IS NULL
             ORDER BY track_id ASC
             FOR SHARE
         ) AS locked_tracks",
        track_a_id,
        track_b_id,
    )
    .fetch_one(&mut *tx)
    .await?
    .unwrap_or(0);

    if live_count != 2 {
        return Err(ServerError::not_found(
            "track_not_found",
            "both tracks in a duplicate_ignore pair must exist and be active",
        ));
    }

    let inserted = sqlx::query!(
        "INSERT INTO duplicate_ignores (track_a_id, track_b_id, created_at)
         VALUES ($1, $2, $3)
         ON CONFLICT (track_a_id, track_b_id) DO NOTHING
         RETURNING track_a_id, track_b_id, created_at",
        track_a_id,
        track_b_id,
        server_now,
    )
    .fetch_optional(&mut *tx)
    .await?;

    let (ignore, seq) = if let Some(row) = inserted {
        append_ignore_changelog(
            &mut tx,
            row.track_a_id,
            row.track_b_id,
            row.created_at,
            MutationOp::Upsert,
            device.device_id,
        )
        .await?
    } else {
        let row = sqlx::query!(
            "SELECT track_a_id, track_b_id, created_at
             FROM duplicate_ignores
             WHERE track_a_id = $1 AND track_b_id = $2",
            track_a_id,
            track_b_id,
        )
        .fetch_one(&mut *tx)
        .await?;
        let (_, seq) = current_catalog_seq(&mut tx).await?;
        (
            DuplicateIgnore {
                track_a_id: row.track_a_id,
                track_b_id: row.track_b_id,
                created_at: row.created_at,
            },
            seq,
        )
    };

    tx.commit().await?;
    Ok(Json(DuplicateIgnoreResponse { ignore, seq }))
}

/// `DELETE /hygiene/duplicate-ignores` — removes a dismissed pair and emits a `Tombstone`
/// changelog delta when a row existed.
pub async fn delete_duplicate_ignore(
    State(state): State<AppState>,
    device: AuthenticatedDevice,
    Query(query): Query<OptionalDuplicateIgnoreQuery>,
    body: Bytes,
) -> Result<Json<DeleteDuplicateIgnoreResponse>, ServerError> {
    let (track_a_id, track_b_id) = parse_delete_pair(query, &body)?;
    let mut tx = state.pool.begin().await?;

    let removed = sqlx::query!(
        "DELETE FROM duplicate_ignores
         WHERE track_a_id = $1 AND track_b_id = $2
         RETURNING track_a_id, track_b_id, created_at",
        track_a_id,
        track_b_id,
    )
    .fetch_optional(&mut *tx)
    .await?;

    let (removed_flag, seq) = if let Some(row) = removed {
        let (_, seq) = append_ignore_changelog(
            &mut tx,
            row.track_a_id,
            row.track_b_id,
            row.created_at,
            MutationOp::Tombstone,
            device.device_id,
        )
        .await?;
        (true, Some(seq))
    } else {
        (false, None)
    };

    tx.commit().await?;
    Ok(Json(DeleteDuplicateIgnoreResponse {
        track_a_id,
        track_b_id,
        removed: removed_flag,
        seq,
    }))
}
