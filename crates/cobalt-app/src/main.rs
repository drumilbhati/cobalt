//! Cobalt Desktop Client entry point.
//!
//! Restores any active Cobalt platform session (or launches on the dark-themed
//! Auth screen), loads the Problem Catalog from PostgreSQL/Control Plane,
//! downloads and verifies problem `.tar.gz` bundles from MinIO, and launches
//! the GPUI shell.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use cobalt_agent::pty::{PtyManager, TerminalColor, TerminalSnapshot};
use cobalt_api::ControlPlaneClient;
use cobalt_auth::{
    AuthManager, ControlPlaneAuthBackend, FileTokenStore, LocalDevAuthBackend, TokenStore,
};
use cobalt_lsp::{uri_to_path, LspManager, LspServerStatus};
use cobalt_protocol::{
    AuthSession, OAuthProvider, ProblemLanguageOption, ProblemManifest, ProblemSummary,
};
use cobalt_provenance::ProvenanceEngine;
use cobalt_ui::{
    AuthHandler, CatalogHandler, LspStatusSnapshot, PublicTestRunResult, TerminalCliOption,
    TerminalColorDto, TerminalRowDto, TerminalSnapshotDto, TerminalSpanDto, WorkspaceChangesDto,
    WorkspaceHandler, WorkspaceViewModel,
};
use cobalt_workspace::bundle::{default_workspace_cache_root, hydrate_from_tar_gz};
use cobalt_workspace::{copy_template_dir, ProblemWorkspace, WorkspaceWatcher};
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

struct LoadedWorkspace {
    workspace: ProblemWorkspace,
    watcher: Option<WorkspaceWatcher>,
    provenance: ProvenanceEngine,
}

struct AppCatalogHandler {
    client: Option<ControlPlaneClient>,
    runtime: Arc<Runtime>,
    workspaces: Arc<Mutex<HashMap<String, LoadedWorkspace>>>,
    lsp: LspManager,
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
        language: String,
    ) -> std::result::Result<WorkspaceViewModel, String> {
        let mut shared_brief_override: Option<String> = None;
        let (session_id, workspace) = match &self.client {
            Some(client) => self
                .runtime
                .block_on(async {
                    let session = client
                        .create_session(access_token, problem.id, &language)
                        .await?;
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
                let slug_root = PathBuf::from("problems").join(&problem.slug);
                let lang_dir = slug_root.join("languages").join(&language);
                let source_dir = if lang_dir.join("cobalt.problem.toml").exists() {
                    if !lang_dir.join("PROBLEM.md").exists()
                        && slug_root.join("PROBLEM.md").is_file()
                    {
                        shared_brief_override =
                            std::fs::read_to_string(slug_root.join("PROBLEM.md")).ok();
                    }
                    lang_dir
                } else {
                    slug_root
                };
                let session_id = Uuid::new_v4();
                let cache_dir = default_workspace_cache_root().join(session_id.to_string());
                copy_template_dir(&source_dir, &cache_dir).map_err(|e| format!("{e:#}"))?;
                if let Some(ref brief) = shared_brief_override {
                    let _ = std::fs::write(cache_dir.join("PROBLEM.md"), brief);
                }
                let ws = ProblemWorkspace::open(&cache_dir).map_err(|e| format!("{e:#}"))?;
                (session_id, ws)
            }
        };

        let mut model =
            build_workspace_view_model(session_id, &workspace).map_err(|e| format!("{e:#}"))?;
        if let Some(brief) = shared_brief_override {
            model.brief_markdown = brief;
        }
        self.lsp
            .register_workspace(&model.workspace_id, workspace.root());
        let watcher = WorkspaceWatcher::start(workspace.root()).ok();
        let provenance = ProvenanceEngine::new(
            session_id,
            workspace.manifest().id.clone(),
            workspace.base_commit().to_string(),
        );
        self.workspaces
            .lock()
            .expect("workspace registry poisoned")
            .insert(
                model.workspace_id.clone(),
                LoadedWorkspace {
                    workspace,
                    watcher,
                    provenance,
                },
            );
        Ok(model)
    }
}

