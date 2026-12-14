//! Thin UI isolation wrapper over `gpui-kit` (ADR 0001).
//!
//! All direct `gpui-kit` / `gpui` imports live strictly inside this crate so
//! pre-1.0 upstream API churn never leaks into feature or domain crates.

mod app_icon;
mod auth_view;
mod catalog_view;
mod terminal_view;
pub mod theme;
mod workspace_view;

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use cobalt_protocol::{
    ArchiveBundleKind, AuthSession, OAuthProvider, ProctorConsentRecord, ProctorPermissionStatus,
    SavedWorkspaceSummary, TopicDefinition,
};
use gpui_kit::*;
use uuid::Uuid;

use auth_view::AuthView;
use catalog_view::CatalogView;
use workspace_view::WorkspaceView;

/// Callback bridge injected by `cobalt-app` so `cobalt-ui` never depends
/// directly on `cobalt-auth` or networking crates.
pub trait AuthHandler: Send + Sync + 'static {
    fn backend_label(&self) -> String;
    fn sign_in_oauth(&self, provider: OAuthProvider) -> Result<AuthSession, String>;
    fn redeem_invite(
        &self,
        code: String,
        candidate_name: Option<String>,
    ) -> Result<AuthSession, String>;
    fn sign_out(&self) -> Result<(), String>;
}

/// Callback bridge for listing local CLIs, scaffolding topic workspaces, and opening MinIO archives.
pub trait CatalogHandler: Send + Sync + 'static {
    fn list_available_clis(&self) -> Vec<TerminalCliOption>;

    fn proctor_permission_status(&self) -> ProctorPermissionStatus {
        ProctorPermissionStatus {
            screen_recording_granted: true,
            camera_permission_granted: true,
            can_prompt: false,
            platform_note: "Proctoring ready.".to_string(),
        }
    }

    fn request_proctor_permission(&self) -> ProctorPermissionStatus {
        self.proctor_permission_status()
    }

    fn start_topic_scaffold(
        &self,
        access_token: &str,
        topic: TopicDefinition,
        language: String,
        difficulty: String,
        generator_cli_id: String,
        proctor_consent: Option<ProctorConsentRecord>,
    ) -> Result<WorkspaceViewModel, String>;
    fn list_saved_workspaces(
        &self,
        access_token: &str,
    ) -> Result<Vec<SavedWorkspaceSummary>, String>;
    fn open_saved_workspace(
        &self,
        access_token: &str,
        workspace_id: Uuid,
        kind: ArchiveBundleKind,
        proctor_consent: Option<ProctorConsentRecord>,
    ) -> Result<WorkspaceViewModel, String>;
}

/// Result returned by running a workspace's configured public test suite.
#[derive(Debug, Clone, Default)]
pub struct PublicTestRunResult {
    pub passed: bool,
    pub exit_code: Option<i32>,
    pub output: String,
    pub duration_ms: u64,
}

/// Snapshot of the language server status for the currently active file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LspStatusSnapshot {
    pub label: String,
    pub ready: bool,
    pub hint: Option<String>,
}

impl Default for LspStatusSnapshot {
    fn default() -> Self {
        Self {
            label: "LSP: off".to_string(),
            ready: false,
            hint: None,
        }
    }
}

