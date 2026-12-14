//! Cobalt Desktop Client entry point.
//!
//! Restores any active Cobalt platform session (or launches on the Auth screen),
//! lets users pick engineering topics for their local AI CLI (`claude`, `codex`,
//! `gemini`, `aider`, etc.) to scaffold live inside isolated Git workspaces,
//! archives starter & solution `.tar.gz` bundles in MinIO + PostgreSQL, and
//! runs the GPUI workstation.

mod archive_store;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use cobalt_agent::pty::{
    build_scaffold_prompt, CustomPromptDetails, PtyManager, ScaffoldPromptSpec, TerminalColor,
    TerminalSnapshot, SCAFFOLD_TRIGGER_LINE,
};
use cobalt_api::ControlPlaneClient;
use cobalt_auth::{
    AuthManager, ControlPlaneAuthBackend, FileTokenStore, LocalDevAuthBackend, TokenStore,
};
use cobalt_lsp::{uri_to_path, LspManager, LspServerStatus};
use cobalt_proctor::{default_proctor_provider, ProctorEngine, ProctorProvider};
use cobalt_protocol::{
    ArchiveBundleKind, AuthSession, EditAttribution, OAuthProvider, ProblemArchetype,
    ProctorBatchRequest, ProctorConfig, ProctorConsentRecord, ProctorPermissionStatus,
    ProctorSnapshotUploadRequest, ProvenanceEvent, SaveSolutionArchiveRequest,
    SaveStarterArchiveRequest, SavedWorkspaceSummary, ScoreBreakdown, TopicDefinition,
};
use cobalt_provenance::ProvenanceEngine;
use cobalt_ui::{
    AuthHandler, CatalogHandler, LspStatusSnapshot, ProctorSnapshotItemDto, ProctorTickDto,
    PublicTestRunResult, SubmissionReportDto, TerminalCliOption, TerminalColorDto, TerminalRowDto,
    TerminalSnapshotDto, TerminalSpanDto, WorkspaceChangesDto, WorkspaceHandler,
    WorkspaceViewModel,
};
use cobalt_workspace::bundle::{
    default_workspace_cache_root, hydrate_from_tar_gz, hydrate_solution_archive, pack_dir_to_tar_gz,
};
use cobalt_workspace::{ProblemWorkspace, WorkspaceWatcher};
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
            Some(url) => format!("Control Plane: {url} (OAuth 2.0 + PKCE + MinIO Archive)"),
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

struct LoadedWorkspace {
    archive_id: Uuid,
    topic_slug: String,
    topic_category: String,
    difficulty: String,
    generator_cli: String,
    scaffolding: bool,
    submitted: bool,
    workspace: ProblemWorkspace,
    watcher: Option<WorkspaceWatcher>,
    provenance: ProvenanceEngine,
    proctor: Option<ProctorEngine>,
    camera_proctor: Option<cobalt_proctor::camera::CameraProctorHandle>,
    last_camera_status: Option<String>,
    consent_uploaded: bool,
    last_snapshot_at: Option<Instant>,
    snapshots: Vec<ProctorSnapshotItemDto>,
}

struct AppCatalogHandler {
    client: Option<ControlPlaneClient>,
    runtime: Arc<Runtime>,
    workspaces: Arc<Mutex<HashMap<String, LoadedWorkspace>>>,
    lsp: LspManager,
    pty: PtyManager,
    proctor_provider: Arc<dyn ProctorProvider>,
}

impl CatalogHandler for AppCatalogHandler {
    fn list_available_clis(&self) -> Vec<TerminalCliOption> {
        self.pty
            .list_clis()
            .into_iter()
            .map(|cli| TerminalCliOption {
                id: cli.id,
                label: cli.label,
            })
            .collect()
    }

    fn proctor_permission_status(&self) -> ProctorPermissionStatus {
        self.proctor_provider.permission_status()
    }

    fn request_proctor_permission(&self) -> ProctorPermissionStatus {
        self.proctor_provider.request_screen_permission()
    }

    fn start_topic_scaffold(
        &self,
        _access_token: &str,
        topic: TopicDefinition,
        language: String,
        difficulty: String,
        generator_cli_id: String,
        proctor_consent: Option<ProctorConsentRecord>,
    ) -> std::result::Result<WorkspaceViewModel, String> {
        let workspace_uuid = Uuid::new_v4();
        let workspace_dir = default_workspace_cache_root().join(workspace_uuid.to_string());
        let archetype_str = archetype_str(topic.archetype);

        let custom = topic.custom_spec.as_ref().map(|spec| CustomPromptDetails {
            domain: &spec.domain,
            repo_shape: &spec.repo_shape,
            failure_mode: &spec.failure_mode,
            focus_areas: &spec.focus_areas,
            scenario_details: &spec.scenario_details,
        });

        let prompt_md = build_scaffold_prompt(&ScaffoldPromptSpec {
            topic_slug: &topic.slug,
            topic_title: &topic.title,
            topic_category: &topic.category,
            topic_summary: &topic.summary,
            archetype: archetype_str,
            language: &language,
            difficulty: &difficulty,
            time_limit_minutes: topic.default_time_limit_minutes,
            custom,
        });

        let workspace = ProblemWorkspace::open_scaffolding(
            &workspace_dir,
            &topic.slug,
            &topic.title,
            topic.archetype,
            &language,
            topic.default_time_limit_minutes,
            &prompt_md,
        )
        .map_err(|e| format!("{e:#}"))?;

        let mut model = build_workspace_view_model(
            workspace_uuid,
            &workspace,
            true,
            generator_cli_id.clone(),
            Some(SCAFFOLD_TRIGGER_LINE.to_string()),
        )
        .map_err(|e| format!("{e:#}"))?;
        let proctor = build_proctor_engine(workspace_uuid, proctor_consent);
        if proctor.is_some() {
            model.proctor_enabled = true;
            model.proctor_summary = "Proctor: active".to_string();
        }

        self.lsp
            .register_workspace(&model.workspace_id, workspace.root());
        let watcher = WorkspaceWatcher::start(workspace.root()).ok();
        let provenance = ProvenanceEngine::new(
            workspace_uuid,
            workspace.manifest().id.clone(),
            workspace.base_commit().to_string(),
        );

        let camera_proctor = start_camera_proctor_if_enabled(&self.runtime, proctor.as_ref());
        let initial_cam_status = camera_proctor
            .as_ref()
            .map(|_| "cam: starting...".to_string());

        self.workspaces
            .lock()
            .expect("workspace registry poisoned")
            .insert(
                model.workspace_id.clone(),
                LoadedWorkspace {
                    archive_id: workspace_uuid,
                    topic_slug: topic.slug,
                    topic_category: topic.category,
                    difficulty,
                    generator_cli: generator_cli_id,
                    scaffolding: true,
                    submitted: false,
                    workspace,
                    watcher,
                    provenance,
                    proctor,
                    camera_proctor,
                    last_camera_status: initial_cam_status,
                    consent_uploaded: false,
                    last_snapshot_at: None,
                    snapshots: Vec::new(),
                },
            );

        Ok(model)
    }

