//! Cobalt Desktop Client entry point.
//!
//! Restores any active Cobalt platform session (or launches on the dark-themed
//! Auth screen), loads the Problem Catalog from PostgreSQL/Control Plane,
//! downloads and verifies problem `.tar.gz` bundles from MinIO, and launches
//! the GPUI shell.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use cobalt_api::ControlPlaneClient;
use cobalt_auth::{
    AuthManager, ControlPlaneAuthBackend, FileTokenStore, LocalDevAuthBackend, TokenStore,
};
use cobalt_protocol::{AuthSession, OAuthProvider, ProblemArchetype, ProblemSummary};
use cobalt_provenance::ProvenanceEngine;
use cobalt_ui::{AuthHandler, CatalogHandler, WorkspaceViewModel};
use cobalt_workspace::bundle::{default_workspace_cache_root, hydrate_from_tar_gz};
use cobalt_workspace::ProblemWorkspace;
use tokio::runtime::Runtime;
use uuid::Uuid;

enum AuthDispatcher {
    ControlPlane(AuthManager<FileTokenStore, ControlPlaneAuthBackend>),
    LocalDev(AuthManager<FileTokenStore, LocalDevAuthBackend>),
}

struct AppAuthHandler {
    dispatcher: AuthDispatcher,
    runtime: Arc<Runtime>,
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

struct AppCatalogHandler {
    client: Option<ControlPlaneClient>,
    runtime: Arc<Runtime>,
}

impl CatalogHandler for AppCatalogHandler {
    fn list_problems(
        &self,
        access_token: &str,
    ) -> std::result::Result<Vec<ProblemSummary>, String> {
        match &self.client {
            Some(client) => self
                .runtime
                .block_on(client.list_problems(access_token))
                .map_err(|e| format!("{e:#}")),
            None => list_local_dev_problems().map_err(|e| format!("{e:#}")),
        }
    }

    fn start_problem(
        &self,
        access_token: &str,
        problem: ProblemSummary,
    ) -> std::result::Result<WorkspaceViewModel, String> {
        let (session_id, workspace) = match &self.client {
            Some(client) => self
                .runtime
                .block_on(async {
                    let session = client.create_session(access_token, problem.id).await?;
                    let bundle = client.get_session_bundle(access_token, session.id).await?;
                    let bytes = client.download_bundle_bytes(&bundle.download_url).await?;
                    let ws = hydrate_from_tar_gz(
                        session.id,
                        &bytes,
                        &bundle.sha256_hex,
                        &default_workspace_cache_root(),
                    )?;
                    Ok::<_, anyhow::Error>((session.id, ws))
                })
                .map_err(|e| format!("{e:#}"))?,
            None => {
                let dir = PathBuf::from("problems").join(&problem.slug);
                let ws = ProblemWorkspace::open(&dir).map_err(|e| format!("{e:#}"))?;
                (Uuid::new_v4(), ws)
            }
        };

        build_workspace_view_model(session_id, &workspace).map_err(|e| format!("{e:#}"))
    }
}

fn build_workspace_view_model(
    session_id: Uuid,
    workspace: &ProblemWorkspace,
) -> Result<WorkspaceViewModel> {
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
        .find(|f| {
            !f.ends_with(".md")
                && !f.ends_with(".toml")
                && !f.ends_with(".lock")
                && (f.starts_with("src/") || f.starts_with("src\\"))
        })
        .or_else(|| files.iter().find(|f| f.ends_with(".rs")))
        .cloned()
        .unwrap_or_else(|| "PROBLEM.md".to_string());

    let active_file_content = workspace
        .read_file(&active_file)
        .unwrap_or_else(|_| String::new());

    let unified_diff = workspace.generate_unified_patch().unwrap_or_default();

    Ok(WorkspaceViewModel {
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
    })
}

fn list_local_dev_problems() -> Result<Vec<ProblemSummary>> {
    let root = PathBuf::from("problems");
    if !root.exists() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in std::fs::read_dir(&root)? {
        let dir = entry?.path();
        if !dir.is_dir() || !dir.join("cobalt.problem.toml").exists() {
            continue;
        }
        if let Ok(ws) = ProblemWorkspace::open(&dir) {
            let m = ws.manifest();
            out.push(ProblemSummary {
                id: Uuid::new_v4(),
                slug: m.id.clone(),
                title: m.title.clone(),
                archetype: m.archetype,
                primary_language: m.language.clone(),
                difficulty: "medium".to_string(),
                latest_version: m.version.clone(),
                time_limit_minutes: m.time_limit_minutes,
                runtime_image: match m.archetype {
                    ProblemArchetype::Concurrency
                    | ProblemArchetype::Idempotency
                    | ProblemArchetype::PerformanceRegression
                    | ProblemArchetype::ContractExtension => {
                        format!("cobalt-{}:latest", m.language)
                    }
                },
            });
        }
    }
    out.sort_by(|a, b| a.slug.cmp(&b.slug));
    Ok(out)
}

fn main() -> Result<()> {
    tracing_subscriber::fmt::init();

    let runtime = Arc::new(Runtime::new()?);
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

    let catalog_handler = Arc::new(AppCatalogHandler {
        client: api_url.as_ref().map(ControlPlaneClient::new),
        runtime: runtime.clone(),
    });

    let auth_handler = Arc::new(AppAuthHandler {
        dispatcher,
        runtime,
        api_url,
    });
    let initial_session = auth_handler.restore_session();

    cobalt_ui::run_desktop_app(initial_session, auth_handler, catalog_handler);
    Ok(())
}
