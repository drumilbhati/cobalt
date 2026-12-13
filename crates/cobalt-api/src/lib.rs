//! Typed async Control Plane HTTP client (`cobalt-api`).

use anyhow::{bail, Context, Result};
use cobalt_protocol::{
    ArchiveBundleKind, ArchiveBundleResponse, AssessmentSession, CreateSessionRequest,
    ProblemSummary, ProctorBatchRequest, ProctorSessionReport, ProctorSnapshotSummary,
    ProctorSnapshotUploadRequest, SaveSolutionArchiveRequest, SaveStarterArchiveRequest,
    SavedWorkspaceSummary, SessionBundleResponse,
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
        let http = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(15))
            .timeout(std::time::Duration::from_secs(60))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            http,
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

    /// Lists all user-generated & solved workspaces archived in MinIO via `GET /v1/archive`.
    pub async fn list_archive(&self, access_token: &str) -> Result<Vec<SavedWorkspaceSummary>> {
        let url = format!("{}/v1/archive", self.base_url);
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

        resp.json::<Vec<SavedWorkspaceSummary>>()
            .await
            .context("failed parsing SavedWorkspaceSummary list")
    }

    /// Uploads a newly AI-scaffolded starter `.tar.gz` bundle to MinIO via Control Plane.
    pub async fn save_starter_archive(
        &self,
        access_token: &str,
        body: &SaveStarterArchiveRequest,
    ) -> Result<SavedWorkspaceSummary> {
        let url = format!("{}/v1/archive/starter", self.base_url);
        let resp = self
            .http
            .post(&url)
            .bearer_auth(access_token)
            .json(body)
            .send()
            .await
            .with_context(|| format!("failed contacting {url}"))?;

        if !resp.status().is_success() {
            bail!("{}", extract_error(resp).await);
        }

        resp.json::<SavedWorkspaceSummary>()
            .await
            .context("failed parsing SavedWorkspaceSummary")
    }

    /// Uploads the user's solved workspace archive, `.patch`, and provenance log to MinIO.
    pub async fn save_solution_archive(
        &self,
        access_token: &str,
        workspace_id: Uuid,
        body: &SaveSolutionArchiveRequest,
    ) -> Result<SavedWorkspaceSummary> {
        let url = format!("{}/v1/archive/{workspace_id}/solution", self.base_url);
        let resp = self
            .http
            .post(&url)
            .bearer_auth(access_token)
            .json(body)
            .send()
            .await
            .with_context(|| format!("failed contacting {url}"))?;

        if !resp.status().is_success() {
            bail!("{}", extract_error(resp).await);
        }

        resp.json::<SavedWorkspaceSummary>()
            .await
            .context("failed parsing SavedWorkspaceSummary")
    }

    /// Retrieves a pre-signed MinIO download URL for either the `starter` or `solution` archive.
    pub async fn get_archive_bundle(
        &self,
        access_token: &str,
        workspace_id: Uuid,
        kind: ArchiveBundleKind,
    ) -> Result<ArchiveBundleResponse> {
        let kind_str = match kind {
            ArchiveBundleKind::Starter => "starter",
            ArchiveBundleKind::Solution => "solution",
        };
        let url = format!(
            "{}/v1/archive/{workspace_id}/bundle?kind={kind_str}",
            self.base_url
        );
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

        resp.json::<ArchiveBundleResponse>()
            .await
            .context("failed parsing ArchiveBundleResponse")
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

    /// Uploads a batch of proctoring metadata samples and anomalies (`POST /v1/proctor/events`).
    pub async fn upload_proctor_events(
        &self,
        access_token: &str,
        body: &ProctorBatchRequest,
    ) -> Result<()> {
        let url = format!("{}/v1/proctor/events", self.base_url);
        let resp = self
            .http
            .post(&url)
            .bearer_auth(access_token)
            .json(body)
            .send()
            .await
            .with_context(|| format!("failed contacting {url}"))?;
        if !resp.status().is_success() {
            bail!("{}", extract_error(resp).await);
        }
        Ok(())
    }

    /// Uploads a low-FPS proctoring screenshot (`POST /v1/proctor/snapshots`).
    pub async fn upload_proctor_snapshot(
        &self,
        access_token: &str,
        body: &ProctorSnapshotUploadRequest,
    ) -> Result<ProctorSnapshotSummary> {
        let url = format!("{}/v1/proctor/snapshots", self.base_url);
        let resp = self
            .http
            .post(&url)
            .bearer_auth(access_token)
            .json(body)
            .send()
            .await
            .with_context(|| format!("failed contacting {url}"))?;
        if !resp.status().is_success() {
            bail!("{}", extract_error(resp).await);
        }
        resp.json::<ProctorSnapshotSummary>()
            .await
            .context("failed parsing ProctorSnapshotSummary")
    }

    /// Fetches the proctoring timeline & presigned snapshots (`GET /v1/proctor/{workspace_id}`).
    pub async fn get_proctor_report(
        &self,
        access_token: &str,
        workspace_id: Uuid,
    ) -> Result<ProctorSessionReport> {
        let url = format!("{}/v1/proctor/{workspace_id}", self.base_url);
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
        resp.json::<ProctorSessionReport>()
            .await
            .context("failed parsing ProctorSessionReport")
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
