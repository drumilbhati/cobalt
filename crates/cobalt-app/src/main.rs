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
use std::time::Duration;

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
use cobalt_protocol::{
    ArchiveBundleKind, AuthSession, OAuthProvider, ProblemArchetype, SaveSolutionArchiveRequest,
    SaveStarterArchiveRequest, SavedWorkspaceSummary, TopicDefinition,
};
use cobalt_provenance::ProvenanceEngine;
use cobalt_ui::{
    AuthHandler, CatalogHandler, LspStatusSnapshot, PublicTestRunResult, TerminalCliOption,
    TerminalColorDto, TerminalRowDto, TerminalSnapshotDto, TerminalSpanDto, WorkspaceChangesDto,
    WorkspaceHandler, WorkspaceViewModel,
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
    workspace: ProblemWorkspace,
    watcher: Option<WorkspaceWatcher>,
    provenance: ProvenanceEngine,
}

struct AppCatalogHandler {
    client: Option<ControlPlaneClient>,
    runtime: Arc<Runtime>,
    workspaces: Arc<Mutex<HashMap<String, LoadedWorkspace>>>,
    lsp: LspManager,
    pty: PtyManager,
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

    fn start_topic_scaffold(
        &self,
        _access_token: &str,
        topic: TopicDefinition,
        language: String,
        difficulty: String,
        generator_cli_id: String,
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

        let model = build_workspace_view_model(
            workspace_uuid,
            &workspace,
            true,
            generator_cli_id.clone(),
            Some(SCAFFOLD_TRIGGER_LINE.to_string()),
        )
        .map_err(|e| format!("{e:#}"))?;

        self.lsp
            .register_workspace(&model.workspace_id, workspace.root());
        let watcher = WorkspaceWatcher::start(workspace.root()).ok();
        let provenance = ProvenanceEngine::new(
            workspace_uuid,
            workspace.manifest().id.clone(),
            workspace.base_commit().to_string(),
        );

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
                    workspace,
                    watcher,
                    provenance,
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

        let model =
            build_workspace_view_model(local_ws_id, &workspace, false, generator_cli.clone(), None)
                .map_err(|e| format!("{e:#}"))?;

        self.lsp
            .register_workspace(&model.workspace_id, workspace.root());
        let watcher = WorkspaceWatcher::start(workspace.root()).ok();
        let provenance = ProvenanceEngine::new(
            local_ws_id,
            workspace.manifest().id.clone(),
            workspace.base_commit().to_string(),
        );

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
                    workspace,
                    watcher,
                    provenance,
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
    ) -> std::result::Result<String, String> {
        let (archive_id, patch, patch_sha, solution_tar_gz, provenance) = {
            let mut guard = self.workspaces.lock().expect("workspace registry poisoned");
            let entry = guard
                .get_mut(workspace_id)
                .ok_or_else(|| format!("Workspace `{workspace_id}` not loaded"))?;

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

            (entry.archive_id, patch, patch_sha, tar_bytes, signed)
        };

        let _ =
            archive_store::save_local_solution(archive_id, &patch, &solution_tar_gz, tests_passed);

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
                return Ok("Saved starter + solution archive to MinIO & PostgreSQL".to_string());
            }
        }

        Ok("Saved solution archive locally (~/.cobalt/archive)".to_string())
    }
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
    let client = api_url.as_ref().map(ControlPlaneClient::new);

    let catalog_handler = Arc::new(AppCatalogHandler {
        client: client.clone(),
        runtime: runtime.clone(),
        workspaces: workspaces.clone(),
        lsp: lsp.clone(),
        pty: pty.clone(),
    });

    let workspace_handler = Arc::new(AppWorkspaceHandler {
        client,
        runtime: runtime.clone(),
        workspaces,
        lsp,
        pty,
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