/// Local CLI or shell option that can be launched inside the workspace terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalCliOption {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalColorDto {
    Default,
    Indexed(u8),
    Rgb(u8, u8, u8),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalSpanDto {
    pub text: String,
    pub fg: TerminalColorDto,
    pub bg: TerminalColorDto,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub inverse: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalRowDto {
    pub spans: Vec<TerminalSpanDto>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalSnapshotDto {
    pub generation: u64,
    pub cli_id: String,
    pub cli_label: String,
    pub rows: Vec<TerminalRowDto>,
    pub rows_count: u16,
    pub cols_count: u16,
    pub cursor_row: u16,
    pub cursor_col: u16,
    pub show_cursor: bool,
    pub exited: bool,
    pub exit_status: Option<String>,
}

/// External disk modifications detected in the active problem workspace.
#[derive(Debug, Clone, Default)]
pub struct WorkspaceChangesDto {
    pub changed_files: Vec<String>,
    pub updated_file_list: Option<Vec<String>>,
    pub provenance_summary: Option<String>,
    pub updated_brief_markdown: Option<String>,
}

/// Callback bridge for reading/writing workspace files, refreshing diffs, running tests, LSP, and embedded terminal.
pub trait WorkspaceHandler: Send + Sync + 'static {
    fn read_file(&self, workspace_id: &str, rel_path: &str) -> Result<String, String>;
    fn write_file(&self, workspace_id: &str, rel_path: &str, content: &str) -> Result<(), String>;
    fn refresh_diff(&self, workspace_id: &str) -> Result<String, String>;
    fn run_public_tests(&self, workspace_id: &str) -> Result<PublicTestRunResult, String>;

    fn lsp_open_document(
        &self,
        _workspace_id: &str,
        _rel_path: &str,
        _text: &str,
    ) -> LspStatusSnapshot {
        LspStatusSnapshot::default()
    }

    fn lsp_change_document(&self, _workspace_id: &str, _rel_path: &str, _text: &str) {}

    fn lsp_close_document(&self, _workspace_id: &str, _rel_path: &str) {}

    fn lsp_status(&self, _workspace_id: &str, _rel_path: &str) -> LspStatusSnapshot {
        LspStatusSnapshot::default()
    }

    fn lsp_completions(
        &self,
        _workspace_id: &str,
        _rel_path: &str,
        _position: lsp_types::Position,
        _text: &str,
        _trigger_char: Option<String>,
    ) -> Result<Vec<lsp_types::CompletionItem>, String> {
        Ok(Vec::new())
    }

    fn lsp_hover(
        &self,
        _workspace_id: &str,
        _rel_path: &str,
        _position: lsp_types::Position,
    ) -> Result<Option<lsp_types::Hover>, String> {
        Ok(None)
    }

    fn lsp_definition(
        &self,
        _workspace_id: &str,
        _rel_path: &str,
        _position: lsp_types::Position,
    ) -> Result<Vec<lsp_types::LocationLink>, String> {
        Ok(Vec::new())
    }

    fn lsp_diagnostics(&self, _workspace_id: &str, _rel_path: &str) -> Vec<lsp_types::Diagnostic> {
        Vec::new()
    }

    fn resolve_workspace_uri(&self, _workspace_id: &str, _uri: &str) -> Option<String> {
        None
    }

    fn list_available_clis(&self) -> Vec<TerminalCliOption> {
        Vec::new()
    }

    fn terminal_start(
        &self,
        _workspace_id: &str,
        _cli_id: &str,
        _rows: u16,
        _cols: u16,
    ) -> Result<(), String> {
        Err("Terminal not configured".to_string())
    }

    fn terminal_write(&self, _workspace_id: &str, _bytes: &[u8]) -> Result<(), String> {
        Ok(())
    }

    fn terminal_resize(&self, _workspace_id: &str, _rows: u16, _cols: u16) -> Result<(), String> {
        Ok(())
    }

    fn terminal_snapshot(
        &self,
        _workspace_id: &str,
        _scroll_offset: usize,
    ) -> Option<TerminalSnapshotDto> {
        None
    }

    fn terminal_close(&self, _workspace_id: &str) {}

    fn poll_workspace_changes(&self, _workspace_id: &str) -> WorkspaceChangesDto {
        WorkspaceChangesDto::default()
    }

    fn finalize_scaffold_and_archive(
        &self,
        _access_token: &str,
        _workspace_id: &str,
    ) -> Result<WorkspaceViewModel, String> {
        Err("Scaffolding handler not configured".to_string())
    }

    fn save_solution_archive(
        &self,
        _access_token: &str,
        _workspace_id: &str,
        _tests_passed: Option<bool>,
    ) -> Result<SubmissionReportDto, String> {
        Err("Archive handler not configured".to_string())
    }

    fn poll_proctor(&self, _access_token: &str, _workspace_id: &str) -> ProctorTickDto {
        ProctorTickDto::default()
    }
}

/// Captured proctoring screenshot or webcam frame saved locally (and uploaded to Neon Object Storage).
#[derive(Debug, Clone)]
pub struct ProctorSnapshotItemDto {
    pub local_path: PathBuf,
    pub captured_at: String,
    pub active_app: String,
    pub display_count: u32,
    pub source: String,
}

/// Live proctoring telemetry summary returned to `WorkspaceView` on each poll tick.
#[derive(Debug, Clone, Default)]
pub struct ProctorTickDto {
    pub enabled: bool,
    pub display_count: u32,
    pub anomaly_count: usize,
    pub latest_warning: Option<String>,
    pub status_label: String,
    pub snapshots: Vec<ProctorSnapshotItemDto>,
}

/// Final submission summary returned after archiving a solution once.
#[derive(Debug, Clone)]
pub struct SubmissionReportDto {
    pub archive_status_message: String,
    pub tests_passed: bool,
    pub test_duration_ms: u64,
    pub test_output: String,
    pub correctness_score: f32,
    pub process_score: f32,
    pub integrity_score: f32,
    pub total_score: f32,
    pub provenance_summary: String,
    pub proctor_enabled: bool,
    pub proctor_anomalies: Vec<String>,
    pub proctor_snapshots: Vec<ProctorSnapshotItemDto>,
}

/// Immutable view-model snapshot rendered by the Cobalt desktop shell.
#[derive(Debug, Clone, Default)]
pub struct WorkspaceViewModel {
    pub workspace_id: String,
    pub problem_title: String,
    pub language: String,
    pub time_remaining_label: String,
    pub brief_markdown: String,
    pub files: Vec<String>,
    pub active_file: String,
    pub active_file_content: String,
    pub unified_diff: String,
    pub provenance_summary: String,
    pub scaffolding: bool,
    pub preferred_cli_id: String,
    pub scaffold_trigger_command: Option<String>,
    pub proctor_enabled: bool,
    pub proctor_summary: String,
}

/// Root screen router switching cleanly across `AuthView` -> `CatalogView` -> `WorkspaceView`.
pub struct CobaltAppView {
    session: Option<AuthSession>,
    workspace_active: bool,
    auth_view: Entity<AuthView>,
    catalog_view: Entity<CatalogView>,
    workspace_view: Entity<WorkspaceView>,
}

impl CobaltAppView {
    pub fn new(
        initial_session: Option<AuthSession>,
        auth_handler: Arc<dyn AuthHandler>,
        catalog_handler: Arc<dyn CatalogHandler>,
        workspace_handler: Arc<dyn WorkspaceHandler>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let app_handle_login = cx.entity().downgrade();
        let on_authenticated = Rc::new(move |session: AuthSession, cx: &mut App| {
            let _ = app_handle_login.update(cx, |this, cx| {
                this.session = Some(session.clone());
                this.workspace_active = false;
                this.catalog_view.update(cx, |cat, cx| {
                    cat.set_session_and_refresh(Some(session.clone()), cx);
                });
                this.workspace_view.update(cx, |ws, cx| {
                    ws.set_session(Some(session), cx);
                });
                cx.notify();
            });
        });

        let app_handle_open_ws = cx.entity().downgrade();
        let on_open_workspace = Rc::new(
            move |model: WorkspaceViewModel, window: &mut Window, cx: &mut App| {
                let _ = app_handle_open_ws.update(cx, |this, cx| {
                    this.workspace_active = true;
                    this.workspace_view.update(cx, |ws, cx| {
                        ws.load_model(model, window, cx);
                    });
                    cx.notify();
                });
            },
        );

        let app_handle_back = cx.entity().downgrade();
        let on_back_to_catalog = Rc::new(move |cx: &mut App| {
            let _ = app_handle_back.update(cx, |this, cx| {
                this.workspace_active = false;
                let session = this.session.clone();
                this.catalog_view.update(cx, |cat, cx| {
                    cat.set_session_and_refresh(session, cx);
                });
                cx.notify();
            });
        });

        let app_handle_logout = cx.entity().downgrade();
        let logout_handler = auth_handler.clone();
        let on_sign_out = Rc::new(move |cx: &mut App| {
            let handler = logout_handler.clone();
            let app_handle = app_handle_logout.clone();
            cx.spawn(async move |cx| {
                let _ = cx
                    .background_executor()
                    .spawn(async move { handler.sign_out() })
                    .await;
                let _ = app_handle.update(cx, |this, cx| {
                    this.session = None;
                    this.workspace_active = false;
                    this.catalog_view.update(cx, |cat, cx| {
                        cat.set_session_and_refresh(None, cx);
                    });
                    cx.notify();
                });
            })
            .detach();
        });

        let auth_view =
            cx.new(|cx| AuthView::new(auth_handler.clone(), on_authenticated, window, cx));
        let catalog_view = cx.new(|cx| {
            CatalogView::new(
                catalog_handler,
                initial_session.clone(),
                on_open_workspace,
                on_sign_out.clone(),
                window,
                cx,
            )
        });
        let workspace_view = cx.new(|cx| {
            WorkspaceView::new(
                WorkspaceViewModel::default(),
                initial_session.clone(),
                workspace_handler,
                on_back_to_catalog,
                on_sign_out,
                window,
                cx,
            )
        });

        Self {
            session: initial_session,
            workspace_active: false,
            auth_view,
            catalog_view,
            workspace_view,
        }
    }
}

impl Render for CobaltAppView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        if self.session.is_none() {
            self.auth_view.clone().into_any_element()
        } else if self.workspace_active {
            self.workspace_view.clone().into_any_element()
        } else {
            self.catalog_view.clone().into_any_element()
        }
    }
}

/// Boots the native GPUI application window hosting the Cobalt auth, catalog & workspace router.
pub fn run_desktop_app(
    initial_session: Option<AuthSession>,
    auth_handler: Arc<dyn AuthHandler>,
    catalog_handler: Arc<dyn CatalogHandler>,
    workspace_handler: Arc<dyn WorkspaceHandler>,
) {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            app_icon::install_app_icon();
            cx.bind_keys([KeyBinding::new(
                "ctrl-space",
                gpui_kit::component::input::ShowCompletions,
                Some("Input"),
            )]);
            theme::apply_cobalt_theme(cx);

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1440.), px(900.)),
                    cx,
                ))),
                ..Default::default()
            };

            let session = initial_session.clone();
            let auth = auth_handler.clone();
            let catalog = catalog_handler.clone();
            let workspace = workspace_handler.clone();

            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| CobaltAppView::new(session, auth, catalog, workspace, window, cx))
            })
            .detach_and_log_err(cx);
        });
}