    fn list_saved_workspaces(
        &self,
        access_token: &str,
    ) -> std::result::Result<Vec<SavedWorkspaceSummary>, String> {
        if let Some(client) = &self.client {
            if let Ok(items) = self.runtime.block_on(client.list_archive(access_token)) {
                return Ok(items);
            }
        }
        Ok(archive_store::load_local_index())
    }

    fn open_saved_workspace(
        &self,
        access_token: &str,
        archive_id: Uuid,
        kind: ArchiveBundleKind,
        proctor_consent: Option<ProctorConsentRecord>,
    ) -> std::result::Result<WorkspaceViewModel, String> {
        let meta = self
            .list_saved_workspaces(access_token)?
            .into_iter()
            .find(|item| item.id == archive_id);

        let local_ws_id = Uuid::new_v4();
        let cache_root = default_workspace_cache_root();

        let workspace = match (&self.client, kind) {
            (Some(client), ArchiveBundleKind::Starter) => {
                match self.runtime.block_on(async {
                    let bundle = client
                        .get_archive_bundle(access_token, archive_id, ArchiveBundleKind::Starter)
                        .await?;
                    let bytes = client.download_bundle_bytes(&bundle.download_url).await?;
                    hydrate_from_tar_gz(local_ws_id, &bytes, &bundle.sha256_hex, &cache_root)
                }) {
                    Ok(ws) => ws,
                    Err(_) => {
                        let (bytes, sha) = archive_store::read_local_bundle(archive_id, "starter")
                            .map_err(|e| format!("{e:#}"))?;
                        hydrate_from_tar_gz(local_ws_id, &bytes, &sha, &cache_root)
                            .map_err(|e| format!("{e:#}"))?
                    }
                }
            }
            (Some(client), ArchiveBundleKind::Solution) => {
                match self.runtime.block_on(async {
                    let starter_meta = client
                        .get_archive_bundle(access_token, archive_id, ArchiveBundleKind::Starter)
                        .await?;
                    let starter_bytes = client
                        .download_bundle_bytes(&starter_meta.download_url)
                        .await?;

                    let sol_meta = client
                        .get_archive_bundle(access_token, archive_id, ArchiveBundleKind::Solution)
                        .await?;
                    let sol_bytes = client.download_bundle_bytes(&sol_meta.download_url).await?;

                    hydrate_solution_archive(
                        local_ws_id,
                        &starter_bytes,
                        &starter_meta.sha256_hex,
                        &sol_bytes,
                        &sol_meta.sha256_hex,
                        &cache_root,
                    )
                }) {
                    Ok(ws) => ws,
                    Err(_) => {
                        let (s_bytes, s_sha) =
                            archive_store::read_local_bundle(archive_id, "starter")
                                .map_err(|e| format!("{e:#}"))?;
                        let (sol_bytes, sol_sha) =
                            archive_store::read_local_bundle(archive_id, "solution")
                                .map_err(|e| format!("{e:#}"))?;
                        hydrate_solution_archive(
                            local_ws_id,
                            &s_bytes,
                            &s_sha,
                            &sol_bytes,
                            &sol_sha,
                            &cache_root,
                        )
                        .map_err(|e| format!("{e:#}"))?
                    }
                }
            }
            (None, ArchiveBundleKind::Starter) => {
                let (bytes, sha) = archive_store::read_local_bundle(archive_id, "starter")
                    .map_err(|e| format!("{e:#}"))?;
                hydrate_from_tar_gz(local_ws_id, &bytes, &sha, &cache_root)
                    .map_err(|e| format!("{e:#}"))?
            }
            (None, ArchiveBundleKind::Solution) => {
                let (s_bytes, s_sha) = archive_store::read_local_bundle(archive_id, "starter")
                    .map_err(|e| format!("{e:#}"))?;
                let (sol_bytes, sol_sha) = archive_store::read_local_bundle(archive_id, "solution")
                    .map_err(|e| format!("{e:#}"))?;
                hydrate_solution_archive(
                    local_ws_id,
                    &s_bytes,
                    &s_sha,
                    &sol_bytes,
                    &sol_sha,
                    &cache_root,
                )
                .map_err(|e| format!("{e:#}"))?
            }
        };

        let generator_cli = meta
            .as_ref()
            .map(|m| m.generator_cli.clone())
            .unwrap_or_default();
        let topic_slug = meta
            .as_ref()
            .map(|m| m.topic_slug.clone())
            .unwrap_or_else(|| workspace.manifest().id.clone());
        let topic_category = meta
            .as_ref()
            .map(|m| m.topic_category.clone())
            .unwrap_or_else(|| "Archived".to_string());
        let difficulty = meta
            .as_ref()
            .map(|m| m.difficulty.clone())
            .unwrap_or_else(|| "medium".to_string());

        let mut model =
            build_workspace_view_model(local_ws_id, &workspace, false, generator_cli.clone(), None)
                .map_err(|e| format!("{e:#}"))?;
        let proctor = build_proctor_engine(local_ws_id, proctor_consent);
        if proctor.is_some() {
            model.proctor_enabled = true;
            model.proctor_summary = "Proctor: active".to_string();
        }

        self.lsp
            .register_workspace(&model.workspace_id, workspace.root());
        let watcher = WorkspaceWatcher::start(workspace.root()).ok();
        let provenance = ProvenanceEngine::new(
            local_ws_id,
            workspace.manifest().id.clone(),
            workspace.base_commit().to_string(),
        );

        let camera_proctor = start_camera_proctor_if_enabled(&self.runtime, proctor.as_ref());
        let initial_cam_status = camera_proctor
            .as_ref()
            .map(|_| "cam: starting...".to_string());

        self.workspaces
            .lock()
            .expect("workspace registry poisoned")
            .insert(
                model.workspace_id.clone(),
                LoadedWorkspace {
                    archive_id,
                    topic_slug,
                    topic_category,
                    difficulty,
                    generator_cli,
                    scaffolding: false,
                    submitted: false,
                    workspace,
                    watcher,
                    provenance,
                    proctor,
                    camera_proctor,
                    last_camera_status: initial_cam_status,
                    consent_uploaded: false,
                    last_snapshot_at: None,
                    snapshots: Vec::new(),
                },
            );

        Ok(model)
    }
}

