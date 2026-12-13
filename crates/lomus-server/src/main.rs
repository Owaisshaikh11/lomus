use lomus_server::r2::R2Config;
use lomus_server::{
    ServerConfig, migrate, resolve_bind_addr, serve_with_shutdown, shutdown_signal, try_router,
};
use sqlx::postgres::PgPoolOptions;
use std::env;
use tokio::net::TcpListener;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env())
        .init();

    let database_url = env::var("DATABASE_URL")?;
    let bootstrap_secret = env::var("LOMUS_BOOTSTRAP_SECRET")?;
    let bind_addr = resolve_bind_addr();
    let r2 = R2Config::from_env()?;

    let pool = PgPoolOptions::new()
        .max_connections(5)
        .connect(&database_url)
        .await?;
    migrate(&pool).await?;

    let app = try_router(
        pool,
        ServerConfig {
            bootstrap_secret,
            r2,
        },
    )?;
    let listener = TcpListener::bind(&bind_addr).await?;
    tracing::info!(addr = %bind_addr, "lomus-server listening");
    serve_with_shutdown(listener, app, shutdown_signal()).await?;

    Ok(())
}
