//! HTTP client `AuthBackend` communicating with `services/cobalt-control-plane`.

use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use cobalt_protocol::{
    AuthResponse, AuthSession, B2bInviteRedeemRequest, LogoutRequest, OAuthExchangeRequest,
    OAuthProvidersConfig,
};
use serde::Deserialize;

use crate::service::AuthBackend;

#[derive(Deserialize)]
struct ApiErrorBody {
    error: String,
}

/// Real HTTP `AuthBackend` targeting the Axum + PostgreSQL Control Plane.
#[derive(Debug, Clone)]
pub struct ControlPlaneAuthBackend {
    base_url: String,
    http: reqwest::Client,
}

impl ControlPlaneAuthBackend {
    pub fn new(base_url: impl Into<String>) -> Self {
        let base_url = base_url.into().trim_end_matches('/').to_string();
        let http = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(15))
            .timeout(std::time::Duration::from_secs(60))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self { base_url, http }
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Queries `/v1/auth/providers` to discover configured GitHub/Google client IDs.
    pub async fn fetch_providers(&self) -> Result<OAuthProvidersConfig> {
        let url = format!("{}/v1/auth/providers", self.base_url);
        let resp = self
            .http
            .get(&url)
            .send()
            .await
            .with_context(|| format!("failed to contact Control Plane at {url}"))?;

        if !resp.status().is_success() {
            bail!("{}", extract_error(resp).await);
        }

        resp.json::<OAuthProvidersConfig>()
            .await
            .context("failed parsing OAuthProvidersConfig from Control Plane")
    }

    /// Revokes an active refresh token on sign-out.
    pub async fn revoke_refresh_token(&self, refresh_token: &str) -> Result<()> {
        let url = format!("{}/v1/auth/logout", self.base_url);
        let resp = self
            .http
            .post(&url)
            .json(&LogoutRequest {
                refresh_token: refresh_token.to_string(),
            })
            .send()
            .await
            .with_context(|| format!("failed contacting {url}"))?;

        if !resp.status().is_success() {
            bail!("{}", extract_error(resp).await);
        }
        Ok(())
    }
}

#[async_trait]
impl AuthBackend for ControlPlaneAuthBackend {
    async fn exchange_oauth(&self, req: OAuthExchangeRequest) -> Result<AuthSession> {
        let url = format!("{}/v1/auth/oauth/exchange", self.base_url);
        let resp = self
            .http
            .post(&url)
            .json(&req)
            .send()
            .await
            .with_context(|| format!("failed contacting {url}"))?;

        if !resp.status().is_success() {
            bail!("{}", extract_error(resp).await);
        }

        let body: AuthResponse = resp
            .json()
            .await
            .context("failed parsing AuthResponse from /v1/auth/oauth/exchange")?;
        Ok(body.session)
    }

    async fn redeem_b2b_invite(&self, req: B2bInviteRedeemRequest) -> Result<AuthSession> {
        let url = format!("{}/v1/auth/b2b/redeem", self.base_url);
        let resp = self
            .http
            .post(&url)
            .json(&req)
            .send()
            .await
            .with_context(|| format!("failed contacting {url}"))?;

        if !resp.status().is_success() {
            bail!("{}", extract_error(resp).await);
        }

        let body: AuthResponse = resp
            .json()
            .await
            .context("failed parsing AuthResponse from /v1/auth/b2b/redeem")?;
        Ok(body.session)
    }
}

async fn extract_error(resp: reqwest::Response) -> String {
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if let Ok(parsed) = serde_json::from_str::<ApiErrorBody>(&text) {
        parsed.error
    } else if text.trim().is_empty() {
        format!("Control Plane returned HTTP {status}")
    } else {
        format!("HTTP {status}: {text}")
    }
}