struct AppWorkspaceHandler {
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

        for rel in &changes.changed_files {
            entry.provenance.record_file_edit(rel.clone(), 1, 0, None);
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

        let provenance_summary = Some(entry.provenance.summary(entry.workspace.base_commit()));
        WorkspaceChangesDto {
            changed_files: changes.changed_files,
            updated_file_list,
            provenance_summary,
        }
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

    let active_file = files
        .iter()
        .find(|f| is_source_file(f) && (f.starts_with("src/") || f.starts_with("src\\")))
        .or_else(|| files.iter().find(|f| is_source_file(f)))
        .cloned()
        .unwrap_or_else(|| "PROBLEM.md".to_string());

    let active_file_content = workspace
        .read_file(&active_file)
        .unwrap_or_else(|_| String::new());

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

fn read_manifest_from_dir(dir: &Path) -> Option<ProblemManifest> {
    ProblemWorkspace::read_manifest(dir).ok()
}

fn default_runtime_image_label(language: &str) -> String {
    match language.to_ascii_lowercase().as_str() {
        "rust" => "cobalt-rust:1.100",
        "python" | "py" => "cobalt-python:3.12",
        "typescript" | "ts" | "javascript" | "js" => "cobalt-node:22",
        "go" | "golang" => "cobalt-go:1.24",
        "java" => "cobalt-java:21",
        "cpp" | "c++" | "c" => "cobalt-cpp:18",
        _ => "cobalt-polyglot:latest",
    }
    .to_string()
}

fn list_local_dev_problems() -> Result<Vec<ProblemSummary>> {
    let root = PathBuf::from("problems");
    if !root.exists() {
        return Ok(Vec::new());
    }

    let mut manifests = Vec::new();
    for entry in std::fs::read_dir(&root)? {
        let dir = entry?.path();
        if !dir.is_dir() {
            continue;
        }
        let languages_dir = dir.join("languages");
        if languages_dir.is_dir() {
            for lang_entry in std::fs::read_dir(&languages_dir)? {
                let lang_dir = lang_entry?.path();
                if lang_dir.is_dir() {
                    if let Some(m) = read_manifest_from_dir(&lang_dir) {
                        manifests.push(m);
                    }
                }
            }
        } else if let Some(m) = read_manifest_from_dir(&dir) {
            manifests.push(m);
        }
    }

    let mut grouped: BTreeMap<String, ProblemSummary> = BTreeMap::new();
    for m in manifests {
        let runtime_image = default_runtime_image_label(&m.language);
        let option = ProblemLanguageOption {
            language: m.language.clone(),
            latest_version: m.version.clone(),
            time_limit_minutes: m.time_limit_minutes,
            runtime_image: runtime_image.clone(),
        };
        let entry = grouped
            .entry(m.id.clone())
            .or_insert_with(|| ProblemSummary {
                id: Uuid::new_v4(),
                slug: m.id.clone(),
                title: m.title.clone(),
                archetype: m.archetype,
                primary_language: m.language.clone(),
                difficulty: "medium".to_string(),
                latest_version: m.version.clone(),
                time_limit_minutes: m.time_limit_minutes,
                runtime_image,
                available_languages: Vec::new(),
            });
        entry.available_languages.push(option);
    }

    let mut out: Vec<ProblemSummary> = grouped.into_values().collect();
    for p in &mut out {
        p.available_languages
            .sort_by(|a, b| a.language.cmp(&b.language));
    }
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

    let workspaces = Arc::new(Mutex::new(HashMap::new()));
    let lsp = LspManager::new();
    let pty = PtyManager::new();

    let catalog_handler = Arc::new(AppCatalogHandler {
        client: api_url.as_ref().map(ControlPlaneClient::new),
        runtime: runtime.clone(),
        workspaces: workspaces.clone(),
        lsp: lsp.clone(),
    });

    let workspace_handler = Arc::new(AppWorkspaceHandler {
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