struct AppWorkspaceHandler {
    client: Option<ControlPlaneClient>,
    runtime: Arc<Runtime>,
    workspaces: Arc<Mutex<HashMap<String, LoadedWorkspace>>>,
    lsp: LspManager,
    pty: PtyManager,
    proctor_provider: Arc<dyn ProctorProvider>,
}

impl AppWorkspaceHandler {
    fn get_workspace(&self, workspace_id: &str) -> std::result::Result<ProblemWorkspace, String> {
        self.workspaces
            .lock()
            .expect("workspace registry poisoned")
            .get(workspace_id)
            .map(|entry| entry.workspace.clone())
            .ok_or_else(|| format!("Workspace `{workspace_id}` not loaded"))
    }
}

impl WorkspaceHandler for AppWorkspaceHandler {
    fn read_file(&self, workspace_id: &str, rel_path: &str) -> std::result::Result<String, String> {
        let ws = self.get_workspace(workspace_id)?;
        ws.read_file(rel_path).map_err(|e| format!("{e:#}"))
    }

    fn write_file(
        &self,
        workspace_id: &str,
        rel_path: &str,
        content: &str,
    ) -> std::result::Result<(), String> {
        let ws = self.get_workspace(workspace_id)?;
        ws.write_file(rel_path, content)
            .map_err(|e| format!("{e:#}"))
    }

    fn refresh_diff(&self, workspace_id: &str) -> std::result::Result<String, String> {
        let ws = self.get_workspace(workspace_id)?;
        ws.generate_unified_patch().map_err(|e| format!("{e:#}"))
    }

    fn run_public_tests(
        &self,
        workspace_id: &str,
    ) -> std::result::Result<PublicTestRunResult, String> {
        let ws = self.get_workspace(workspace_id)?;
        let run = self
            .runtime
            .block_on(ws.run_public_tests())
            .map_err(|e| format!("{e:#}"))?;
        let mut combined = String::new();
        if !run.stdout.trim().is_empty() {
            combined.push_str(run.stdout.trim_end());
        }
        if !run.stderr.trim().is_empty() {
            if !combined.is_empty() {
                combined.push_str("\n\n");
            }
            combined.push_str(run.stderr.trim_end());
        }
        if combined.is_empty() {
            combined = if run.passed {
                "All public tests passed.".to_string()
            } else {
                "Test process exited with no output.".to_string()
            };
        }
        if let Some(entry) = self
            .workspaces
            .lock()
            .expect("workspace registry poisoned")
            .get_mut(workspace_id)
        {
            entry
                .provenance
                .record_local_test_run(run.passed, run.duration_ms);
        }
        Ok(PublicTestRunResult {
            passed: run.passed,
            exit_code: run.exit_code,
            output: combined,
            duration_ms: run.duration_ms,
        })
    }

    fn lsp_open_document(
        &self,
        workspace_id: &str,
        rel_path: &str,
        text: &str,
    ) -> LspStatusSnapshot {
        let _guard = self.runtime.enter();
        map_lsp_status(
            self.lsp
                .open_document(workspace_id, rel_path, text.to_string()),
        )
    }

    fn lsp_change_document(&self, workspace_id: &str, rel_path: &str, text: &str) {
        let lsp = self.lsp.clone();
        let ws_id = workspace_id.to_string();
        let rel = rel_path.to_string();
        let body = text.to_string();
        self.runtime.spawn(async move {
            lsp.change_document(&ws_id, &rel, body).await;
        });
    }

    fn lsp_close_document(&self, workspace_id: &str, rel_path: &str) {
        let lsp = self.lsp.clone();
        let ws_id = workspace_id.to_string();
        let rel = rel_path.to_string();
        self.runtime.spawn(async move {
            lsp.close_document(&ws_id, &rel).await;
        });
    }

    fn lsp_status(&self, workspace_id: &str, rel_path: &str) -> LspStatusSnapshot {
        map_lsp_status(self.lsp.status_for_file(workspace_id, rel_path))
    }

