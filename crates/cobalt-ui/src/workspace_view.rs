//! Technical dark-mode native GPUI IDE Workspace (`Zed` / `Linear` / `Raycast`
//! inspired aesthetic).
//!
//! Layout structure:
//! - Top Bar (`36px`): `Co 27` periodic mark + problem title | centered monospace
//!   countdown timer | `Run Tests` + Cobalt `Submit`.
//! - 3-Pane Docked Split (`0px` radius, `1px` `#222633` hairline dividers):
//!   - Left Rail (`20%`, min `220px`, collapsible): `Files` tree & `Spec` toggle.
//!   - Center Pane (`52%`): single-row file tabs, `Code` / `Diff` view toggle,
//!     Tree-sitter `Editor` / split `Diff`, and collapsible public test console.
//!   - Right Agent Pane (`28%`, min `320px`, collapsible): live embedded PTY
//!     `AI Terminal` (`claude`/`codex`/`gemini`/`aider`/`zsh`).
//! - Bottom Status Bar (`24px`): active local agent with `6px` dot, LSP & cursor
//!   metadata, provenance recording indicator, and tabular diff summary (`+A -D`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::{
    breadcrumb::{Breadcrumb, BreadcrumbItem},
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    diff::{Diff, DiffChangeIndicator, DiffFile, DiffHoverHighlight, DiffMode, DiffState},
    input::{
        CompletionMenuOptions, CompletionProvider, DefinitionProvider, Editor, EditorState,
        GutterStyle, HoverProvider, InputEvent, Rope, RopeExt as _, TabSize,
    },
    list::ListItem,
    resizable::{h_resizable, resizable_panel, v_resizable},
    scroll::ScrollableElement as _,
    tab::{Tab, TabBar},
    text::TextView,
    tree::{tree, TreeEntry, TreeItem, TreeState},
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use cobalt_protocol::AuthSession;

use crate::terminal_view::TerminalView;
use crate::theme::{
    colors, layout, periodic_tile_mark, radius, space, type_scale, vertical_divider,
};
use crate::{
    LspStatusSnapshot, ProctorSnapshotItemDto, PublicTestRunResult, SubmissionReportDto,
    WorkspaceHandler, WorkspaceViewModel,
};

