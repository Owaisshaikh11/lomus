pub mod auth;
pub mod error;
pub mod routes;

use axum::Router;
use axum::routing::{get, post};
use sqlx::PgPool;

pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations/postgres");

/// Runtime configuration for `lomus-server`.
#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub bootstrap_secret: String,
}

#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub config: ServerConfig,
}

/// Runs embedded Postgres migrations against the provided pool.
pub async fn migrate(pool: &PgPool) -> Result<(), sqlx::migrate::MigrateError> {
    MIGRATOR.run(pool).await
}

/// Builds the `lomus-server` Axum router.
pub fn router(pool: PgPool, config: ServerConfig) -> Router {
    let state = AppState { pool, config };
    Router::new()
        .route("/devices/init", post(routes::devices::init_device))
        .route("/devices", get(routes::devices::list_devices))
        .route("/devices/endpoint", post(routes::devices::update_endpoint))
        .route("/catalog/mutations", post(routes::catalog::post_mutations))
        .route("/catalog/deltas", get(routes::catalog::get_deltas))
        .route("/blobs/pending", get(routes::blobs::get_pending_blobs))
        .route("/blobs/ack", post(routes::blobs::post_blobs_ack))
        .with_state(state)
}