    fn lsp_completions(
        &self,
        workspace_id: &str,
        rel_path: &str,
        position: lsp_types::Position,
        text: &str,
        trigger_char: Option<String>,
    ) -> std::result::Result<Vec<lsp_types::CompletionItem>, String> {
        self.runtime
            .block_on(self.lsp.completions(
                workspace_id,
                rel_path,
                position,
                Some(text.to_string()),
                trigger_char,
            ))
            .map_err(|e| format!("{e:#}"))
    }

    fn lsp_hover(
        &self,
        workspace_id: &str,
        rel_path: &str,
        position: lsp_types::Position,
    ) -> std::result::Result<Option<lsp_types::Hover>, String> {
        self.runtime
            .block_on(self.lsp.hover(workspace_id, rel_path, position))
            .map_err(|e| format!("{e:#}"))
    }

    fn lsp_definition(
        &self,
        workspace_id: &str,
        rel_path: &str,
        position: lsp_types::Position,
    ) -> std::result::Result<Vec<lsp_types::LocationLink>, String> {
        self.runtime
            .block_on(self.lsp.definition(workspace_id, rel_path, position))
            .map_err(|e| format!("{e:#}"))
    }

    fn lsp_diagnostics(&self, workspace_id: &str, rel_path: &str) -> Vec<lsp_types::Diagnostic> {
        self.lsp.diagnostics(workspace_id, rel_path)
    }

    fn resolve_workspace_uri(&self, workspace_id: &str, uri: &str) -> Option<String> {
        let ws = self.get_workspace(workspace_id).ok()?;
        let parsed = uri.parse::<lsp_types::Uri>().ok()?;
        let file_path = uri_to_path(&parsed)?;
        let root = ws
            .root()
            .canonicalize()
            .unwrap_or_else(|_| ws.root().to_path_buf());
        let canonical = file_path.canonicalize().unwrap_or(file_path);
        let rel = canonical.strip_prefix(&root).ok()?;
        Some(rel.to_string_lossy().replace('\\', "/"))
    }

    fn list_available_clis(&self) -> Vec<TerminalCliOption> {
        self.pty
            .list_clis()
            .into_iter()
            .map(|cli| TerminalCliOption {
                id: cli.id,
                label: cli.label,
            })
            .collect()
    }

    fn terminal_start(
        &self,
        workspace_id: &str,
        cli_id: &str,
        rows: u16,
        cols: u16,
    ) -> std::result::Result<(), String> {
        let ws = self.get_workspace(workspace_id)?;
        self.pty
            .start_session(workspace_id, ws.root(), cli_id, rows, cols)
            .map_err(|e| format!("{e:#}"))
    }

    fn terminal_write(&self, workspace_id: &str, bytes: &[u8]) -> std::result::Result<(), String> {
        self.pty
            .write_bytes(workspace_id, bytes)
            .map_err(|e| format!("{e:#}"))
    }

    fn terminal_resize(
        &self,
        workspace_id: &str,
        rows: u16,
        cols: u16,
    ) -> std::result::Result<(), String> {
        self.pty
            .resize(workspace_id, rows, cols)
            .map_err(|e| format!("{e:#}"))
    }

    fn terminal_snapshot(
        &self,
        workspace_id: &str,
        scroll_offset: usize,
    ) -> Option<TerminalSnapshotDto> {
        self.pty
            .snapshot(workspace_id, scroll_offset)
            .map(map_terminal_snapshot)
    }

    fn terminal_close(&self, workspace_id: &str) {
        self.pty.close_session(workspace_id);
    }

    fn poll_workspace_changes(&self, workspace_id: &str) -> WorkspaceChangesDto {
        let pty_active = self
            .pty
            .had_recent_output(workspace_id, Duration::from_secs(5));
        let mut guard = self.workspaces.lock().expect("workspace registry poisoned");
        let Some(entry) = guard.get_mut(workspace_id) else {
            return WorkspaceChangesDto::default();
        };
        if pty_active {
            entry.provenance.record_pty_activity();
        }
        let changes = entry
            .watcher
            .as_ref()
            .map(|w| w.drain_changes())
            .unwrap_or_default();

        if !entry.scaffolding {
            for rel in &changes.changed_files {
                entry.provenance.record_file_edit(rel.clone(), 1, 0, None);
            }
        }

        let updated_file_list = if changes.tree_changed {
            entry
                .workspace
                .list_files()
                .ok()
                .map(|paths| paths.into_iter().map(|p| p.display().to_string()).collect())
        } else {
            None
        };

        let updated_brief_markdown = if entry.scaffolding
            || changes.tree_changed
            || changes.changed_files.iter().any(|p| p == "PROBLEM.md")
        {
            entry.workspace.reload_brief_if_changed()
        } else {
            None
        };

        let provenance_summary = Some(entry.provenance.summary(entry.workspace.base_commit()));
        WorkspaceChangesDto {
            changed_files: changes.changed_files,
            updated_file_list,
            provenance_summary,
            updated_brief_markdown,
        }
    }