type SignOutCallback = Rc<dyn Fn(&mut App)>;
type BackToCatalogCallback = Rc<dyn Fn(&mut App)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LeftRailTab {
    Files,
    Spec,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CenterMode {
    Code,
    Preview,
    Diff,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DiffStats {
    files: usize,
    added: usize,
    removed: usize,
}

struct OpenBuffer {
    editor_state: Entity<EditorState>,
    dirty: bool,
    suppress_next_change: bool,
    last_diags: Vec<lsp_types::Diagnostic>,
    _subscription: Subscription,
}

struct CobaltEditorLspProvider {
    workspace_id: String,
    rel_path: String,
    handler: Arc<dyn WorkspaceHandler>,
}

impl CompletionProvider for CobaltEditorLspProvider {
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        trigger: lsp_types::CompletionContext,
        _window: &mut Window,
        cx: &mut App,
    ) -> Task<anyhow::Result<lsp_types::CompletionResponse>> {
        let position = text.offset_to_position(offset);
        let text_snapshot = text.to_string();
        let handler = self.handler.clone();
        let workspace_id = self.workspace_id.clone();
        let rel_path = self.rel_path.clone();
        let trigger_char = trigger.trigger_character;
        cx.background_executor().spawn(async move {
            let items = handler
                .lsp_completions(
                    &workspace_id,
                    &rel_path,
                    position,
                    &text_snapshot,
                    trigger_char,
                )
                .map_err(|e| anyhow::anyhow!(e))?;
            Ok(lsp_types::CompletionResponse::Array(items))
        })
    }

    fn is_completion_trigger(&self, _offset: usize, new_text: &str, _cx: &mut App) -> bool {
        !new_text.is_empty()
            && (matches!(new_text, "." | ":" | ">" | "/" | "@")
                || new_text.chars().all(|ch| ch.is_alphanumeric() || ch == '_'))
    }
}

impl HoverProvider for CobaltEditorLspProvider {
    fn hover(
        &self,
        text: &Rope,
        offset: usize,
        _window: &mut Window,
        cx: &mut App,
    ) -> Task<anyhow::Result<Option<lsp_types::Hover>>> {
        let position = text.offset_to_position(offset);
        let handler = self.handler.clone();
        let workspace_id = self.workspace_id.clone();
        let rel_path = self.rel_path.clone();
        cx.background_executor().spawn(async move {
            handler
                .lsp_hover(&workspace_id, &rel_path, position)
                .map_err(|e| anyhow::anyhow!(e))
        })
    }
}

impl DefinitionProvider for CobaltEditorLspProvider {
    fn definitions(
        &self,
        text: &Rope,
        offset: usize,
        _window: &mut Window,
        cx: &mut App,
    ) -> Task<anyhow::Result<Vec<lsp_types::LocationLink>>> {
        let position = text.offset_to_position(offset);
        let handler = self.handler.clone();
        let workspace_id = self.workspace_id.clone();
        let rel_path = self.rel_path.clone();
        cx.background_executor().spawn(async move {
            handler
                .lsp_definition(&workspace_id, &rel_path, position)
                .map_err(|e| anyhow::anyhow!(e))
        })
    }
}

pub struct WorkspaceView {
    model: WorkspaceViewModel,
    session: Option<AuthSession>,
    workspace_handler: Arc<dyn WorkspaceHandler>,
    tree_state: Entity<TreeState>,
    buffers: HashMap<String, OpenBuffer>,
    open_tabs: Vec<String>,
    active_file: String,
    diff_state: Entity<DiffState>,
    terminal_view: Entity<TerminalView>,
    has_diff_files: bool,
    diff_stats: DiffStats,
    diff_mode: DiffMode,
    left_tab: LeftRailTab,
    center_mode: CenterMode,
    show_explorer: bool,
    show_console: bool,
    show_inspector: bool,
    running_tests: bool,
    archiving: bool,
    submitted: bool,
    submission_report: Option<SubmissionReportDto>,
    show_report_modal: bool,
    live_proctor_snapshots: Vec<ProctorSnapshotItemDto>,
    last_test_run: Option<PublicTestRunResult>,
    lsp_status: LspStatusSnapshot,
    proctor_status_label: String,
    proctor_anomaly_count: usize,
    proctor_warning: Option<String>,
    dismissed_warning: Option<String>,
    proctor_tick_counter: u32,
    status_message: String,
    _diff_task: Option<Task<()>>,
    _lsp_poll_task: Option<Task<()>>,
    _test_task: Option<Task<()>>,
    _archive_task: Option<Task<()>>,
    on_back_to_catalog: BackToCatalogCallback,
    on_sign_out: SignOutCallback,
}

impl WorkspaceView {
    pub fn new(
        model: WorkspaceViewModel,
        session: Option<AuthSession>,
        workspace_handler: Arc<dyn WorkspaceHandler>,
        on_back_to_catalog: BackToCatalogCallback,
        on_sign_out: SignOutCallback,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let tree_state = cx.new(|cx| TreeState::new(cx));
        let diff_state = cx.new(|cx| DiffState::new(Vec::<DiffFile>::new(), cx));
        let terminal_view = cx.new(|cx| TerminalView::new(workspace_handler.clone(), cx));

        let mut view = Self {
            model: WorkspaceViewModel::default(),
            session,
            workspace_handler,
            tree_state,
            buffers: HashMap::new(),
            open_tabs: Vec::new(),
            active_file: String::new(),
            diff_state,
            terminal_view,
            has_diff_files: false,
            diff_stats: DiffStats {
                files: 0,
                added: 0,
                removed: 0,
            },
            diff_mode: DiffMode::Split,
            left_tab: LeftRailTab::Files,
            center_mode: CenterMode::Code,
            show_explorer: true,
            show_console: false,
            show_inspector: true,
            running_tests: false,
            archiving: false,
            submitted: false,
            submission_report: None,
            show_report_modal: false,
            live_proctor_snapshots: Vec::new(),
            last_test_run: None,
            lsp_status: LspStatusSnapshot::default(),
            proctor_status_label: String::new(),
            proctor_anomaly_count: 0,
            proctor_warning: None,
            dismissed_warning: None,
            proctor_tick_counter: 0,
            status_message: "Workspace ready".to_string(),
            _diff_task: None,
            _lsp_poll_task: None,
            _test_task: None,
            _archive_task: None,
            on_back_to_catalog,
            on_sign_out,
        };
        view.diff_state.update(cx, |state, cx| {
            state.set_mode(DiffMode::Split, cx);
        });
        if !model.workspace_id.is_empty() || !model.active_file.is_empty() {
            view.load_model(model, window, cx);
        }
        view
    }

    pub fn load_model(
        &mut self,
        model: WorkspaceViewModel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.buffers.clear();
        self.open_tabs.clear();
        self.last_test_run = None;
        self.running_tests = false;
        self.archiving = false;
        self.submitted = false;
        self.submission_report = None;
        self.show_report_modal = false;
        self.live_proctor_snapshots.clear();
        self.proctor_status_label = model.proctor_summary.clone();
        self.proctor_anomaly_count = 0;
        self.proctor_warning = None;
        self.dismissed_warning = None;
        self.proctor_tick_counter = 0;

        let tree_items = build_file_tree(&model.files);
        self.tree_state.update(cx, |tree, cx| {
            tree.set_items(tree_items, cx);
        });

        let initial_file = model.active_file.clone();
        let initial_content = model.active_file_content.clone();
        let initial_diff = model.unified_diff.clone();
        let ws_id = model.workspace_id.clone();
        let pref_cli = model.preferred_cli_id.clone();
        let trigger_cmd = model.scaffold_trigger_command.clone();
        let is_scaffolding = model.scaffolding;

        self.model = model;
        self.apply_patch_to_diff_state(&initial_diff, cx);

        self.terminal_view.update(cx, |term, cx| {
            let pref_opt = (!pref_cli.is_empty()).then_some(pref_cli.as_str());
            term.set_workspace_with_cli(ws_id.clone(), pref_opt, trigger_cmd, cx);
        });

        if !ws_id.is_empty() {
            self.start_lsp_poll_loop(window, cx);
        }

        if !initial_file.is_empty() {
            let is_md = is_markdown_path(&initial_file);
            self.activate_buffer_with_content(initial_file, initial_content, window, cx);
            if is_md {
                self.center_mode = CenterMode::Preview;
            }
        } else {
            self.active_file.clear();
            self.lsp_status = LspStatusSnapshot::default();
            if is_scaffolding {
                self.left_tab = LeftRailTab::Spec;
                let term_focus = self.terminal_view.read(cx).focus_handle();
                window.focus(&term_focus, cx);
            }
        }

        self.status_message = if is_scaffolding {
            "Scaffolding starter repo via local AI CLI...".to_string()
        } else {
            "Workspace hydrated".to_string()
        };
        cx.notify();
    }

    pub fn set_session(&mut self, session: Option<AuthSession>, cx: &mut Context<Self>) {
        self.session = session;
        self.status_message = "Session updated".to_string();
        cx.notify();
    }

    fn open_file(&mut self, rel_path: &str, window: &mut Window, cx: &mut Context<Self>) {
        if is_markdown_path(rel_path) {
            if self.active_file != rel_path || self.center_mode == CenterMode::Diff {
                self.center_mode = CenterMode::Preview;
            }
        } else if self.center_mode != CenterMode::Code {
            self.center_mode = CenterMode::Code;
        }
        if self.buffers.contains_key(rel_path) {
            self.active_file = rel_path.to_string();
            if !self.open_tabs.iter().any(|p| p == rel_path) {
                self.open_tabs.push(rel_path.to_string());
            }
            if !self.model.workspace_id.is_empty() {
                self.lsp_status = self
                    .workspace_handler
                    .lsp_status(&self.model.workspace_id, rel_path);
            }
            self.select_in_tree(rel_path, cx);
            if let Some(buf) = self.buffers.get(rel_path) {
                let focus = buf.editor_state.read(cx).focus_handle(cx);
                window.focus(&focus, cx);
            }
            cx.notify();
            return;
        }

        let content = if self.model.workspace_id.is_empty() {
            String::new()
        } else {
            match self
                .workspace_handler
                .read_file(&self.model.workspace_id, rel_path)
            {
                Ok(text) => text,
                Err(err) => {
                    self.status_message = format!("Failed opening {rel_path}: {err}");
                    cx.notify();
                    return;
                }
            }
        };

        self.activate_buffer_with_content(rel_path.to_string(), content, window, cx);
        self.status_message = format!("Opened {rel_path}");
        cx.notify();
    }

    fn activate_buffer_with_content(
        &mut self,
        rel_path: String,
        content: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = tree_sitter_language_for_path(&rel_path);
        let tab_size = tab_size_for_path(&rel_path);

        let editor_state = cx.new(|cx| {
            EditorState::new(window, cx)
                .language(lang)
                .line_number(true)
                .folding(true)
                .searchable(true)
                .tab_size(tab_size)
                .default_value(content.clone())
        });

        if !self.model.workspace_id.is_empty() {
            let provider = Rc::new(CobaltEditorLspProvider {
                workspace_id: self.model.workspace_id.clone(),
                rel_path: rel_path.clone(),
                handler: self.workspace_handler.clone(),
            });
            let view_weak = cx.entity().downgrade();
            let handler_for_def = self.workspace_handler.clone();
            let ws_id_for_def = self.model.workspace_id.clone();
            let current_rel = rel_path.clone();
            editor_state.update(cx, |state, cx| {
                let lsp = state.lsp_mut();
                lsp.completion_provider = Some(provider.clone());
                lsp.hover_provider = Some(provider.clone());
                lsp.definition_provider = Some(provider);
                lsp.completion_menu = CompletionMenuOptions {
                    max_width: px(460.),
                };
                lsp.show_document = Some(Rc::new(move |params, window, cx| {
                    if params.external == Some(true) {
                        return false;
                    }
                    let Some(target_rel) =
                        handler_for_def.resolve_workspace_uri(&ws_id_for_def, params.uri.as_str())
                    else {
                        let view_msg = view_weak.clone();
                        window.defer(cx, move |_, cx| {
                            let _ = view_msg.update(cx, |this, cx| {
                                this.status_message =
                                    "Definition is outside workspace (external/stdlib)".to_string();
                                cx.notify();
                            });
                        });
                        return true;
                    };
                    if target_rel == current_rel {
                        return false;
                    }
                    let selection = params.selection;
                    let view_jump = view_weak.clone();
                    window.defer(cx, move |window, cx| {
                        let _ = view_jump.update(cx, |this, cx| {
                            this.open_file(&target_rel, window, cx);
                            if let Some(sel) = selection {
                                if let Some(buf) = this.buffers.get(&target_rel) {
                                    buf.editor_state.update(cx, |ed, cx| {
                                        ed.unfold_at(sel.start, cx);
                                        ed.set_cursor_position(sel.start, window, cx);
                                    });
                                }
                            }
                        });
                    });
                    true
                }));
                state.refresh(cx);
            });

            self.lsp_status = self.workspace_handler.lsp_open_document(
                &self.model.workspace_id,
                &rel_path,
                &content,
            );
        }

        let path_for_sub = rel_path.clone();
        let subscription = cx.subscribe(
            &editor_state,
            move |this, state, event: &InputEvent, cx| match event {
                InputEvent::Change => {
                    this.handle_buffer_changed(&path_for_sub, state, cx);
                }
                InputEvent::Focus | InputEvent::Blur | InputEvent::PressEnter { .. } => {
                    cx.notify();
                }
            },
        );

        self.buffers.insert(
            rel_path.clone(),
            OpenBuffer {
                editor_state: editor_state.clone(),
                dirty: false,
                suppress_next_change: false,
                last_diags: Vec::new(),
                _subscription: subscription,
            },
        );

        if !self.open_tabs.iter().any(|p| p == &rel_path) {
            self.open_tabs.push(rel_path.clone());
        }
        self.active_file = rel_path.clone();
        self.select_in_tree(&rel_path, cx);

        let focus = editor_state.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    }

    fn handle_buffer_changed(
        &mut self,
        rel_path: &str,
        editor_state: Entity<EditorState>,
        cx: &mut Context<Self>,
    ) {
        if let Some(buf) = self.buffers.get_mut(rel_path) {
            if buf.suppress_next_change {
                buf.suppress_next_change = false;
                return;
            }
            buf.dirty = true;
        }
        let content = editor_state.read(cx).value().to_string();
        if self.model.workspace_id.is_empty() {
            cx.notify();
            return;
        }

        if let Err(err) =
            self.workspace_handler
                .write_file(&self.model.workspace_id, rel_path, &content)
        {
            self.status_message = format!("Save failed for {rel_path}: {err}");
            cx.notify();
            return;
        }

        if let Some(buf) = self.buffers.get_mut(rel_path) {
            buf.dirty = false;
        }
        if rel_path == "PROBLEM.md" {
            self.model.brief_markdown = content.clone();
        }
        self.workspace_handler
            .lsp_change_document(&self.model.workspace_id, rel_path, &content);
        self.schedule_diff_refresh(cx);
        self.status_message = format!("Saved {rel_path}");
        cx.notify();
    }

    fn start_lsp_poll_loop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.model.workspace_id.is_empty() {
            return;
        }
        self._lsp_poll_task = Some(cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(450))
                .await;
            let keep_going = this
                .update_in(cx, |this, window, cx| {
                    if this.model.workspace_id.is_empty() {
                        return true;
                    }
                    let ws_id = this.model.workspace_id.clone();
                    let mut changed = false;

                    if !this.active_file.is_empty() {
                        let active = this.active_file.clone();
                        let status = this.workspace_handler.lsp_status(&ws_id, &active);
                        if status != this.lsp_status {
                            changed = true;
                            if let Some(ref hint) = status.hint {
                                this.status_message =
                                    format!("{} — install via: {hint}", status.label);
                            } else if status.ready {
                                this.status_message =
                                    format!("{} ready for {active}", status.label);
                            }
                        }
                        this.lsp_status = status;

                        let diags = this.workspace_handler.lsp_diagnostics(&ws_id, &active);
                        if let Some(buf) = this.buffers.get_mut(&active) {
                            if buf.last_diags != diags {
                                buf.last_diags = diags.clone();
                                let ed = buf.editor_state.clone();
                                ed.update(cx, |state, cx| {
                                    let rope = state.text().clone();
                                    if let Some(set) = state.diagnostics_mut() {
                                        set.reset(&rope);
                                        set.extend(diags);
                                    }
                                    cx.notify();
                                });
                                changed = true;
                            }
                        }
                    }

                    let disk_changes = this.workspace_handler.poll_workspace_changes(&ws_id);
                    if let Some(summary) = disk_changes.provenance_summary {
                        if this.model.provenance_summary != summary {
                            this.model.provenance_summary = summary;
                            changed = true;
                        }
                    }
                    if let Some(new_brief) = disk_changes.updated_brief_markdown {
                        if this.model.brief_markdown != new_brief {
                            this.model.brief_markdown = new_brief;
                            changed = true;
                        }
                    }
                    if let Some(new_files) = disk_changes.updated_file_list {
                        if this.model.files != new_files {
                            let items = build_file_tree(&new_files);
                            this.model.files = new_files;
                            this.tree_state.update(cx, |tree, cx| {
                                tree.set_items(items, cx);
                            });
                            changed = true;
                        }
                    }
                    let mut reloaded_any = false;
                    for rel_path in &disk_changes.changed_files {
                        if let Some(buf) = this.buffers.get_mut(rel_path) {
                            if let Ok(disk_text) =
                                this.workspace_handler.read_file(&ws_id, rel_path)
                            {
                                let current_text = buf.editor_state.read(cx).value().to_string();
                                if disk_text != current_text {
                                    buf.suppress_next_change = true;
                                    buf.dirty = false;
                                    let ed = buf.editor_state.clone();
                                    let text_for_lsp = disk_text.clone();
                                    ed.update(cx, |state, cx| {
                                        state.set_value(disk_text, window, cx);
                                    });
                                    this.workspace_handler.lsp_change_document(
                                        &ws_id,
                                        rel_path,
                                        &text_for_lsp,
                                    );
                                    reloaded_any = true;
                                    changed = true;
                                }
                            }
                        }
                    }
                    if !disk_changes.changed_files.is_empty() || reloaded_any {
                        this.schedule_diff_refresh(cx);
                        if reloaded_any {
                            this.status_message = "Synced external agent changes".to_string();
                        }
                        changed = true;
                    }

                    if this.model.proctor_enabled {
                        let should_poll_proctor = this.proctor_tick_counter.is_multiple_of(14);
                        this.proctor_tick_counter = this.proctor_tick_counter.wrapping_add(1);
                        if should_poll_proctor {
                            let token = this
                                .session
                                .as_ref()
                                .map(|s| s.access_token.clone())
                                .unwrap_or_default();
                            let tick = this.workspace_handler.poll_proctor(&token, &ws_id);
                            if tick.enabled {
                                if this.proctor_status_label != tick.status_label {
                                    this.proctor_status_label = tick.status_label;
                                    changed = true;
                                }
                                if this.proctor_anomaly_count != tick.anomaly_count {
                                    this.proctor_anomaly_count = tick.anomaly_count;
                                    changed = true;
                                }
                                if this.live_proctor_snapshots.len() != tick.snapshots.len() {
                                    this.live_proctor_snapshots = tick.snapshots;
                                    changed = true;
                                }
                                if let Some(warn_msg) = tick.latest_warning {
                                    if this.dismissed_warning.as_ref() != Some(&warn_msg)
                                        && this.proctor_warning.as_ref() != Some(&warn_msg)
                                    {
                                        this.proctor_warning = Some(warn_msg);
                                        changed = true;
                                    }
                                }
                            }
                        }
                    }

                    if changed {
                        cx.notify();
                    }
                    true
                })
                .unwrap_or(false);
            if !keep_going {
                break;
            }
        }));
    }

    fn schedule_diff_refresh(&mut self, cx: &mut Context<Self>) {
        let workspace_id = self.model.workspace_id.clone();
        if workspace_id.is_empty() {
            return;
        }
        let handler = self.workspace_handler.clone();
        self._diff_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(350))
                .await;
            let diff_res = cx
                .background_executor()
                .spawn(async move { handler.refresh_diff(&workspace_id) })
                .await;
            if let Ok(patch) = diff_res {
                let _ = this.update(cx, |this, cx| {
                    this.model.unified_diff = patch.clone();
                    this.apply_patch_to_diff_state(&patch, cx);
                    cx.notify();
                });
            }
        }));
    }

    fn save_all_dirty_buffers(&mut self, cx: &mut Context<Self>) {
        if self.model.workspace_id.is_empty() {
            return;
        }
        let dirty_paths: Vec<(String, String)> = self
            .buffers
            .iter()
            .filter(|(_, buf)| buf.dirty)
            .map(|(path, buf)| (path.clone(), buf.editor_state.read(cx).value().to_string()))
            .collect();

        for (path, content) in dirty_paths {
            if self
                .workspace_handler
                .write_file(&self.model.workspace_id, &path, &content)
                .is_ok()
            {
                if let Some(buf) = self.buffers.get_mut(&path) {
                    buf.dirty = false;
                }
            }
        }
        if let Ok(patch) = self
            .workspace_handler
            .refresh_diff(&self.model.workspace_id)
        {
            self.model.unified_diff = patch.clone();
            self.apply_patch_to_diff_state(&patch, cx);
        }
    }

    fn close_tab(&mut self, rel_path: &str, cx: &mut Context<Self>) {
        let Some(pos) = self.open_tabs.iter().position(|p| p == rel_path) else {
            return;
        };
        if self.open_tabs.len() <= 1 {
            return;
        }
        self.open_tabs.remove(pos);
        if !self.model.workspace_id.is_empty() {
            self.workspace_handler
                .lsp_close_document(&self.model.workspace_id, rel_path);
        }
        if self.active_file == rel_path {
            let next_idx = pos.min(self.open_tabs.len() - 1);
            self.active_file = self.open_tabs[next_idx].clone();
            let active = self.active_file.clone();
            self.select_in_tree(&active, cx);
        }
        cx.notify();
    }

    fn select_in_tree(&self, rel_path: &str, cx: &mut Context<Self>) {
        let target_id: SharedString = rel_path.to_string().into();
        self.tree_state.update(cx, |tree, cx| {
            let item = TreeItem::new(target_id, "");
            tree.set_selected_item(Some(&item), cx);
        });
    }

    fn apply_patch_to_diff_state(&mut self, patch: &str, cx: &mut Context<Self>) {
        self.diff_stats = compute_diff_stats(patch);
        let parsed = if patch.trim().is_empty() {
            Vec::new()
        } else {
            DiffFile::parse(patch).unwrap_or_default()
        };
        self.has_diff_files = !parsed.is_empty();
        self.diff_state.update(cx, |state, cx| {
            state.set_files(parsed, cx);
        });
    }

    fn handle_run_public_tests(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.running_tests {
            return;
        }
        if self.model.workspace_id.is_empty() {
            self.status_message = "Open a problem before running tests".to_string();
            cx.notify();
            return;
        }

        self.save_all_dirty_buffers(cx);
        self.running_tests = true;
        self.show_console = true;
        self.status_message = "Running public tests...".to_string();
        cx.notify();

        let handler = self.workspace_handler.clone();
        let workspace_id = self.model.workspace_id.clone();

        self._test_task = Some(cx.spawn_in(window, async move |this, window| {
            let result = window
                .background_executor()
                .spawn(async move { handler.run_public_tests(&workspace_id) })
                .await;

            let _ = this.update_in(window, |this, _, cx| {
                this.running_tests = false;
                match result {
                    Ok(run) => {
                        this.status_message = if run.passed {
                            format!("Public tests passed in {} ms", run.duration_ms)
                        } else {
                            format!(
                                "Public tests failed (exit {:?}) in {} ms",
                                run.exit_code, run.duration_ms
                            )
                        };
                        this.last_test_run = Some(run);
                    }
                    Err(err) => {
                        this.status_message = format!("Failed launching tests: {err}");
                        this.last_test_run = Some(PublicTestRunResult {
                            passed: false,
                            exit_code: None,
                            output: err,
                            duration_ms: 0,
                        });
                    }
                }
                cx.notify();
            });
        }));
    }

    fn handle_finalize_scaffold(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.archiving || self.model.workspace_id.is_empty() {
            return;
        }
        self.archiving = true;
        self.status_message = "Locking starter snapshot & uploading to MinIO...".to_string();
        cx.notify();

        let handler = self.workspace_handler.clone();
        let ws_id = self.model.workspace_id.clone();
        let token = self
            .session
            .as_ref()
            .map(|s| s.access_token.clone())
            .unwrap_or_default();

        self._archive_task = Some(cx.spawn_in(window, async move |this, window| {
            let res = window
                .background_executor()
                .spawn(async move { handler.finalize_scaffold_and_archive(&token, &ws_id) })
                .await;

            let _ = this.update_in(window, |this, window, cx| {
                this.archiving = false;
                match res {
                    Ok(model) => {
                        this.load_model(model, window, cx);
                        this.left_tab = LeftRailTab::Files;
                        this.status_message =
                            "Starter repo locked & archived to MinIO — ready to solve".to_string();
                    }
                    Err(err) => {
                        this.status_message = format!("Failed finalizing scaffold: {err}");
                    }
                }
                cx.notify();
            });
        }));
    }

    fn handle_submit_solution(&mut self, cx: &mut Context<Self>) {
        if self.archiving || self.submitted || self.model.workspace_id.is_empty() {
            return;
        }
        self.save_all_dirty_buffers(cx);
        self.archiving = true;
        self.status_message = "Running tests & submitting solution...".to_string();
        cx.notify();

        let handler = self.workspace_handler.clone();
        let ws_id = self.model.workspace_id.clone();
        let existing_test_run = self.last_test_run.clone();
        let token = self
            .session
            .as_ref()
            .map(|s| s.access_token.clone())
            .unwrap_or_default();

        self._archive_task = Some(cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let test_run = match existing_test_run {
                        Some(run) => run,
                        None => handler.run_public_tests(&ws_id).unwrap_or_else(|err| {
                            PublicTestRunResult {
                                passed: false,
                                exit_code: None,
                                output: err,
                                duration_ms: 0,
                            }
                        }),
                    };
                    let mut report =
                        handler.save_solution_archive(&token, &ws_id, Some(test_run.passed))?;
                    report.test_duration_ms = test_run.duration_ms;
                    report.test_output = test_run.output.clone();
                    Ok::<(PublicTestRunResult, SubmissionReportDto), String>((test_run, report))
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                this.archiving = false;
                match res {
                    Ok((test_run, report)) => {
                        this.last_test_run = Some(test_run);
                        this.submitted = true;
                        this.status_message = report.archive_status_message.clone();
                        this.submission_report = Some(report);
                        this.show_report_modal = true;
                    }
                    Err(err) => {
                        this.status_message = format!("Failed submitting solution: {err}");
                    }
                }
                cx.notify();
            });
        }));
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let subtle_toggle_on = ButtonCustomVariant::new(cx)
            .color(colors::bg_hover())
            .foreground(colors::text_primary())
            .hover(colors::bg_hover())
            .active(colors::border_subtle());

        let secondary_btn = ButtonCustomVariant::new(cx)
            .color(colors::bg_elevated())
            .foreground(colors::text_primary())
            .hover(colors::bg_hover())
            .active(colors::border_subtle());

        div()
            .h_flex()
            .w_full()
            .h(layout::TOP_BAR_H)
            .px(space::S3)
            .gap(space::S3)
            .items_center()
            .justify_between()
            .overflow_hidden()
            .bg(colors::bg_chrome())
            .border_b_1()
            .border_color(colors::border_subtle())
            .child(
                // Left: Catalog back trigger + Co 27 tile + problem title
                div()
                    .h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(space::S2)
                    .items_center()
                    .overflow_hidden()
                    .child(
                        Button::new("back-catalog")
                            .xsmall()
                            .ghost()
                            .rounded(radius::SM)
                            .icon(IconName::ArrowLeft)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let cb = this.on_back_to_catalog.clone();
                                cx.defer(move |cx| (cb)(cx));
                            })),
                    )
                    .child(periodic_tile_mark())
                    .child(vertical_divider(14.))
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(type_scale::BODY)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(colors::text_primary())
                            .child(self.model.problem_title.clone()),
                    ),
            )
            .child(
                // Center: Scaffolding status or Monospace countdown timer with tabular numerals
                div()
                    .flex_shrink_0()
                    .px(space::S3)
                    .py(px(2.))
                    .rounded(radius::SM)
                    .bg(if self.model.scaffolding {
                        colors::accent_tint()
                    } else {
                        colors::bg_elevated()
                    })
                    .border_1()
                    .border_color(if self.model.scaffolding {
                        colors::accent()
                    } else {
                        colors::border_subtle()
                    })
                    .font_family(cx.theme().mono_font_family.clone())
                    .font_features(type_scale::tabular_nums())
                    .text_size(type_scale::CONTROL)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(colors::text_primary())
                    .child(if self.model.scaffolding {
                        "SCAFFOLDING".to_string()
                    } else {
                        self.model.time_remaining_label.clone()
                    }),
            )
            .child(
                // Right: Pane toggles + Sign Out + Run Tests + Submit
                div()
                    .h_flex()
                    .flex_1()
                    .min_w_0()
                    .justify_end()
                    .gap(space::S2)
                    .items_center()
                    .child(
                        div()
                            .h_flex()
                            .gap(px(2.))
                            .items_center()
                            .child({
                                let b = Button::new("toggle-explorer")
                                    .xsmall()
                                    .rounded(radius::SM)
                                    .icon(IconName::PanelLeft)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_explorer = !this.show_explorer;
                                        cx.notify();
                                    }));
                                if self.show_explorer {
                                    b.custom(subtle_toggle_on)
                                } else {
                                    b.ghost()
                                }
                            })
                            .child({
                                let b = Button::new("toggle-console")
                                    .xsmall()
                                    .rounded(radius::SM)
                                    .icon(IconName::PanelBottom)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_console = !this.show_console;
                                        cx.notify();
                                    }));
                                if self.show_console {
                                    b.custom(subtle_toggle_on)
                                } else {
                                    b.ghost()
                                }
                            })
                            .child({
                                let b = Button::new("toggle-inspector")
                                    .xsmall()
                                    .rounded(radius::SM)
                                    .icon(IconName::PanelRight)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_inspector = !this.show_inspector;
                                        cx.notify();
                                    }));
                                if self.show_inspector {
                                    b.custom(subtle_toggle_on)
                                } else {
                                    b.ghost()
                                }
                            }),
                    )
                    .child(vertical_divider(14.))
                    .child(
                        Button::new("sign-out")
                            .xsmall()
                            .ghost()
                            .rounded(radius::SM)
                            .label("Sign Out")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_session(None, cx);
                                let on_sign_out = this.on_sign_out.clone();
                                cx.defer(move |cx| {
                                    (on_sign_out)(cx);
                                });
                            })),
                    )
                    .when(self.model.scaffolding, |row| {
                        let resend_cmd = self.model.scaffold_trigger_command.clone();
                        row.when_some(resend_cmd, |row, cmd| {
                            row.child(
                                Button::new("resend-scaffold-prompt")
                                    .xsmall()
                                    .custom(secondary_btn)
                                    .rounded(radius::SM)
                                    .border_1()
                                    .border_color(colors::border_subtle())
                                    .disabled(self.archiving)
                                    .label("Re-send Prompt")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.terminal_view.read(cx).send_line(&cmd);
                                        this.status_message =
                                            "Re-sent scaffold prompt to AI Terminal".to_string();
                                        cx.notify();
                                    })),
                            )
                        })
                        .child(
                            Button::new("lock-starter")
                                .xsmall()
                                .primary()
                                .rounded(radius::SM)
                                .disabled(self.archiving)
                                .label(if self.archiving {
                                    "Archiving..."
                                } else {
                                    "Lock Starter & Start"
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.handle_finalize_scaffold(window, cx);
                                })),
                        )
                    })
                    .when(!self.model.scaffolding, |row| {
                        row.child(
                            Button::new("run-public-tests")
                                .xsmall()
                                .custom(secondary_btn)
                                .rounded(radius::SM)
                                .border_1()
                                .border_color(colors::border_subtle())
                                .disabled(self.running_tests || self.archiving)
                                .label(if self.running_tests {
                                    "Running..."
                                } else {
                                    "Run Tests"
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.handle_run_public_tests(window, cx);
                                })),
                        )
                        .when(!self.submitted, |r| {
                            r.child(
                                Button::new("submit-grading")
                                    .xsmall()
                                    .primary()
                                    .rounded(radius::SM)
                                    .disabled(self.archiving)
                                    .label(if self.archiving {
                                        "Submitting..."
                                    } else {
                                        "Submit"
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.handle_submit_solution(cx);
                                    })),
                            )
                        })
                        .when(self.submitted, |r| {
                            r.child(
                                Button::new("view-submission-report")
                                    .xsmall()
                                    .primary()
                                    .rounded(radius::SM)
                                    .label("View Report")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_report_modal = true;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("submitted-badge")
                                    .xsmall()
                                    .custom(secondary_btn)
                                    .rounded(radius::SM)
                                    .border_1()
                                    .border_color(colors::pass())
                                    .disabled(true)
                                    .label("Submitted"),
                            )
                        })
                    }),
            )
    }

    fn render_left_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let dirty_paths: HashSet<String> = self
            .buffers
            .iter()
            .filter(|(_, b)| b.dirty)
            .map(|(k, _)| k.clone())
            .collect();
        let view_entity = cx.entity().downgrade();
        let left_idx = match self.left_tab {
            LeftRailTab::Files => 0,
            LeftRailTab::Spec => 1,
        };

        div()
            .v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .rounded(radius::NONE)
            .bg(colors::bg_chrome())
            .child(
                div()
                    .h_flex()
                    .w_full()
                    .h(layout::PANEL_HEADER_H)
                    .px(space::S2)
                    .items_center()
                    .bg(colors::bg_chrome())
                    .border_b_1()
                    .border_color(colors::border_subtle())
                    .child(
                        TabBar::new("cobalt-left-tabs")
                            .small()
                            .underline()
                            .selected_index(left_idx)
                            .child(Tab::new().label("Files"))
                            .child(Tab::new().label("Spec"))
                            .on_click(cx.listener(|this, idx: &usize, _, cx| {
                                this.left_tab = if *idx == 0 {
                                    LeftRailTab::Files
                                } else {
                                    LeftRailTab::Spec
                                };
                                cx.notify();
                            })),
                    ),
            )
            .child(match self.left_tab {
                LeftRailTab::Files => div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .bg(colors::bg_chrome())
                    .child(
                        tree(
                            &self.tree_state,
                            move |ix, entry: &TreeEntry, selected, _window, _cx| {
                                let id_str = entry.item().id.to_string();
                                let is_folder = entry.is_folder();
                                let is_expanded = entry.is_expanded();
                                let is_dirty = dirty_paths.contains(&id_str);
                                let indent = px((entry.depth() as f32) * 14. + 8.);
                                let label = entry.item().label.clone();
                                let entity_handle = view_entity.clone();

                                let icon = if is_folder {
                                    if is_expanded {
                                        IconName::ChevronDown
                                    } else {
                                        IconName::ChevronRight
                                    }
                                } else {
                                    IconName::File
                                };

                                ListItem::new(ix)
                                    .pl(indent)
                                    .pr(space::S2)
                                    .py(space::S1)
                                    .selected(selected)
                                    .child(
                                        div()
                                            .h_flex()
                                            .w_full()
                                            .items_center()
                                            .justify_between()
                                            .gap(space::S1)
                                            .child(
                                                div()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap(space::S2)
                                                    .min_w_0()
                                                    .child(Icon::from(icon).size_3p5().text_color(
                                                        if is_folder {
                                                            colors::text_muted()
                                                        } else if selected {
                                                            colors::accent()
                                                        } else {
                                                            colors::text_secondary()
                                                        },
                                                    ))
                                                    .child(
                                                        div()
                                                            .text_size(type_scale::CONTROL)
                                                            .text_color(if selected {
                                                                colors::text_primary()
                                                            } else {
                                                                colors::text_secondary()
                                                            })
                                                            .child(label),
                                                    ),
                                            )
                                            .when(is_dirty, |row| {
                                                row.child(
                                                    div()
                                                        .size(px(6.))
                                                        .rounded_full()
                                                        .bg(colors::accent()),
                                                )
                                            }),
                                    )
                                    .on_click(move |_, window, cx| {
                                        if !is_folder {
                                            let target = id_str.clone();
                                            let _ = entity_handle.update(cx, |this, cx| {
                                                this.open_file(&target, window, cx);
                                            });
                                        }
                                    })
                            },
                        )
                        .size_full(),
                    )
                    .into_any_element(),
                LeftRailTab::Spec => div()
                    .flex_1()
                    .min_h_0()
                    .p(space::S3)
                    .bg(colors::bg_workspace())
                    .overflow_y_scrollbar()
                    .text_size(type_scale::BODY)
                    .child(TextView::markdown(
                        "problem-brief",
                        self.model.brief_markdown.clone(),
                    ))
                    .into_any_element(),
            })
    }

    fn render_center_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active_index = self
            .open_tabs
            .iter()
            .position(|p| p == &self.active_file)
            .unwrap_or(0);
        let can_close = self.open_tabs.len() > 1;
        let open_tabs = self.open_tabs.clone();
        let active_path = self.active_file.clone();
        let active_editor = self
            .buffers
            .get(&self.active_file)
            .map(|b| b.editor_state.clone());
        let active_dirty = self.buffers.get(&self.active_file).is_some_and(|b| b.dirty);
        let active_lang = tree_sitter_language_for_path(&self.active_file);
        let is_md = is_markdown_path(&active_path);
        let effective_mode = if self.center_mode == CenterMode::Preview && !is_md {
            CenterMode::Code
        } else {
            self.center_mode
        };

        let gutter_style = GutterStyle::default()
            .with_gap(px(14.))
            .with_line_number_color(colors::text_muted())
            .with_active_line_number_color(colors::text_secondary())
            .with_line_number_font_size(type_scale::CONTROL);

        let segmented_active = ButtonCustomVariant::new(cx)
            .color(colors::accent_tint())
            .foreground(colors::text_primary())
            .hover(colors::accent_tint())
            .active(colors::accent_tint());

        let diff_label = if self.diff_stats.files > 0 {
            format!(
                "Diff (+{} -{})",
                self.diff_stats.added, self.diff_stats.removed
            )
        } else {
            "Diff".to_string()
        };

        let diff_mode_label = match self.diff_mode {
            DiffMode::Split => "Unified",
            _ => "Split",
        };

        let primary_pane = div()
            .v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .rounded(radius::NONE)
            .bg(colors::bg_workspace())
            .child(
                // Single-row file tabs + Code/Diff switcher + action bar
                div()
                    .h_flex()
                    .w_full()
                    .h(layout::PANEL_HEADER_H)
                    .items_center()
                    .justify_between()
                    .bg(colors::bg_chrome())
                    .border_b_1()
                    .border_color(colors::border_subtle())
                    .child(
                        div().flex_1().min_w_0().overflow_hidden().child(
                            TabBar::new("cobalt-editor-tabs")
                                .small()
                                .underline()
                                .selected_index(active_index)
                                .children(open_tabs.iter().map(|path| {
                                    let file_name = path
                                        .rsplit(['/', '\\'])
                                        .next()
                                        .unwrap_or(path.as_str())
                                        .to_string();
                                    let is_dirty = self.buffers.get(path).is_some_and(|b| b.dirty);
                                    let label = if is_dirty {
                                        format!("{file_name} *")
                                    } else {
                                        file_name
                                    };
                                    let close_path = path.clone();
                                    let close_btn_id = format!("close-tab-{path}");
                                    Tab::new()
                                        .label(label)
                                        .prefix(
                                            div().pl(space::S2).flex().items_center().child(
                                                Icon::from(IconName::File)
                                                    .size_3p5()
                                                    .text_color(colors::text_muted()),
                                            ),
                                        )
                                        .when(can_close, |tab| {
                                            tab.suffix(
                                                Button::new(SharedString::from(close_btn_id))
                                                    .xsmall()
                                                    .ghost()
                                                    .icon(IconName::Close)
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            this.close_tab(&close_path, cx);
                                                        },
                                                    )),
                                            )
                                        })
                                }))
                                .on_click(cx.listener(move |this, index: &usize, window, cx| {
                                    if let Some(path) = this.open_tabs.get(*index).cloned() {
                                        this.open_file(&path, window, cx);
                                    }
                                })),
                        ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_shrink_0()
                            .gap(space::S1)
                            .px(space::S2)
                            .items_center()
                            .child({
                                let b = Button::new("center-mode-code")
                                    .xsmall()
                                    .rounded(radius::SM)
                                    .label("Code")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.center_mode = CenterMode::Code;
                                        cx.notify();
                                    }));
                                if effective_mode == CenterMode::Code {
                                    b.custom(segmented_active)
                                } else {
                                    b.ghost()
                                }
                            })
                            .when(is_md, |bar| {
                                bar.child({
                                    let b = Button::new("center-mode-preview")
                                        .xsmall()
                                        .rounded(radius::SM)
                                        .label("Preview")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.center_mode = CenterMode::Preview;
                                            cx.notify();
                                        }));
                                    if effective_mode == CenterMode::Preview {
                                        b.custom(segmented_active)
                                    } else {
                                        b.ghost()
                                    }
                                })
                            })
                            .child({
                                let b = Button::new("center-mode-diff")
                                    .xsmall()
                                    .rounded(radius::SM)
                                    .font_features(type_scale::tabular_nums())
                                    .label(diff_label)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.center_mode = CenterMode::Diff;
                                        if !this.model.workspace_id.is_empty() {
                                            if let Ok(patch) = this
                                                .workspace_handler
                                                .refresh_diff(&this.model.workspace_id)
                                            {
                                                this.model.unified_diff = patch.clone();
                                                this.apply_patch_to_diff_state(&patch, cx);
                                            }
                                        }
                                        cx.notify();
                                    }));
                                if effective_mode == CenterMode::Diff {
                                    b.custom(segmented_active)
                                } else {
                                    b.ghost()
                                }
                            })
                            .child(vertical_divider(12.))
                            .when(effective_mode != CenterMode::Diff, |bar| {
                                bar.when(effective_mode == CenterMode::Code, |bar| {
                                    bar.when_some(active_editor.clone(), |bar, ed| {
                                        let fold_ed = ed.clone();
                                        let unfold_ed = ed;
                                        bar.child(
                                            Button::new("fold-all")
                                                .xsmall()
                                                .ghost()
                                                .rounded(radius::SM)
                                                .label("Fold")
                                                .on_click(cx.listener(move |_, _, _, cx| {
                                                    fold_ed.update(cx, |s, cx| s.fold_all(cx));
                                                })),
                                        )
                                        .child(
                                            Button::new("unfold-all")
                                                .xsmall()
                                                .ghost()
                                                .rounded(radius::SM)
                                                .label("Unfold")
                                                .on_click(cx.listener(move |_, _, _, cx| {
                                                    unfold_ed.update(cx, |s, cx| s.unfold_all(cx));
                                                })),
                                        )
                                    })
                                })
                                .child(
                                    Button::new("save-active-file")
                                        .xsmall()
                                        .ghost()
                                        .rounded(radius::SM)
                                        .disabled(!active_dirty)
                                        .label(if active_dirty { "Save*" } else { "Saved" })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.save_all_dirty_buffers(cx);
                                            cx.notify();
                                        })),
                                )
                            })
                            .when(effective_mode == CenterMode::Diff, |bar| {
                                bar.child(
                                    Button::new("diff-mode-toggle")
                                        .xsmall()
                                        .ghost()
                                        .rounded(radius::SM)
                                        .label(diff_mode_label)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let next = match this.diff_mode {
                                                DiffMode::Split => DiffMode::Unified,
                                                _ => DiffMode::Split,
                                            };
                                            this.diff_mode = next;
                                            this.diff_state.update(cx, |state, cx| {
                                                state.set_mode(next, cx);
                                            });
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("refresh-diff-btn")
                                        .xsmall()
                                        .ghost()
                                        .rounded(radius::SM)
                                        .icon(IconName::RefreshCw)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if !this.model.workspace_id.is_empty() {
                                                if let Ok(patch) = this
                                                    .workspace_handler
                                                    .refresh_diff(&this.model.workspace_id)
                                                {
                                                    this.model.unified_diff = patch.clone();
                                                    this.apply_patch_to_diff_state(&patch, cx);
                                                    cx.notify();
                                                }
                                            }
                                        })),
                                )
                            }),
                    ),
            )
            .when(
                effective_mode != CenterMode::Diff && !active_path.is_empty(),
                |col| {
                    let segments: Vec<String> = active_path
                        .split(['/', '\\'])
                        .map(ToString::to_string)
                        .collect();
                    let lang_meta = if effective_mode == CenterMode::Preview {
                        "markdown · preview"
                    } else {
                        active_lang
                    };
                    col.child(
                        div()
                            .h_flex()
                            .w_full()
                            .h(layout::BREADCRUMB_H)
                            .px(space::S3)
                            .justify_between()
                            .items_center()
                            .bg(colors::bg_workspace())
                            .border_b_1()
                            .border_color(colors::border_subtle())
                            .child(
                                Breadcrumb::new()
                                    .children(segments.into_iter().map(BreadcrumbItem::new)),
                            )
                            .child(
                                div()
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .text_size(type_scale::META)
                                    .text_color(colors::text_muted())
                                    .child(lang_meta),
                            ),
                    )
                },
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .bg(colors::bg_workspace())
                    .child(match effective_mode {
                        CenterMode::Code => match active_editor {
                            Some(editor_state) => Editor::new(&editor_state)
                                .h(relative(1.))
                                .bordered(false)
                                .gutter_style(gutter_style)
                                .into_any_element(),
                            None => div()
                                .size_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(type_scale::BODY)
                                .text_color(colors::text_muted())
                                .child("Select a file from the left rail to start editing.")
                                .into_any_element(),
                        },
                        CenterMode::Preview => {
                            let markdown_body = active_editor
                                .as_ref()
                                .map(|ed| ed.read(cx).value().to_string())
                                .unwrap_or_default();
                            let preview_id =
                                SharedString::from(format!("md-preview-{active_path}"));
                            div()
                                .size_full()
                                .overflow_y_scrollbar()
                                .bg(colors::bg_workspace())
                                .child(
                                    div()
                                        .w_full()
                                        .max_w(px(800.))
                                        .p(space::S5)
                                        .text_size(type_scale::BODY)
                                        .child(TextView::markdown(preview_id, markdown_body)),
                                )
                                .into_any_element()
                        }
                        CenterMode::Diff => {
                            if self.has_diff_files {
                                Diff::new(&self.diff_state)
                                    .size_full()
                                    .change_indicator(DiffChangeIndicator::Bars)
                                    .hover_highlight(DiffHoverHighlight::Line)
                                    .into_any_element()
                            } else {
                                div()
                                    .size_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(type_scale::BODY)
                                    .text_color(colors::text_muted())
                                    .child("Working tree matches base commit.")
                                    .into_any_element()
                            }
                        }
                    }),
            );

        if !self.show_console {
            return primary_pane.into_any_element();
        }

        v_resizable("cobalt-center-vertical")
            .child(resizable_panel().child(primary_pane))
            .child(
                resizable_panel()
                    .size(layout::CONSOLE_HEIGHT)
                    .size_range(layout::CONSOLE_MIN..layout::CONSOLE_MAX)
                    .child(self.render_console_panel(cx)),
            )
            .into_any_element()
    }

    fn render_console_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (status_text, status_color, body_text) = match &self.last_test_run {
            _ if self.running_tests => (
                "RUNNING".to_string(),
                colors::accent(),
                "Executing public test suite...".to_string(),
            ),
            Some(run) if run.passed => (
                format!("PASS · {} ms", run.duration_ms),
                colors::pass(),
                run.output.clone(),
            ),
            Some(run) => (
                format!("FAIL (exit {:?}) · {} ms", run.exit_code, run.duration_ms),
                colors::error(),
                run.output.clone(),
            ),
            None => (
                "IDLE".to_string(),
                colors::text_muted(),
                "Run `Run Tests` to execute local public verification tests.".to_string(),
            ),
        };

        div()
            .v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .rounded(radius::NONE)
            .bg(colors::bg_workspace())
            .child(
                div()
                    .h_flex()
                    .w_full()
                    .h(layout::PANEL_HEADER_H)
                    .px(space::S3)
                    .justify_between()
                    .items_center()
                    .bg(colors::bg_chrome())
                    .border_b_1()
                    .border_color(colors::border_subtle())
                    .child(
                        div()
                            .h_flex()
                            .gap(space::S2)
                            .items_center()
                            .child(
                                div()
                                    .text_size(type_scale::CONTROL)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(colors::text_secondary())
                                    .child("Test Output"),
                            )
                            .child(vertical_divider(12.))
                            .child(
                                div()
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .font_features(type_scale::tabular_nums())
                                    .text_size(type_scale::META)
                                    .text_color(status_color)
                                    .child(status_text),
                            ),
                    )
                    .child(
                        Button::new("rerun-tests-console")
                            .xsmall()
                            .ghost()
                            .rounded(radius::SM)
                            .icon(IconName::RefreshCw)
                            .disabled(self.running_tests)
                            .label("Run")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.handle_run_public_tests(window, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .p(space::S3)
                    .overflow_y_scrollbar()
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_size(type_scale::CODE)
                    .text_color(colors::text_primary())
                    .child(body_text),
            )
    }

    fn render_right_agent_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .rounded(radius::NONE)
            .bg(colors::bg_workspace())
            .child(
                div()
                    .h_flex()
                    .w_full()
                    .h(layout::PANEL_HEADER_H)
                    .px(space::S3)
                    .justify_between()
                    .items_center()
                    .bg(colors::bg_chrome())
                    .border_b_1()
                    .border_color(colors::border_subtle())
                    .child(
                        div()
                            .text_size(type_scale::CONTROL)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(colors::text_primary())
                            .child("AI Terminal"),
                    )
                    .child(
                        div()
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_size(type_scale::META)
                            .text_color(colors::text_muted())
                            .child("PTY"),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .child(self.terminal_view.clone()),
            )
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (cursor_label, diag_counts) = match self.buffers.get(&self.active_file) {
            Some(buf) => {
                let pos = buf.editor_state.read(cx).cursor_position();
                let mut errors = 0usize;
                let mut warnings = 0usize;
                for d in &buf.last_diags {
                    match d.severity {
                        Some(lsp_types::DiagnosticSeverity::ERROR) => errors += 1,
                        Some(lsp_types::DiagnosticSeverity::WARNING) => warnings += 1,
                        _ => {}
                    }
                }
                (
                    format!("Ln {}, Col {}", pos.line + 1, pos.character + 1),
                    (errors, warnings),
                )
            }
            None => ("Ln 1, Col 1".to_string(), (0, 0)),
        };

        let (agent_label, agent_running, agent_err) = self.terminal_view.read(cx).status_summary();
        let agent_dot = if agent_err {
            colors::error()
        } else if agent_running {
            colors::pass()
        } else {
            colors::text_muted()
        };

        let lsp_color = if self.lsp_status.ready {
            colors::pass()
        } else if self.lsp_status.hint.is_some() {
            colors::warning()
        } else {
            colors::text_muted()
        };

        let diag_label = format!("{}E {}W", diag_counts.0, diag_counts.1);
        let diff_added_label = format!("+{}", self.diff_stats.added);
        let diff_removed_label = format!("-{}", self.diff_stats.removed);

        div()
            .h_flex()
            .w_full()
            .h(layout::STATUS_BAR_H)
            .px(space::S3)
            .gap(space::S3)
            .justify_between()
            .items_center()
            .overflow_hidden()
            .bg(colors::bg_chrome())
            .border_t_1()
            .border_color(colors::border_subtle())
            .font_family(cx.theme().mono_font_family.clone())
            .font_features(type_scale::tabular_nums())
            .text_size(type_scale::META)
            .text_color(colors::text_muted())
            .child(
                div()
                    .h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(space::S2)
                    .items_center()
                    .overflow_hidden()
                    .child(
                        div()
                            .h_flex()
                            .flex_shrink_0()
                            .gap(px(6.))
                            .items_center()
                            .child(div().size(px(6.)).rounded_full().bg(agent_dot))
                            .child(
                                div()
                                    .text_color(colors::text_secondary())
                                    .child(agent_label),
                            ),
                    )
                    .child(vertical_divider(11.))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(lsp_color)
                            .child(self.lsp_status.label.clone()),
                    )
                    .child(vertical_divider(11.))
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(self.status_message.clone()),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .flex_shrink_0()
                    .gap(space::S3)
                    .items_center()
                    .child(
                        div()
                            .text_color(if diag_counts.0 > 0 {
                                colors::error()
                            } else if diag_counts.1 > 0 {
                                colors::warning()
                            } else {
                                colors::text_muted()
                            })
                            .child(diag_label),
                    )
                    .child(
                        div()
                            .text_color(colors::text_secondary())
                            .child(cursor_label),
                    )
                    .child(vertical_divider(11.))
                    .child(
                        div()
                            .h_flex()
                            .gap(px(6.))
                            .items_center()
                            .child(div().size(px(6.)).rounded_full().bg(colors::pass()))
                            .child(self.model.provenance_summary.clone()),
                    )
                    .when(self.model.proctor_enabled, |row| {
                        let label = if self.proctor_status_label.is_empty() {
                            "Proctor: active".to_string()
                        } else {
                            self.proctor_status_label.clone()
                        };
                        let dot_color = if self.proctor_anomaly_count > 0 {
                            colors::warning()
                        } else {
                            colors::pass()
                        };
                        row.child(vertical_divider(11.)).child(
                            div()
                                .id("proctor-status-trigger")
                                .h_flex()
                                .gap(px(6.))
                                .items_center()
                                .cursor_pointer()
                                .hover(|s| s.text_color(colors::text_primary()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_report_modal = true;
                                    cx.notify();
                                }))
                                .child(div().size(px(6.)).rounded_full().bg(dot_color))
                                .child(label),
                        )
                    })
                    .child(vertical_divider(11.))
                    .child(
                        div()
                            .h_flex()
                            .gap(space::S1)
                            .items_center()
                            .child(
                                div()
                                    .text_color(if self.diff_stats.added > 0 {
                                        colors::pass()
                                    } else {
                                        colors::text_muted()
                                    })
                                    .child(diff_added_label),
                            )
                            .child(
                                div()
                                    .text_color(if self.diff_stats.removed > 0 {
                                        colors::error()
                                    } else {
                                        colors::text_muted()
                                    })
                                    .child(diff_removed_label),
                            ),
                    ),
            )
    }
}

