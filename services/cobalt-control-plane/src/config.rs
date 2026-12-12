//! Runtime configuration loaded from environment / `.env`.

use anyhow::{Context, Result};

#[derive(Debug, Clone)]
pub struct OAuthClientCreds {
    pub client_id: String,
    pub client_secret: String,
}

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub database_url: String,
    pub bind_addr: String,
    pub jwt_secret: String,
    pub github: Option<OAuthClientCreds>,
    pub google: Option<OAuthClientCreds>,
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

        Ok(Self {
            database_url,
            bind_addr,
            jwt_secret,
            github,
            google,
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
