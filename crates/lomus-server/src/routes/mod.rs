pub mod blobs;
pub mod catalog;
pub mod conflicts;
pub mod devices;
pub mod hygiene;

use crate::AppState;
use crate::error::ServerError;
use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::Serialize;
use std::time::Duration;

const HEALTHZ_PING_TIMEOUT: Duration = Duration::from_secs(5);

/// Response payload returned by `GET /healthz`.
#[derive(Serialize)]
pub struct HealthzResponse {
    pub status: &'static str,
}

/// Verifies Postgres connectivity for container PaaS readiness/liveness probes.
pub async fn healthz(
    State(state): State<AppState>,
) -> Result<(StatusCode, Json<HealthzResponse>), ServerError> {
    let ping = tokio::time::timeout(
        HEALTHZ_PING_TIMEOUT,
        sqlx::query_scalar!("SELECT 1 AS \"ok!\"").fetch_one(&state.pool),
    )
    .await;

    match ping {
        Ok(Ok(_)) => Ok((StatusCode::OK, Json(HealthzResponse { status: "ok" }))),
        Ok(Err(err)) => {
            tracing::warn!(error = %err, "healthz postgres ping failed");
            Err(ServerError::service_unavailable(
                "database_unavailable",
                "postgres health check failed",
            ))
        }
        Err(_) => {
            tracing::warn!("healthz postgres ping timed out");
            Err(ServerError::service_unavailable(
                "database_unavailable",
                "postgres health check timed out",
            ))
        }
    }
}