impl Render for WorkspaceView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut split = h_resizable("cobalt-main-split");

        if self.show_explorer {
            split = split.child(
                resizable_panel()
                    .size(layout::LEFT_RAIL_WIDTH)
                    .size_range(layout::LEFT_RAIL_MIN..layout::LEFT_RAIL_MAX)
                    .child(self.render_left_rail(cx)),
            );
        }

        split = split.child(resizable_panel().child(self.render_center_pane(cx)));

        if self.show_inspector {
            split = split.child(
                resizable_panel()
                    .size(layout::RIGHT_PANE_WIDTH)
                    .size_range(layout::RIGHT_PANE_MIN..layout::RIGHT_PANE_MAX)
                    .child(self.render_right_agent_pane(cx)),
            );
        }

        let warning_banner = self.proctor_warning.as_ref().map(|msg| {
            let msg_copy = msg.clone();
            div()
                .h_flex()
                .w_full()
                .px(space::S3)
                .py(space::S1)
                .justify_between()
                .items_center()
                .gap(space::S2)
                .bg(colors::bg_elevated())
                .border_b_1()
                .border_color(colors::warning())
                .child(
                    div()
                        .h_flex()
                        .gap(space::S2)
                        .items_center()
                        .child(div().size(px(6.)).rounded_full().bg(colors::warning()))
                        .child(
                            div()
                                .text_size(type_scale::CONTROL)
                                .text_color(colors::warning())
                                .child(format!("Proctor Warning: {msg_copy}")),
                        ),
                )
                .child(
                    Button::new("dismiss-proctor-warning")
                        .xsmall()
                        .ghost()
                        .rounded(radius::SM)
                        .label("Dismiss")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.dismissed_warning = this.proctor_warning.take();
                            cx.notify();
                        })),
                )
        });

        div()
            .v_flex()
            .relative()
            .size_full()
            .bg(colors::bg_chrome())
            .text_color(colors::text_primary())
            .child(self.render_header(cx))
            .when_some(warning_banner, |root, banner| root.child(banner))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .child(split),
            )
            .child(self.render_status_bar(cx))
            .when_some(self.render_report_modal(cx), |root, modal| {
                root.child(modal)
            })
    }
}

