//! Runtime configuration loaded from environment / `.env`.

use anyhow::{Context, Result};

#[derive(Debug, Clone)]
pub struct OAuthClientCreds {
    pub client_id: String,
    pub client_secret: String,
}

#[derive(Debug, Clone)]
pub struct MinioConfig {
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub access_key: String,
    pub secret_key: String,
}

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub database_url: String,
    pub database_url_unpooled: Option<String>,
    pub bind_addr: String,
    pub jwt_secret: String,
    pub github: Option<OAuthClientCreds>,
    pub google: Option<OAuthClientCreds>,
    pub minio: MinioConfig,
}

impl AppConfig {
    pub fn from_env() -> Result<Self> {
        let _ = dotenvy::from_filename(".env.local");
        let _ = dotenvy::dotenv();
        let _ = dotenvy::from_filename("services/cobalt-control-plane/.env");

        let database_url = std::env::var("DATABASE_URL")
            .unwrap_or_else(|_| "postgres://cobalt:cobalt@127.0.0.1:5432/cobalt".to_string());
        let database_url_unpooled = std::env::var("DATABASE_URL_UNPOOLED")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let bind_addr = std::env::var("BIND_ADDR")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                std::env::var("PORT")
                    .ok()
                    .map(|p| p.trim().to_string())
                    .filter(|p| !p.is_empty())
                    .map(|p| format!("0.0.0.0:{p}"))
                    .unwrap_or_else(|| "127.0.0.1:8080".to_string())
            });
        let jwt_secret = std::env::var("JWT_SECRET")
            .context("JWT_SECRET must be set (or copy .env.example to .env)")?;

        let github = read_oauth_pair("GITHUB_CLIENT_ID", "GITHUB_CLIENT_SECRET");
        let google = read_oauth_pair("GOOGLE_CLIENT_ID", "GOOGLE_CLIENT_SECRET");

        let aws_endpoint = std::env::var("AWS_ENDPOINT_URL_S3")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let default_bucket = if aws_endpoint.is_some() {
            "uploads"
        } else {
            "cobalt-bundles"
        };

        let minio = MinioConfig {
            endpoint: env_non_empty("MINIO_ENDPOINT")
                .or(aws_endpoint)
                .unwrap_or_else(|| "http://127.0.0.1:9000".to_string())
                .trim_end_matches('/')
                .to_string(),
            region: env_non_empty("MINIO_REGION")
                .or_else(|| env_non_empty("AWS_REGION"))
                .unwrap_or_else(|| "us-east-1".to_string()),
            bucket: env_non_empty("MINIO_BUCKET").unwrap_or_else(|| default_bucket.to_string()),
            access_key: env_non_empty("MINIO_ACCESS_KEY")
                .or_else(|| env_non_empty("AWS_ACCESS_KEY_ID"))
                .unwrap_or_else(|| "cobalt".to_string()),
            secret_key: env_non_empty("MINIO_SECRET_KEY")
                .or_else(|| env_non_empty("AWS_SECRET_ACCESS_KEY"))
                .unwrap_or_else(|| "cobaltminio".to_string()),
        };

        Ok(Self {
            database_url,
            database_url_unpooled,
            bind_addr,
            jwt_secret,
            github,
            google,
            minio,
        })
    }
}

fn env_non_empty(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn read_oauth_pair(id_key: &str, secret_key: &str) -> Option<OAuthClientCreds> {
    let id = std::env::var(id_key).ok()?;
    let secret = std::env::var(secret_key).ok()?;
    let id = id.trim().to_string();
    let secret = secret.trim().to_string();
    if id.is_empty() || secret.is_empty() {
        None
    } else {
        Some(OAuthClientCreds {
            client_id: id,
            client_secret: secret,
        })
    }
}