    fn finalize_scaffold_and_archive(
        &self,
        access_token: &str,
        workspace_id: &str,
    ) -> std::result::Result<WorkspaceViewModel, String> {
        let (
            archive_id,
            topic_slug,
            topic_category,
            title,
            language,
            difficulty,
            generator_cli,
            base_commit,
            starter_tar_gz,
            model,
        ) = {
            let mut guard = self.workspaces.lock().expect("workspace registry poisoned");
            let entry = guard
                .get_mut(workspace_id)
                .ok_or_else(|| format!("Workspace `{workspace_id}` not loaded"))?;

            entry
                .workspace
                .finalize_scaffold()
                .map_err(|e| format!("{e:#}"))?;
            entry.scaffolding = false;

            let ws_uuid = Uuid::parse_str(workspace_id).unwrap_or(entry.archive_id);
            entry.provenance = ProvenanceEngine::new(
                ws_uuid,
                entry.workspace.manifest().id.clone(),
                entry.workspace.base_commit().to_string(),
            );

            let (tar_bytes, _sha) =
                pack_dir_to_tar_gz(entry.workspace.root()).map_err(|e| format!("{e:#}"))?;
            let model = build_workspace_view_model(
                ws_uuid,
                &entry.workspace,
                false,
                entry.generator_cli.clone(),
                None,
            )
            .map_err(|e| format!("{e:#}"))?;

            (
                entry.archive_id,
                entry.topic_slug.clone(),
                entry.topic_category.clone(),
                entry.workspace.manifest().title.clone(),
                entry.workspace.manifest().language.clone(),
                entry.difficulty.clone(),
                entry.generator_cli.clone(),
                entry.workspace.base_commit().to_string(),
                tar_bytes,
                model,
            )
        };

        let now = chrono::Utc::now();
        let _ = archive_store::save_local_starter(
            SavedWorkspaceSummary {
                id: archive_id,
                topic_slug: topic_slug.clone(),
                topic_category: topic_category.clone(),
                title: title.clone(),
                language: language.clone(),
                difficulty: difficulty.clone(),
                generator_cli: generator_cli.clone(),
                base_commit_sha: base_commit.clone(),
                status: "scaffolded".to_string(),
                tests_passed: None,
                unified_patch: None,
                created_at: now,
                updated_at: now,
            },
            &starter_tar_gz,
        );

        if let Some(client) = &self.client {
            if !access_token.trim().is_empty() {
                let req = SaveStarterArchiveRequest {
                    workspace_id: archive_id,
                    topic_slug,
                    topic_category,
                    title,
                    language,
                    difficulty,
                    generator_cli,
                    base_commit_sha: base_commit,
                    starter_bundle_base64: BASE64.encode(&starter_tar_gz),
                };
                self.runtime
                    .block_on(client.save_starter_archive(access_token, &req))
                    .map_err(|e| {
                        format!("Starter uploaded locally, but MinIO sync failed: {e:#}")
                    })?;
            }
        }

        Ok(model)
    }