impl WorkspaceView {
    fn render_report_modal(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.show_report_modal {
            return None;
        }

        let snapshots = self
            .submission_report
            .as_ref()
            .map(|r| r.proctor_snapshots.clone())
            .unwrap_or_else(|| self.live_proctor_snapshots.clone());
        let anomalies = self
            .submission_report
            .as_ref()
            .map(|r| r.proctor_anomalies.clone())
            .unwrap_or_default();

        let secondary_btn = ButtonCustomVariant::new(cx)
            .color(colors::bg_workspace())
            .foreground(colors::text_primary())
            .hover(colors::bg_hover())
            .active(colors::border_subtle());

        Some(
            div()
                .id("submission-report-backdrop")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(0x000000B8))
                .p(space::S5)
                .child(
                    div()
                        .v_flex()
                        .w_full()
                        .max_w(px(780.))
                        .max_h(px(660.))
                        .p(space::S5)
                        .gap(space::S3)
                        .rounded(radius::MD)
                        .bg(colors::bg_elevated())
                        .border_1()
                        .border_color(colors::border_focus())
                        .child(
                            div()
                                .h_flex()
                                .justify_between()
                                .items_center()
                                .child(
                                    div()
                                        .text_size(type_scale::SECTION_HEADER)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(colors::text_primary())
                                        .child(if self.submission_report.is_some() {
                                            "Submission Score & Proctor Report"
                                        } else {
                                            "Live Proctor Snapshots & Integrity"
                                        }),
                                )
                                .child(
                                    Button::new("close-report-modal")
                                        .xsmall()
                                        .custom(secondary_btn)
                                        .rounded(radius::SM)
                                        .border_1()
                                        .border_color(colors::border_subtle())
                                        .label("Close")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.show_report_modal = false;
                                            cx.notify();
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .v_flex()
                                .flex_1()
                                .min_h_0()
                                .gap(space::S3)
                                .overflow_y_scrollbar()
                                .when_some(self.submission_report.as_ref(), |body, report| {
                                    let pass_color = if report.tests_passed {
                                        colors::pass()
                                    } else {
                                        colors::error()
                                    };
                                    body.child(
                                        div()
                                            .h_flex()
                                            .w_full()
                                            .gap(space::S2)
                                            .child(score_card("TOTAL", format!("{:.0}/100", report.total_score), colors::accent(), cx))
                                            .child(score_card("CORRECTNESS", format!("{:.0}/100", report.correctness_score), pass_color, cx))
                                            .child(score_card("PROCESS", format!("{:.0}/100", report.process_score), colors::text_primary(), cx))
                                            .child(score_card("INTEGRITY", format!("{:.0}/100", report.integrity_score), colors::text_primary(), cx)),
                                    )
                                    .child(
                                        div()
                                            .h_flex()
                                            .justify_between()
                                            .items_center()
                                            .p(space::S3)
                                            .rounded(radius::SM)
                                            .bg(colors::bg_workspace())
                                            .border_1()
                                            .border_color(colors::border_subtle())
                                            .child(
                                                div()
                                                    .h_flex()
                                                    .gap(space::S2)
                                                    .items_center()
                                                    .child(div().size(px(8.)).rounded_full().bg(pass_color))
                                                    .child(
                                                        div()
                                                            .text_size(type_scale::BODY)
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pass_color)
                                                            .child(if report.tests_passed {
                                                                format!("Public Tests Passed ({} ms)", report.test_duration_ms)
                                                            } else {
                                                                format!("Public Tests Failed ({} ms)", report.test_duration_ms)
                                                            }),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .font_family(cx.theme().mono_font_family.clone())
                                                    .text_size(type_scale::META)
                                                    .text_color(colors::text_muted())
                                                    .child(report.archive_status_message.clone()),
                                            ),
                                    )
                                })
                                .when(!anomalies.is_empty(), |body| {
                                    body.child(
                                        div()
                                            .v_flex()
                                            .p(space::S3)
                                            .gap(space::S1)
                                            .rounded(radius::SM)
                                            .bg(colors::bg_workspace())
                                            .border_1()
                                            .border_color(colors::warning())
                                            .child(
                                                div()
                                                    .font_family(cx.theme().mono_font_family.clone())
                                                    .text_size(type_scale::META)
                                                    .text_color(colors::warning())
                                                    .child(format!("PROCTOR ANOMALIES ({})", anomalies.len())),
                                            )
                                            .children(anomalies.iter().map(|msg| {
                                                div()
                                                    .text_size(type_scale::CONTROL)
                                                    .text_color(colors::text_secondary())
                                                    .child(format!("• {msg}"))
                                            })),
                                    )
                                })
                                .child(
                                    div()
                                        .v_flex()
                                        .gap(space::S2)
                                        .child(
                                            div()
                                                .font_family(cx.theme().mono_font_family.clone())
                                                .text_size(type_scale::META)
                                                .text_color(colors::text_muted())
                                                .child(format!("CAPTURED SCREEN SNAPSHOTS ({})", snapshots.len())),
                                        )
                                        .when(snapshots.is_empty(), |box_el| {
                                            box_el.child(
                                                div()
                                                    .p(space::S3)
                                                    .rounded(radius::SM)
                                                    .bg(colors::bg_workspace())
                                                    .border_1()
                                                    .border_color(colors::border_subtle())
                                                    .text_size(type_scale::CONTROL)
                                                    .text_color(colors::text_secondary())
                                                    .child(if self.model.proctor_enabled {
                                                        "No snapshots captured yet. On macOS, ensure Screen Recording permission is enabled for the host app/terminal in System Settings -> Privacy & Security -> Screen Recording."
                                                    } else {
                                                        "Proctoring was not enabled for this session."
                                                    }),
                                            )
                                        })
                                        .when(!snapshots.is_empty(), |box_el| {
                                            box_el.child(
                                                div()
                                                    .h_flex()
                                                    .w_full()
                                                    .flex_wrap()
                                                    .gap(space::S2)
                                                    .children(snapshots.iter().map(|snap| {
                                                        div()
                                                            .v_flex()
                                                            .w(px(230.))
                                                            .p(space::S2)
                                                            .gap(space::S1)
                                                            .rounded(radius::SM)
                                                            .bg(colors::bg_workspace())
                                                            .border_1()
                                                            .border_color(colors::border_subtle())
                                                            .child(
                                                                img(snap.local_path.clone())
                                                                    .w(px(214.))
                                                                    .h(px(120.))
                                                                    .rounded(radius::SM),
                                                            )
                                                            .child(
                                                                div()
                                                                    .font_family(cx.theme().mono_font_family.clone())
                                                                    .text_size(type_scale::META)
                                                                    .text_color(colors::text_primary())
                                                                    .child(format!(
                                                                        "[{}] {}",
                                                                        if snap.source.eq_ignore_ascii_case("camera") {
                                                                            "Camera"
                                                                        } else {
                                                                            "Screen"
                                                                        },
                                                                        snap.captured_at
                                                                    )),
                                                            )
                                                            .child(
                                                                div()
                                                                    .font_family(cx.theme().mono_font_family.clone())
                                                                    .text_size(type_scale::META)
                                                                    .text_color(colors::text_muted())
                                                                    .child(format!(
                                                                        "{} · {} disp",
                                                                        snap.active_app, snap.display_count
                                                                    )),
                                                            )
                                                    })),
                                            )
                                        }),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }
}

fn score_card(label: &'static str, value: String, value_color: Hsla, cx: &App) -> Div {
    div()
        .v_flex()
        .flex_1()
        .p(space::S3)
        .gap(px(2.))
        .rounded(radius::SM)
        .bg(colors::bg_workspace())
        .border_1()
        .border_color(colors::border_subtle())
        .child(
            div()
                .font_family(cx.theme().mono_font_family.clone())
                .text_size(type_scale::META)
                .text_color(colors::text_muted())
                .child(label),
        )
        .child(
            div()
                .font_family(cx.theme().mono_font_family.clone())
                .font_features(type_scale::tabular_nums())
                .text_size(type_scale::SECTION_HEADER)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(value_color)
                .child(value),
        )
}

fn compute_diff_stats(patch: &str) -> DiffStats {
    let mut files = 0usize;
    let mut added = 0usize;
    let mut removed = 0usize;
    for line in patch.lines() {
        if line.starts_with("+++ ") {
            files += 1;
        } else if line.starts_with('+') && !line.starts_with("+++") {
            added += 1;
        } else if line.starts_with('-') && !line.starts_with("---") {
            removed += 1;
        }
    }
    DiffStats {
        files,
        added,
        removed,
    }
}

fn is_markdown_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".md") || lower.ends_with(".markdown") || lower.ends_with(".mdx")
}

fn tree_sitter_language_for_path(path: &str) -> &'static str {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".rs") {
        "rust"
    } else if lower.ends_with(".py") || lower.ends_with(".pyi") {
        "python"
    } else if lower.ends_with(".go") {
        "go"
    } else if lower.ends_with(".tsx") {
        "tsx"
    } else if lower.ends_with(".ts") {
        "typescript"
    } else if lower.ends_with(".js")
        || lower.ends_with(".mjs")
        || lower.ends_with(".cjs")
        || lower.ends_with(".jsx")
    {
        "javascript"
    } else if lower.ends_with(".c") || lower.ends_with(".h") {
        "c"
    } else if lower.ends_with(".cpp")
        || lower.ends_with(".cc")
        || lower.ends_with(".cxx")
        || lower.ends_with(".hpp")
        || lower.ends_with(".hh")
        || lower.ends_with(".hxx")
    {
        "cpp"
    } else if lower.ends_with(".java") {
        "java"
    } else if lower.ends_with(".cs") {
        "csharp"
    } else if lower.ends_with(".kt") || lower.ends_with(".kts") {
        "kotlin"
    } else if lower.ends_with(".swift") {
        "swift"
    } else if lower.ends_with(".rb") {
        "ruby"
    } else if lower.ends_with(".php") {
        "php"
    } else if lower.ends_with(".sql") {
        "sql"
    } else if lower.ends_with(".yaml") || lower.ends_with(".yml") {
        "yaml"
    } else if lower.ends_with(".sh") || lower.ends_with(".bash") {
        "bash"
    } else if lower.ends_with(".toml") {
        "toml"
    } else if lower.ends_with(".json") {
        "json"
    } else if lower.ends_with(".md") || lower.ends_with(".mdx") {
        "markdown"
    } else if lower.ends_with(".diff") || lower.ends_with(".patch") {
        "diff"
    } else {
        "text"
    }
}

