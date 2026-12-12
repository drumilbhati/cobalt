//! Cobalt Desktop Client entry point.
//!
//! Restores any active Cobalt platform session (or launches on the dark-themed
//! Auth screen), connects to the Control Plane when `COBALT_API_URL` is set
//! (or uses Local Dev mode when unset), and launches the GPUI shell.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use cobalt_auth::{
    AuthManager, ControlPlaneAuthBackend, FileTokenStore, LocalDevAuthBackend, TokenStore,
};
use cobalt_protocol::{AuthSession, OAuthProvider};
use cobalt_provenance::ProvenanceEngine;
use cobalt_ui::{AuthHandler, WorkspaceViewModel};
use cobalt_workspace::ProblemWorkspace;
use tokio::runtime::Runtime;
use uuid::Uuid;

enum AuthDispatcher {
    ControlPlane(AuthManager<FileTokenStore, ControlPlaneAuthBackend>),
    LocalDev(AuthManager<FileTokenStore, LocalDevAuthBackend>),
}

struct AppAuthHandler {
    dispatcher: AuthDispatcher,
    runtime: Runtime,
    api_url: Option<String>,
}

impl AppAuthHandler {
    fn restore_session(&self) -> Option<AuthSession> {
        match &self.dispatcher {
            AuthDispatcher::ControlPlane(m) => m.restore_session().unwrap_or(None),
            AuthDispatcher::LocalDev(m) => m.restore_session().unwrap_or(None),
        }
    }
}

impl AuthHandler for AppAuthHandler {
    fn backend_label(&self) -> String {
        match &self.api_url {
            Some(url) => format!("Control Plane: {url} (OAuth 2.0 + PKCE browser loopback)"),
            None => "Local Dev mode (COBALT_LOCAL_DEV_AUTH=1)".to_string(),
        }
    }

    fn sign_in_oauth(&self, provider: OAuthProvider) -> std::result::Result<AuthSession, String> {
        match &self.dispatcher {
            AuthDispatcher::LocalDev(manager) => self
                .runtime
                .block_on(manager.sign_in_oauth_local_dev(provider))
                .map_err(|e| format!("{e:#}")),
            AuthDispatcher::ControlPlane(manager) => self
                .runtime
                .block_on(async {
                    let providers = manager.backend().fetch_providers().await?;
                    let client_id = match provider {
                        OAuthProvider::GitHub => providers.github_client_id,
                        OAuthProvider::Google => providers.google_client_id,
                    }
                    .filter(|id| !id.trim().is_empty())
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "{} OAuth is not configured on the Control Plane (.env)",
                            provider.display_name()
                        )
                    })?;

                    manager.sign_in_oauth_browser(provider, &client_id).await
                })
                .map_err(|e| format!("{e:#}")),
        }
    }

    fn redeem_invite(
        &self,
        code: String,
        candidate_name: Option<String>,
    ) -> std::result::Result<AuthSession, String> {
        match &self.dispatcher {
            AuthDispatcher::LocalDev(manager) => self
                .runtime
                .block_on(manager.redeem_b2b_invite(code, candidate_name, None))
                .map_err(|e| format!("{e:#}")),
            AuthDispatcher::ControlPlane(manager) => self
                .runtime
                .block_on(manager.redeem_b2b_invite(code, candidate_name, None))
                .map_err(|e| format!("{e:#}")),
        }
    }

    fn sign_out(&self) -> std::result::Result<(), String> {
        match &self.dispatcher {
            AuthDispatcher::LocalDev(manager) => manager.sign_out().map_err(|e| format!("{e:#}")),
            AuthDispatcher::ControlPlane(manager) => {
                if let Ok(Some(session)) = manager.store().load() {
                    if let Some(refresh_token) = session.refresh_token {
                        let _ = self
                            .runtime
                            .block_on(manager.backend().revoke_refresh_token(&refresh_token));
                    }
                }
                manager.sign_out().map_err(|e| format!("{e:#}"))
            }
        }
    }
}

fn main() -> Result<()> {
    tracing_subscriber::fmt::init();

    let runtime = Runtime::new()?;
    let store = FileTokenStore::new(FileTokenStore::default_path());
    let use_local_dev = std::env::var("COBALT_LOCAL_DEV_AUTH")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);

    let api_url = if use_local_dev {
        None
    } else {
        Some(
            std::env::var("COBALT_API_URL")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "http://127.0.0.1:8080".to_string()),
        )
    };

    let dispatcher = match &api_url {
        Some(url) => {
            AuthDispatcher::ControlPlane(AuthManager::new(store, ControlPlaneAuthBackend::new(url)))
        }
        None => AuthDispatcher::LocalDev(AuthManager::new(store, LocalDevAuthBackend)),
    };

    let auth_handler = Arc::new(AppAuthHandler {
        dispatcher,
        runtime,
        api_url,
    });
    let initial_session = auth_handler.restore_session();

    let problem_dir = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("problems/sample-concurrency-bug"));

    let workspace = ProblemWorkspace::open(&problem_dir)?;
    let session_id = Uuid::new_v4();
    let provenance = ProvenanceEngine::new(
        session_id,
        workspace.manifest().id.clone(),
        workspace.base_commit().to_string(),
    );

    let files: Vec<String> = workspace
        .list_files()?
        .into_iter()
        .map(|p| p.display().to_string())
        .collect();

    let active_file = files
        .iter()
        .find(|f| f.ends_with(".rs"))
        .cloned()
        .unwrap_or_else(|| "PROBLEM.md".to_string());

    let active_file_content = workspace
        .read_file(&active_file)
        .unwrap_or_else(|_| String::new());

    let unified_diff = workspace.generate_unified_patch().unwrap_or_default();

    let view_model = WorkspaceViewModel {
        problem_title: workspace.manifest().title.clone(),
        time_remaining_label: format!("{}:00", workspace.manifest().time_limit_minutes),
        brief_markdown: workspace.brief_markdown().to_string(),
        files,
        active_file,
        active_file_content,
        unified_diff,
        agent_transcript: vec![
            "[ACP] Ready to connect to local agent (agy-acp / mock-acp-agent).".to_string(),
        ],
        provenance_summary: format!(
            "Provenance active • {} events • base {}",
            provenance.events().len(),
            &workspace.base_commit()[..workspace.base_commit().len().min(8)]
        ),
    };

    cobalt_ui::run_desktop_app(initial_session, view_model, auth_handler);
    Ok(())
}