    fn save_solution_archive(
        &self,
        access_token: &str,
        workspace_id: &str,
        tests_passed: Option<bool>,
    ) -> std::result::Result<SubmissionReportDto, String> {
        let (
            archive_id,
            patch,
            patch_sha,
            solution_tar_gz,
            provenance,
            provenance_summary,
            bulk_inserts,
            proctor_enabled,
            proctor_anomalies,
            proctor_snapshots,
        ) = {
            let mut guard = self.workspaces.lock().expect("workspace registry poisoned");
            let entry = guard
                .get_mut(workspace_id)
                .ok_or_else(|| format!("Workspace `{workspace_id}` not loaded"))?;

            if entry.submitted {
                return Err("Solution has already been submitted once for this session".to_string());
            }

            let patch = entry
                .workspace
                .generate_unified_patch()
                .map_err(|e| format!("{e:#}"))?;
            let patch_sha = ProblemWorkspace::patch_sha256(&patch);
            entry.provenance.record_submission(patch_sha.clone());
            let signed = entry
                .provenance
                .sign(b"cobalt-session-provenance-key")
                .map_err(|e| format!("{e:#}"))?;
            let (tar_bytes, _sha) =
                pack_dir_to_tar_gz(entry.workspace.root()).map_err(|e| format!("{e:#}"))?;

            let bulk_inserts = entry
                .provenance
                .events()
                .iter()
                .filter(|ev| {
                    matches!(
                        ev,
                        ProvenanceEvent::FileEditRecorded {
                            attribution: EditAttribution::UnattributedBulkInsert,
                            ..
                        }
                    )
                })
                .count();
            let provenance_summary = entry.provenance.summary(entry.workspace.base_commit());
            let proctor_enabled = entry.proctor.is_some();
            let proctor_anomalies = entry
                .proctor
                .as_ref()
                .map(|p| {
                    p.anomalies()
                        .iter()
                        .map(|a| format!("[{}] {}", a.detected_at.format("%H:%M:%S"), a.message))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let proctor_snapshots = entry.snapshots.clone();
            entry.submitted = true;
            if let Some(cam) = entry.camera_proctor.take() {
                cam.stop();
            }

            (
                entry.archive_id,
                patch,
                patch_sha,
                tar_bytes,
                signed,
                provenance_summary,
                bulk_inserts,
                proctor_enabled,
                proctor_anomalies,
                proctor_snapshots,
            )
        };

        let _ =
            archive_store::save_local_solution(archive_id, &patch, &solution_tar_gz, tests_passed);

        let mut archive_status_message =
            "Saved solution archive locally (~/.cobalt/archive)".to_string();
        if let Some(client) = &self.client {
            if !access_token.trim().is_empty() {
                let req = SaveSolutionArchiveRequest {
                    unified_patch: patch,
                    patch_sha256: patch_sha,
                    solution_bundle_base64: BASE64.encode(&solution_tar_gz),
                    provenance,
                    tests_passed,
                };
                self.runtime
                    .block_on(client.save_solution_archive(access_token, archive_id, &req))
                    .map_err(|e| format!("Saved locally, but MinIO upload failed: {e:#}"))?;
                archive_status_message =
                    "Saved starter + solution archive to MinIO & PostgreSQL".to_string();
            }
        }

        let passed = tests_passed == Some(true);
        let correctness = if passed { 100.0 } else { 0.0 };
        let process = (100.0 - (bulk_inserts as f32 * 20.0)).max(40.0);
        let integrity = (100.0 - (proctor_anomalies.len() as f32 * 15.0)).max(30.0);
        let score = ScoreBreakdown::compute(correctness, process, integrity);

        Ok(SubmissionReportDto {
            archive_status_message,
            tests_passed: passed,
            test_duration_ms: 0,
            test_output: String::new(),
            correctness_score: score.correctness_and_perf,
            process_score: score.process_and_provenance,
            integrity_score: score.code_defense,
            total_score: score.total,
            provenance_summary,
            proctor_enabled,
            proctor_anomalies,
            proctor_snapshots,
        })
    }

    fn poll_proctor(&self, access_token: &str, workspace_id: &str) -> ProctorTickDto {
        let perm = self.proctor_provider.permission_status();
        let Ok(sample) = self.proctor_provider.sample_metadata() else {
            return ProctorTickDto::default();
        };

        let (
            ws_uuid,
            capture_due,
            consent_to_send,
            anomalies,
            total_anomalies,
            mut current_snapshots,
            camera_sample,
            cam_status_note,
        ) = {
            let mut guard = self.workspaces.lock().expect("workspace registry poisoned");
            let Some(entry) = guard.get_mut(workspace_id) else {
                return ProctorTickDto::default();
            };
            let cam_sample = entry
                .camera_proctor
                .as_ref()
                .and_then(|cam| cam.poll_latest());
            if let Some(cam) = cam_sample.as_ref() {
                if let Some(err) = cam.error.as_deref() {
                    tracing::warn!(error = %err, "camera proctor status");
                    entry.last_camera_status = Some(format!("cam: {err}"));
                } else if cam.camera_available {
                    entry.last_camera_status = Some(format!(
                        "cam: on ({} {})",
                        cam.face_count,
                        if cam.face_count == 1 { "face" } else { "faces" }
                    ));
                }
            }
            let cam_status_note = entry.last_camera_status.clone();
            let Some(engine) = entry.proctor.as_mut() else {
                return ProctorTickDto::default();
            };

            let mut anomalies = engine.record_sample(sample.clone(), perm.screen_recording_granted);
            if let Some(cam) = cam_sample.as_ref() {
                anomalies.extend(engine.record_camera_sample(cam, Some(&sample)));
            }
            let total_anomalies = engine.anomalies().len();
            let ws_uuid = engine.workspace_id();
            let capture_screenshots = engine.config().capture_screenshots
                && engine
                    .consent()
                    .is_some_and(|c| c.capture_screenshots && c.consented)
                && perm.screen_recording_granted;
            let interval = Duration::from_secs(engine.config().snapshot_interval_secs.max(15));
            let due = capture_screenshots
                && entry
                    .last_snapshot_at
                    .is_none_or(|prev| prev.elapsed() >= interval);
            if due {
                entry.last_snapshot_at = Some(Instant::now());
            }
            let consent_to_send = if !entry.consent_uploaded {
                entry.consent_uploaded = true;
                engine.consent().cloned()
            } else {
                None
            };
            (
                ws_uuid,
                due,
                consent_to_send,
                anomalies,
                total_anomalies,
                entry.snapshots.clone(),
                cam_sample,
                cam_status_note,
            )
        };

        if let Some(cam) = camera_sample {
            if let (Some(bytes), Some(sha)) = (cam.jpeg_bytes, cam.sha256_hex) {
                let snap_dir = default_proctor_cache_root().join(ws_uuid.to_string());
                let _ = std::fs::create_dir_all(&snap_dir);
                let cam_path =
                    snap_dir.join(format!("cam_{}.jpg", cam.captured_at.timestamp_millis()));
                if std::fs::write(&cam_path, &bytes).is_ok() {
                    let mut tags = vec![format!("{} face(s)", cam.face_count)];
                    if cam.phone_detected {
                        tags.push("phone".to_string());
                    }
                    if cam.gaze_away {
                        tags.push("gaze away".to_string());
                    }
                    let cam_label = format!("Webcam ({})", tags.join(" · "));

                    let item = ProctorSnapshotItemDto {
                        local_path: cam_path,
                        captured_at: cam.captured_at.format("%H:%M:%S UTC").to_string(),
                        active_app: cam_label.clone(),
                        display_count: sample.display_count,
                        source: "camera".to_string(),
                    };
                    let mut guard = self.workspaces.lock().expect("workspace registry poisoned");
                    if let Some(entry) = guard.get_mut(workspace_id) {
                        entry.snapshots.push(item);
                        current_snapshots = entry.snapshots.clone();
                    }
                    if let Some(client) = self.client.clone() {
                        if !access_token.trim().is_empty() {
                            let token = access_token.to_string();
                            let req = ProctorSnapshotUploadRequest {
                                workspace_id: ws_uuid,
                                captured_at: cam.captured_at,
                                display_count: sample.display_count,
                                active_app: cam_label,
                                active_window_title: "Camera Proctor".to_string(),
                                mime_type: "image/jpeg".to_string(),
                                image_base64: BASE64.encode(&bytes),
                                sha256_hex: sha,
                                source: "camera".to_string(),
                            };
                            self.runtime.spawn(async move {
                                if let Err(err) =
                                    client.upload_proctor_snapshot(&token, &req).await
                                {
                                    tracing::warn!(error = %err, "failed uploading camera proctor snapshot");
                                }
                            });
                        }
                    }
                }
            }
        }

        let latest_warning = anomalies.last().map(|a| a.message.clone());

        if capture_due {
            match self.proctor_provider.capture_screenshot() {
                Ok(Some(shot)) => {
                    let snap_dir = default_proctor_cache_root().join(ws_uuid.to_string());
                    let _ = std::fs::create_dir_all(&snap_dir);
                    let ext = if shot.mime_type.contains("png") {
                        "png"
                    } else {
                        "jpg"
                    };
                    let snap_path =
                        snap_dir.join(format!("{}.{ext}", sample.captured_at.timestamp_millis()));
                    if std::fs::write(&snap_path, &shot.bytes).is_ok() {
                        let item = ProctorSnapshotItemDto {
                            local_path: snap_path,
                            captured_at: sample.captured_at.format("%H:%M:%S UTC").to_string(),
                            active_app: sample.active_app.clone(),
                            display_count: sample.display_count,
                            source: "screen".to_string(),
                        };
                        let mut guard =
                            self.workspaces.lock().expect("workspace registry poisoned");
                        if let Some(entry) = guard.get_mut(workspace_id) {
                            entry.snapshots.push(item.clone());
                            current_snapshots = entry.snapshots.clone();
                        }
                    }

                    if let Some(client) = self.client.clone() {
                        if !access_token.trim().is_empty() {
                            let token = access_token.to_string();
                            let req = ProctorSnapshotUploadRequest {
                                workspace_id: ws_uuid,
                                captured_at: sample.captured_at,
                                display_count: sample.display_count,
                                active_app: sample.active_app.clone(),
                                active_window_title: sample.active_window_title.clone(),
                                mime_type: shot.mime_type,
                                image_base64: BASE64.encode(&shot.bytes),
                                sha256_hex: shot.sha256_hex,
                                source: "screen".to_string(),
                            };
                            self.runtime.spawn(async move {
                                if let Err(err) = client.upload_proctor_snapshot(&token, &req).await
                                {
                                    tracing::warn!(error = %err, "failed uploading proctor snapshot");
                                }
                            });
                        }
                    }
                }
                Ok(None) => {
                    tracing::warn!("proctor screenshot capture returned None");
                }
                Err(err) => {
                    tracing::warn!(error = %err, "proctor screenshot capture failed");
                }
            }
        }

        if let Some(client) = self.client.clone() {
            if !access_token.trim().is_empty() {
                let token = access_token.to_string();
                let batch = ProctorBatchRequest {
                    workspace_id: ws_uuid,
                    consent: consent_to_send,
                    samples: vec![sample.clone()],
                    anomalies,
                };
                self.runtime.spawn(async move {
                    if let Err(err) = client.upload_proctor_events(&token, &batch).await {
                        tracing::warn!(error = %err, "failed uploading proctor events");
                    }
                });
            }
        }

        let perm_note = if !perm.screen_recording_granted {
            " · snapshots off (no permission)"
        } else {
            ""
        };
        let cam_note = cam_status_note
            .map(|s| format!(" · {s}"))
            .unwrap_or_default();

        ProctorTickDto {
            enabled: true,
            display_count: sample.display_count,
            anomaly_count: total_anomalies,
            latest_warning,
            status_label: format!(
                "Proctor: {} {} · {} flags · {} shots{perm_note}{cam_note}",
                sample.display_count,
                if sample.display_count == 1 {
                    "display"
                } else {
                    "displays"
                },
                total_anomalies,
                current_snapshots.len()
            ),
            snapshots: current_snapshots,
        }
    }
}

fn default_proctor_cache_root() -> std::path::PathBuf {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    home.join(".cobalt").join("proctor")
}

fn build_proctor_engine(
    workspace_id: Uuid,
    consent: Option<ProctorConsentRecord>,
) -> Option<ProctorEngine> {
    let consent = consent.filter(|c| c.consented)?;
    let config = ProctorConfig {
        enabled: true,
        capture_screenshots: consent.capture_screenshots,
        capture_camera: consent.capture_camera,
        ..ProctorConfig::default()
    };
    Some(ProctorEngine::new(workspace_id, config, consent))
}

fn default_models_cache_root() -> std::path::PathBuf {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    home.join(".cobalt").join("models")
}

fn start_camera_proctor_if_enabled(
    runtime: &Arc<Runtime>,
    proctor: Option<&ProctorEngine>,
) -> Option<cobalt_proctor::camera::CameraProctorHandle> {
    let engine = proctor?;
    if !engine.is_active() || !engine.config().capture_camera {
        return None;
    }

    let models_dir = default_models_cache_root();
    let face_model_path = models_dir.join(cobalt_proctor::camera::FACE_MODEL_FILENAME);
    let object_model_path = models_dir.join(cobalt_proctor::camera::OBJECT_MODEL_FILENAME);
    let head_pose_model_path = models_dir.join(cobalt_proctor::camera::HEAD_POSE_MODEL_FILENAME);

    let downloads = [
        (
            face_model_path.clone(),
            cobalt_proctor::camera::FACE_MODEL_URL,
        ),
        (
            object_model_path.clone(),
            cobalt_proctor::camera::OBJECT_MODEL_URL,
        ),
        (
            head_pose_model_path.clone(),
            cobalt_proctor::camera::HEAD_POSE_MODEL_URL,
        ),
    ];

    for (dest, url) in downloads {
        if !dest.is_file() {
            runtime.spawn(async move {
                if let Some(parent) = dest.parent() {
                    let _ = tokio::fs::create_dir_all(parent).await;
                }
                match reqwest::get(url).await {
                    Ok(resp) if resp.status().is_success() => {
                        if let Ok(bytes) = resp.bytes().await {
                            let _ = tokio::fs::write(&dest, &bytes).await;
                        }
                    }
                    Ok(resp) => {
                        tracing::warn!(status = %resp.status(), url, "failed to download ONNX proctor model");
                    }
                    Err(err) => {
                        tracing::warn!(error = %err, url, "failed to download ONNX proctor model");
                    }
                }
            });
        }
    }

    Some(cobalt_proctor::camera::CameraProctorHandle::start(
        cobalt_proctor::camera::CameraModelsConfig {
            face_model_path: Some(face_model_path),
            object_model_path: Some(object_model_path),
            head_pose_model_path: Some(head_pose_model_path),
        },
        Duration::from_secs(3),
        Duration::from_secs(30),
    ))
}

fn archetype_str(a: ProblemArchetype) -> &'static str {
    match a {
        ProblemArchetype::Concurrency => "concurrency",
        ProblemArchetype::Idempotency => "idempotency",
        ProblemArchetype::PerformanceRegression => "performance_regression",
        ProblemArchetype::ContractExtension => "contract_extension",
    }
}

fn map_terminal_snapshot(snap: TerminalSnapshot) -> TerminalSnapshotDto {
    TerminalSnapshotDto {
        generation: snap.generation,
        cli_id: snap.cli_id,
        cli_label: snap.cli_label,
        rows: snap
            .rows
            .into_iter()
            .map(|row| TerminalRowDto {
                spans: row
                    .spans
                    .into_iter()
                    .map(|sp| TerminalSpanDto {
                        text: sp.text,
                        fg: map_terminal_color(sp.fg),
                        bg: map_terminal_color(sp.bg),
                        bold: sp.bold,
                        italic: sp.italic,
                        underline: sp.underline,
                        inverse: sp.inverse,
                    })
                    .collect(),
            })
            .collect(),
        rows_count: snap.rows_count,
        cols_count: snap.cols_count,
        cursor_row: snap.cursor_row,
        cursor_col: snap.cursor_col,
        show_cursor: snap.show_cursor,
        exited: snap.exited,
        exit_status: snap.exit_status,
    }
}

fn map_terminal_color(color: TerminalColor) -> TerminalColorDto {
    match color {
        TerminalColor::Default => TerminalColorDto::Default,
        TerminalColor::Indexed(idx) => TerminalColorDto::Indexed(idx),
        TerminalColor::Rgb(r, g, b) => TerminalColorDto::Rgb(r, g, b),
    }
}

fn map_lsp_status(status: LspServerStatus) -> LspStatusSnapshot {
    let label = status.short_label();
    match status {
        LspServerStatus::Ready { .. } => LspStatusSnapshot {
            label,
            ready: true,
            hint: None,
        },
        LspServerStatus::NotInstalled { hint, .. } => LspStatusSnapshot {
            label,
            ready: false,
            hint: Some(hint),
        },
        _ => LspStatusSnapshot {
            label,
            ready: false,
            hint: None,
        },
    }
}

fn build_workspace_view_model(
    session_id: Uuid,
    workspace: &ProblemWorkspace,
    scaffolding: bool,
    preferred_cli_id: String,
    scaffold_trigger_command: Option<String>,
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

    let source_exts = [
        ".rs", ".py", ".go", ".ts", ".tsx", ".js", ".jsx", ".cpp", ".cc", ".c", ".java", ".cs",
        ".kt", ".swift", ".rb", ".php",
    ];
    let is_source_file = |f: &str| source_exts.iter().any(|ext| f.ends_with(ext));

    let active_file = if scaffolding {
        files
            .iter()
            .find(|f| f.as_str() == "PROBLEM.md")
            .cloned()
            .unwrap_or_default()
    } else {
        files
            .iter()
            .find(|f| f.as_str() == "PROBLEM.md")
            .or_else(|| {
                files.iter().find(|f| {
                    is_source_file(f) && (f.starts_with("src/") || f.starts_with("src\\"))
                })
            })
            .or_else(|| files.iter().find(|f| is_source_file(f)))
            .cloned()
            .unwrap_or_default()
    };

    let active_file_content = if active_file.is_empty() {
        String::new()
    } else {
        workspace
            .read_file(&active_file)
            .unwrap_or_else(|_| String::new())
    };

    let unified_diff = workspace.generate_unified_patch().unwrap_or_default();

    Ok(WorkspaceViewModel {
        workspace_id: session_id.to_string(),
        problem_title: workspace.manifest().title.clone(),
        language: workspace.manifest().language.clone(),
        time_remaining_label: format!("{}:00", workspace.manifest().time_limit_minutes),
        brief_markdown: workspace.brief_markdown().to_string(),
        files,
        active_file,
        active_file_content,
        unified_diff,
        provenance_summary: format!(
            "Provenance active • {} events • base {}",
            provenance.events().len(),
            &workspace.base_commit()[..workspace.base_commit().len().min(8)]
        ),
        scaffolding,
        preferred_cli_id,
        scaffold_trigger_command,
        proctor_enabled: false,
        proctor_summary: String::new(),
    })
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
                .unwrap_or_else(|| {
                    option_env!("COBALT_API_URL")
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("https://cobalt-wajc.onrender.com")
                        .to_string()
                }),
        )
    };

    let dispatcher = match &api_url {
        Some(url) => {
            AuthDispatcher::ControlPlane(AuthManager::new(store, ControlPlaneAuthBackend::new(url)))
        }
        None => AuthDispatcher::LocalDev(AuthManager::new(store, LocalDevAuthBackend)),
    };

    let workspaces = Arc::new(Mutex::new(HashMap::new()));
    let lsp = LspManager::new();
    let pty = PtyManager::new();
    let proctor_provider: Arc<dyn ProctorProvider> = Arc::from(default_proctor_provider());
    let client = api_url.as_ref().map(ControlPlaneClient::new);

    let catalog_handler = Arc::new(AppCatalogHandler {
        client: client.clone(),
        runtime: runtime.clone(),
        workspaces: workspaces.clone(),
        lsp: lsp.clone(),
        pty: pty.clone(),
        proctor_provider: proctor_provider.clone(),
    });

    let workspace_handler = Arc::new(AppWorkspaceHandler {
        client,
        runtime: runtime.clone(),
        workspaces,
        lsp,
        pty,
        proctor_provider,
    });

    let auth_handler = Arc::new(AppAuthHandler {
        dispatcher,
        runtime,
        api_url,
    });
    let initial_session = auth_handler.restore_session();

    cobalt_ui::run_desktop_app(
        initial_session,
        auth_handler,
        catalog_handler,
        workspace_handler,
    );
    Ok(())
}