fn tab_size_for_path(path: &str) -> TabSize {
    let lower = path.to_ascii_lowercase();
    let spaces = if lower.ends_with(".rs")
        || lower.ends_with(".py")
        || lower.ends_with(".go")
        || lower.ends_with(".java")
        || lower.ends_with(".cpp")
        || lower.ends_with(".c")
        || lower.ends_with(".cs")
    {
        4
    } else {
        2
    };
    TabSize {
        tab_size: spaces,
        hard_tabs: lower.ends_with(".go"),
    }
}

#[derive(Default)]
struct TreeFolderNode {
    folders: BTreeMap<String, TreeFolderNode>,
    files: BTreeMap<String, String>,
}

fn build_file_tree(paths: &[String]) -> Vec<TreeItem> {
    let mut root = TreeFolderNode::default();
    for path in paths {
        let parts: Vec<&str> = path.split(['/', '\\']).filter(|s| !s.is_empty()).collect();
        if parts.is_empty() {
            continue;
        }
        insert_tree_path(&mut root, &parts, path);
    }
    tree_nodes_to_items(&root, "")
}

fn insert_tree_path(node: &mut TreeFolderNode, parts: &[&str], full_path: &str) {
    if parts.len() == 1 {
        node.files
            .insert(parts[0].to_string(), full_path.to_string());
        return;
    }
    let dir_name = parts[0].to_string();
    let child = node.folders.entry(dir_name).or_default();
    insert_tree_path(child, &parts[1..], full_path);
}

