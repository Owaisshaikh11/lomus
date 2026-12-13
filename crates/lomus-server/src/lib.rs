pub mod auth;
pub mod error;
pub mod r2;
pub mod routes;

use axum::Router;
use axum::routing::{delete, get, post};
use error::ServerError;
use r2::{PresignRateLimiter, R2Client, R2Config};
use sqlx::PgPool;

pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations/postgres");

/// Runtime configuration for `lomus-server`.
#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub bootstrap_secret: String,
    pub r2: Option<R2Config>,
}

#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub config: ServerConfig,
    pub r2: Option<R2Client>,
    pub presign_limiter: PresignRateLimiter,
}

/// Runs embedded Postgres migrations against the provided pool.
pub async fn migrate(pool: &PgPool) -> Result<(), sqlx::migrate::MigrateError> {
    MIGRATOR.run(pool).await
}

/// Builds the `lomus-server` Axum router, returning an error if `ServerConfig::r2` is invalid.
pub fn try_router(pool: PgPool, config: ServerConfig) -> Result<Router, ServerError> {
    let r2 = config.r2.clone().map(R2Client::new).transpose()?;
    let state = AppState {
        pool,
        config,
        r2,
        presign_limiter: PresignRateLimiter::default(),
    };
    Ok(Router::new()
        .route("/healthz", get(routes::healthz))
        .route("/devices/init", post(routes::devices::init_device))
        .route(
            "/devices/pairing-codes",
            post(routes::devices::create_pairing_code),
        )
        .route("/devices/pair", post(routes::devices::pair_device))
        .route("/devices", get(routes::devices::list_devices))
        .route("/devices/{id}", delete(routes::devices::revoke_device))
        .route(
            "/devices/{id}/tls-fingerprint",
            post(routes::devices::rotate_tls_fingerprint),
        )
        .route("/devices/endpoint", post(routes::devices::update_endpoint))
        .route("/catalog/mutations", post(routes::catalog::post_mutations))
        .route("/catalog/deltas", get(routes::catalog::get_deltas))
        .route("/catalog/snapshot", get(routes::catalog::get_snapshot))
        .route("/catalog/prune", post(routes::catalog::post_prune_catalog))
        .route(
            "/conflicts/{id}/resolve",
            post(routes::conflicts::post_resolve_conflict),
        )
        .route(
            "/conflicts/prune",
            post(routes::conflicts::post_prune_conflicts),
        )
        .route(
            "/hygiene/duplicate-ignores",
            post(routes::hygiene::post_duplicate_ignore)
                .delete(routes::hygiene::delete_duplicate_ignore),
        )
        .route(
            "/hygiene/consolidate",
            post(routes::hygiene::post_consolidate_duplicates),
        )
        .route(
            "/hygiene/trash/{track_id}/restore",
            post(routes::hygiene::post_restore_trashed_track),
        )
        .route("/blobs/pending", get(routes::blobs::get_pending_blobs))
        .route(
            "/blobs/gc-cover-art",
            post(routes::blobs::post_gc_cover_art),
        )
        .route(
            "/blobs/presign-upload",
            post(routes::blobs::post_presign_upload),
        )
        .route(
            "/blobs/stage-complete",
            post(routes::blobs::post_stage_complete),
        )
        .route(
            "/blobs/presign-download",
            post(routes::blobs::post_presign_download),
        )
        .route("/blobs/ack", post(routes::blobs::post_blobs_ack))
        .with_state(state))
}

/// Builds the `lomus-server` Axum router.
pub fn router(pool: PgPool, config: ServerConfig) -> Router {
    try_router(pool, config).expect("valid ServerConfig")
}

/// Resolves the HTTP listen address from `LOMUS_BIND_ADDR`, falling back to `0.0.0.0:$PORT`,
/// then `0.0.0.0:8080`.
pub fn resolve_bind_addr_from(lomus_bind_addr: Option<&str>, port: Option<&str>) -> String {
    if let Some(addr) = lomus_bind_addr.map(str::trim).filter(|s| !s.is_empty()) {
        return addr.to_string();
    }
    if let Some(port) = port.map(str::trim).filter(|s| !s.is_empty()) {
        return format!("0.0.0.0:{port}");
    }
    "0.0.0.0:8080".to_string()
}

/// Resolves the HTTP listen address from the current process environment.
pub fn resolve_bind_addr() -> String {
    let lomus_bind_addr = std::env::var("LOMUS_BIND_ADDR").ok();
    let port = std::env::var("PORT").ok();
    resolve_bind_addr_from(lomus_bind_addr.as_deref(), port.as_deref())
}

/// Waits for `SIGINT` (Ctrl+C) or `SIGTERM` (on Unix) to initiate graceful server shutdown.
pub async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(err) = tokio::signal::ctrl_c().await {
            tracing::error!(error = %err, "failed to install SIGINT handler");
            std::future::pending::<()>().await;
        }
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sigterm) => {
                sigterm.recv().await;
            }
            Err(err) => {
                tracing::error!(error = %err, "failed to install SIGTERM handler");
                std::future::pending::<()>().await;
            }
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => tracing::info!("received SIGINT, starting graceful shutdown"),
        () = terminate => tracing::info!("received SIGTERM, starting graceful shutdown"),
    }
}

/// Serves `app` on `listener` until `shutdown` resolves, draining active connections cleanly.
pub async fn serve_with_shutdown<F>(
    listener: tokio::net::TcpListener,
    app: Router,
    shutdown: F,
) -> std::io::Result<()>
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown)
    .await
}
