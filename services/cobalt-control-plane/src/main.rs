//! Cobalt Control Plane API Server (Axum + PostgreSQL + MinIO).

mod config;
mod jwt;
mod oauth;
mod packager;
mod routes;
mod storage;

use std::path::PathBuf;

use anyhow::{Context, Result};
use sqlx::postgres::PgPoolOptions;
use tracing::{info, warn};

use config::AppConfig;
use packager::sync_problems_dir;
use routes::{build_router, AppState};
use storage::MinioStore;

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
        .context("failed to connect to PostgreSQL (is `docker-compose up -d` running?)")?;

    info!("running PostgreSQL migrations...");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .context("failed to apply database migrations")?;

    let http = reqwest::Client::new();
    let storage = MinioStore::new(config.minio.clone(), http.clone());

    let problems_dir = std::env::var("COBALT_PROBLEMS_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("problems"));

    let seed_only = std::env::args().any(|arg| arg == "--seed");

    match sync_problems_dir(&problems_dir, &pool, &storage).await {
        Ok(count) => info!(count, bucket = %storage.bucket(), "MinIO problem catalog synced"),
        Err(err) => {
            if seed_only {
                return Err(err).context("failed seeding problems into MinIO & PostgreSQL");
            }
            warn!(
                error = %err,
                "failed syncing problems to MinIO on startup (is MinIO running on :9000?)"
            );
        }
    }

    if seed_only {
        info!("seed completed cleanly (--seed mode)");
        return Ok(());
    }

    let addr = config.bind_addr.clone();
    info!(
        github_configured = config.github.is_some(),
        google_configured = config.google.is_some(),
        minio_endpoint = %config.minio.endpoint,
        "cobalt-control-plane listening on http://{addr}"
    );

    let app = build_router(AppState {
        pool,
        config,
        http,
        storage,
    });

    let listener = tokio::net::TcpListener::bind(&addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}
