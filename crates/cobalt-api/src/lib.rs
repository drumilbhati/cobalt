//! Typed async Control Plane HTTP client (`cobalt-api`).

use anyhow::{bail, Context, Result};
use cobalt_protocol::{
    AssessmentSession, CreateSessionRequest, ProblemSummary, SessionBundleResponse,
};
use serde::Deserialize;
use uuid::Uuid;

#[derive(Deserialize)]
struct ApiErrorBody {
    error: String,
}

/// Typed HTTP client for `services/cobalt-control-plane` and pre-signed MinIO downloads.
#[derive(Debug, Clone)]
pub struct ControlPlaneClient {
    base_url: String,
    http: reqwest::Client,
}

impl ControlPlaneClient {
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            http: reqwest::Client::new(),
        }
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Lists published problems from `GET /v1/problems`.
    pub async fn list_problems(&self, access_token: &str) -> Result<Vec<ProblemSummary>> {
        let url = format!("{}/v1/problems", self.base_url);
        let resp = self
            .http
            .get(&url)
            .bearer_auth(access_token)
            .send()
            .await
            .with_context(|| format!("failed contacting {url}"))?;

        if !resp.status().is_success() {
            bail!("{}", extract_error(resp).await);
        }

        resp.json::<Vec<ProblemSummary>>()
            .await
            .context("failed parsing problem catalog from Control Plane")
    }

    /// Creates an active assessment session via `POST /v1/sessions`.
    pub async fn create_session(
        &self,
        access_token: &str,
        problem_id: Uuid,
        language: &str,
    ) -> Result<AssessmentSession> {
        let url = format!("{}/v1/sessions", self.base_url);
        let resp = self
            .http
            .post(&url)
            .bearer_auth(access_token)
            .json(&CreateSessionRequest {
                problem_id,
                language: language.to_string(),
            })
            .send()
            .await
            .with_context(|| format!("failed contacting {url}"))?;

        if !resp.status().is_success() {
            bail!("{}", extract_error(resp).await);
        }

        resp.json::<AssessmentSession>()
            .await
            .context("failed parsing AssessmentSession")
    }

    /// Retrieves a pre-signed MinIO download URL via `GET /v1/sessions/{id}/bundle`.
    pub async fn get_session_bundle(
        &self,
        access_token: &str,
        session_id: Uuid,
    ) -> Result<SessionBundleResponse> {
        let url = format!("{}/v1/sessions/{session_id}/bundle", self.base_url);
        let resp = self
            .http
            .get(&url)
            .bearer_auth(access_token)
            .send()
            .await
            .with_context(|| format!("failed contacting {url}"))?;

        if !resp.status().is_success() {
            bail!("{}", extract_error(resp).await);
        }

        resp.json::<SessionBundleResponse>()
            .await
            .context("failed parsing SessionBundleResponse")
    }

    /// Downloads raw `.tar.gz` bundle bytes directly from MinIO using the pre-signed URL.
    pub async fn download_bundle_bytes(&self, presigned_url: &str) -> Result<Vec<u8>> {
        let resp = self
            .http
            .get(presigned_url)
            .send()
            .await
            .context("failed downloading problem bundle from MinIO")?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            bail!("MinIO bundle download failed ({status}): {text}");
        }

        Ok(resp.bytes().await?.to_vec())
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