fn tree_nodes_to_items(node: &TreeFolderNode, prefix: &str) -> Vec<TreeItem> {
    let mut items = Vec::with_capacity(node.folders.len() + node.files.len());
    for (name, child_node) in &node.folders {
        let folder_id = if prefix.is_empty() {
            format!("dir:{name}")
        } else {
            format!("{prefix}/{name}")
        };
        let children = tree_nodes_to_items(child_node, &folder_id);
        let auto_expand = name == "src" || name == "tests" || name == "public";
        items.push(
            TreeItem::new(folder_id, name.clone())
                .expanded(auto_expand)
                .children(children),
        );
    }
    for (name, full_path) in &node.files {
        items.push(TreeItem::new(full_path.clone(), name.clone()));
    }
    items
}

#[cfg(test)]
mod tests {
    use super::{
        build_file_tree, compute_diff_stats, is_markdown_path, tab_size_for_path,
        tree_sitter_language_for_path,
    };

    #[test]
    fn maps_file_extensions_to_tree_sitter_languages_and_tab_sizes() {
        assert!(is_markdown_path("README.md"));
        assert!(is_markdown_path("PROBLEM.md"));
        assert!(is_markdown_path("docs/guide.MARKDOWN"));
        assert!(is_markdown_path("notes.mdx"));
        assert!(!is_markdown_path("src/ledger.rs"));

        assert_eq!(tree_sitter_language_for_path("src/ledger.rs"), "rust");
        assert_eq!(tree_sitter_language_for_path("src/processor.py"), "python");
        assert_eq!(tree_sitter_language_for_path("src/compactor.go"), "go");
        assert_eq!(
            tree_sitter_language_for_path("src/limiter.ts"),
            "typescript"
        );
        assert_eq!(tree_sitter_language_for_path("PROBLEM.md"), "markdown");
        assert_eq!(tree_sitter_language_for_path("cobalt.problem.toml"), "toml");

        assert_eq!(tab_size_for_path("src/ledger.rs").tab_size, 4);
        assert!(!tab_size_for_path("src/ledger.rs").hard_tabs);
        assert!(tab_size_for_path("src/compactor.go").hard_tabs);
        assert_eq!(tab_size_for_path("src/limiter.ts").tab_size, 2);
    }

    #[test]
    fn builds_hierarchical_folder_first_tree_and_expands_src() {
        let items = build_file_tree(&[
            "PROBLEM.md".to_string(),
            "Cargo.toml".to_string(),
            "src/ledger.rs".to_string(),
            "tests/public_tests.rs".to_string(),
        ]);

        assert_eq!(items.len(), 4);
        assert_eq!(items[0].label, "src");
        assert!(items[0].is_folder());
        assert!(items[0].is_expanded());
        assert_eq!(items[0].children[0].id, "src/ledger.rs");
        assert_eq!(items[1].label, "tests");
        assert_eq!(items[2].label, "Cargo.toml");
        assert_eq!(items[3].label, "PROBLEM.md");
    }

    #[test]
    fn computes_diff_stats_from_unified_patch() {
        let patch = "\
--- a/src/clock.rs
+++ b/src/clock.rs
@@ -10,2 +10,3 @@
+    let x = 1;
+    let y = 2;
-    let old = 0;
";
        let stats = compute_diff_stats(patch);
        assert_eq!(stats.files, 1);
        assert_eq!(stats.added, 2);
        assert_eq!(stats.removed, 1);
    }
}
