//! Cobalt Control Plane API Server (Axum + PostgreSQL).

mod config;
mod jwt;
mod oauth;
mod routes;

use anyhow::{Context, Result};
use sqlx::postgres::PgPoolOptions;
use tracing::info;

use config::AppConfig;
use routes::{build_router, AppState};

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "cobalt_control_plane=info,tower_http=info".into()),
        )
        .init();

    let config = AppConfig::from_env()?;
    info!("connecting to PostgreSQL...");
    let pool = PgPoolOptions::new()
        .max_connections(10)
        .connect(&config.database_url)
        .await
        .context("failed to connect to PostgreSQL (is `docker compose up -d` running?)")?;

    info!("running PostgreSQL migrations...");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .context("failed to apply database migrations")?;

    let addr = config.bind_addr.clone();
    info!(
        github_configured = config.github.is_some(),
        google_configured = config.google.is_some(),
        "cobalt-control-plane listening on http://{addr}"
    );

    let app = build_router(AppState {
        pool,
        config,
        http: reqwest::Client::new(),
    });

    let listener = tokio::net::TcpListener::bind(&addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}
