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
    pub bind_addr: String,
    pub jwt_secret: String,
    pub github: Option<OAuthClientCreds>,
    pub google: Option<OAuthClientCreds>,
    pub minio: MinioConfig,
}

impl AppConfig {
    pub fn from_env() -> Result<Self> {
        let _ = dotenvy::dotenv();
        let _ = dotenvy::from_filename("services/cobalt-control-plane/.env");

        let database_url = std::env::var("DATABASE_URL")
            .unwrap_or_else(|_| "postgres://cobalt:cobalt@127.0.0.1:5432/cobalt".to_string());
        let bind_addr = std::env::var("BIND_ADDR").unwrap_or_else(|_| "127.0.0.1:8080".to_string());
        let jwt_secret = std::env::var("JWT_SECRET")
            .context("JWT_SECRET must be set (or copy .env.example to .env)")?;

        let github = read_oauth_pair("GITHUB_CLIENT_ID", "GITHUB_CLIENT_SECRET");
        let google = read_oauth_pair("GOOGLE_CLIENT_ID", "GOOGLE_CLIENT_SECRET");

        let minio = MinioConfig {
            endpoint: std::env::var("MINIO_ENDPOINT")
                .unwrap_or_else(|_| "http://127.0.0.1:9000".to_string())
                .trim_end_matches('/')
                .to_string(),
            region: std::env::var("MINIO_REGION").unwrap_or_else(|_| "us-east-1".to_string()),
            bucket: std::env::var("MINIO_BUCKET").unwrap_or_else(|_| "cobalt-bundles".to_string()),
            access_key: std::env::var("MINIO_ACCESS_KEY").unwrap_or_else(|_| "cobalt".to_string()),
            secret_key: std::env::var("MINIO_SECRET_KEY")
                .unwrap_or_else(|_| "cobaltminio".to_string()),
        };

        Ok(Self {
            database_url,
            bind_addr,
            jwt_secret,
            github,
            google,
            minio,
        })
    }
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
