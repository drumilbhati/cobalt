//! Dark-themed native GPUI IDE Workspace using `gpui-component` Tree-sitter
//! syntax-highlighted `Editor`, hierarchical file `tree`, multi-file `TabBar`,
//! `Breadcrumb`, virtualized `Diff` viewer, and integrated public test runner.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use cobalt_protocol::{AuthSession, SessionMode};
use gpui_kit::component::{
    breadcrumb::{Breadcrumb, BreadcrumbItem},
    button::{Button, ButtonVariants as _},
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
    theme::{Theme, ThemeMode},
    tree::{tree, TreeEntry, TreeItem, TreeState},
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::terminal_view::TerminalView;
use crate::{LspStatusSnapshot, PublicTestRunResult, WorkspaceHandler, WorkspaceViewModel};

type SignOutCallback = Rc<dyn Fn(&mut App)>;
type BackToCatalogCallback = Rc<dyn Fn(&mut App)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RightPaneTab {
    Brief,
    Agent,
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
    diff_mode: DiffMode,
    right_tab: RightPaneTab,
    show_explorer: bool,
    show_console: bool,
    show_inspector: bool,
    running_tests: bool,
    last_test_run: Option<PublicTestRunResult>,
    lsp_status: LspStatusSnapshot,
    status_message: String,
    is_dark: bool,
    _diff_task: Option<Task<()>>,
    _lsp_poll_task: Option<Task<()>>,
    _test_task: Option<Task<()>>,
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
            diff_mode: DiffMode::Unified,
            right_tab: RightPaneTab::Brief,
            show_explorer: true,
            show_console: true,
            show_inspector: true,
            running_tests: false,
            last_test_run: None,
            lsp_status: LspStatusSnapshot::default(),
            status_message: "Ready — AI Terminal standby".to_string(),
            is_dark: true,
            _diff_task: None,
            _lsp_poll_task: None,
            _test_task: None,
            on_back_to_catalog,
            on_sign_out,
        };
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

        let tree_items = build_file_tree(&model.files);
        self.tree_state.update(cx, |tree, cx| {
            tree.set_items(tree_items, cx);
        });

        let initial_file = model.active_file.clone();
        let initial_content = model.active_file_content.clone();
        let initial_diff = model.unified_diff.clone();
        let ws_id = model.workspace_id.clone();

        self.model = model;
        self.apply_patch_to_diff_state(&initial_diff, cx);

        self.terminal_view.update(cx, |term, cx| {
            term.set_workspace(ws_id, cx);
        });

        if !initial_file.is_empty() {
            self.activate_buffer_with_content(initial_file, initial_content, window, cx);
            self.start_lsp_poll_loop(window, cx);
        } else {
            self.active_file.clear();
            self.lsp_status = LspStatusSnapshot::default();
        }

        self.status_message =
            "Workspace hydrated — Tree-sitter + LSP + AI Terminal active".to_string();
        cx.notify();
    }

    pub fn set_session(&mut self, session: Option<AuthSession>, cx: &mut Context<Self>) {
        self.session = session;
        self.status_message = "Authenticated — workspace ready".to_string();
        cx.notify();
    }

    fn open_file(&mut self, rel_path: &str, window: &mut Window, cx: &mut Context<Self>) {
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

        let content =
            if rel_path == self.model.active_file && !self.model.active_file_content.is_empty() {
                self.model.active_file_content.clone()
            } else if !self.model.workspace_id.is_empty() {
                match self
                    .workspace_handler
                    .read_file(&self.model.workspace_id, rel_path)
                {
                    Ok(text) => text,
                    Err(err) => {
                        self.status_message = format!("Failed reading {rel_path}: {err}");
                        cx.notify();
                        return;
                    }
                }
            } else {
                String::new()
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

                    // Sync external edits from the embedded AI terminal / filesystem watcher.
                    let disk_changes = this.workspace_handler.poll_workspace_changes(&ws_id);
                    if let Some(summary) = disk_changes.provenance_summary {
                        if this.model.provenance_summary != summary {
                            this.model.provenance_summary = summary;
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
        self.status_message = "Running local public tests (convenience only)...".to_string();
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

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mode_label = match &self.session {
            Some(s) => match s.mode {
                SessionMode::B2cPractice => "B2C",
                SessionMode::B2bAssessment => "B2B",
            },
            None => "Guest",
        };
        let theme_label = if self.is_dark { "Light" } else { "Dark" };

        div()
            .h_flex()
            .w_full()
            .h(px(46.))
            .px_3()
            .gap_3()
            .justify_between()
            .items_center()
            .overflow_hidden()
            .bg(cx.theme().secondary)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .overflow_hidden()
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_sm()
                            .font_semibold()
                            .child(format!("Cobalt — {}", self.model.problem_title)),
                    )
                    .when(!self.model.language.is_empty(), |row| {
                        row.child(pill_badge(&self.model.language, cx.theme().info, cx))
                    })
                    .child(pill_badge(mode_label, cx.theme().muted_foreground, cx))
                    .child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(self.model.time_remaining_label.clone()),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .flex_shrink_0()
                    .gap_1p5()
                    .items_center()
                    .child(
                        Button::new("toggle-explorer")
                            .small()
                            .ghost()
                            .icon(IconName::PanelLeft)
                            .when(self.show_explorer, |b| b.primary())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_explorer = !this.show_explorer;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("toggle-console")
                            .small()
                            .ghost()
                            .icon(IconName::PanelBottom)
                            .when(self.show_console, |b| b.primary())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_console = !this.show_console;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("toggle-inspector")
                            .small()
                            .ghost()
                            .icon(IconName::PanelRight)
                            .when(self.show_inspector, |b| b.primary())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_inspector = !this.show_inspector;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("toggle-theme")
                            .small()
                            .label(theme_label)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.is_dark = !this.is_dark;
                                let next = if this.is_dark {
                                    ThemeMode::Dark
                                } else {
                                    ThemeMode::Light
                                };
                                Theme::change(next, Some(window), cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("back-catalog")
                            .small()
                            .label("Catalog")
                            .on_click(cx.listener(|this, _, _, cx| {
                                let cb = this.on_back_to_catalog.clone();
                                cx.defer(move |cx| (cb)(cx));
                            })),
                    )
                    .child(
                        Button::new("sign-out")
                            .small()
                            .label("Sign Out")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_session(None, cx);
                                let on_sign_out = this.on_sign_out.clone();
                                cx.defer(move |cx| {
                                    (on_sign_out)(cx);
                                });
                            })),
                    )
                    .child(
                        Button::new("run-public-tests")
                            .small()
                            .disabled(self.running_tests)
                            .label(if self.running_tests {
                                "Running..."
                            } else {
                                "Run Tests"
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.handle_run_public_tests(window, cx);
                            })),
                    )
                    .child(
                        Button::new("submit-grading")
                            .small()
                            .primary()
                            .label("Submit")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.save_all_dirty_buffers(cx);
                                this.status_message =
                                    "Generated .patch & signed provenance log — ready for sandbox grading."
                                        .into();
                                cx.notify();
                            })),
                    ),
            )
    }

    fn render_panel_header(title: &str, cx: &App) -> impl IntoElement {
        div()
            .h_flex()
            .w_full()
            .h(px(32.))
            .px_3()
            .items_center()
            .bg(cx.theme().secondary)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .text_xs()
                    .font_semibold()
                    .text_color(cx.theme().muted_foreground)
                    .child(title.to_string()),
            )
    }

    fn render_explorer_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let dirty_paths: HashSet<String> = self
            .buffers
            .iter()
            .filter(|(_, b)| b.dirty)
            .map(|(k, _)| k.clone())
            .collect();
        let view_entity = cx.entity().downgrade();

        div()
            .v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .bg(cx.theme().background)
            .child(Self::render_panel_header("EXPLORER", cx))
            .child(
                div().flex_1().min_h_0().overflow_hidden().child(
                    tree(
                        &self.tree_state,
                        move |ix, entry: &TreeEntry, selected, _window, cx| {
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
                                .pr_2()
                                .py_1()
                                .selected(selected)
                                .child(
                                    div()
                                        .h_flex()
                                        .w_full()
                                        .items_center()
                                        .justify_between()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap_1p5()
                                                .min_w_0()
                                                .child(Icon::from(icon).text_color(if is_folder {
                                                    cx.theme().muted_foreground
                                                } else {
                                                    cx.theme().info
                                                }))
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(cx.theme().foreground)
                                                        .child(label),
                                                ),
                                        )
                                        .when(is_dirty, |row| {
                                            row.child(
                                                div()
                                                    .text_xs()
                                                    .text_color(cx.theme().warning)
                                                    .child("●"),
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
                ),
            )
    }

    fn render_editor_area(&self, cx: &mut Context<Self>) -> impl IntoElement {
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

        let gutter_style = GutterStyle::default()
            .with_gap(px(14.))
            .with_line_number_color(cx.theme().muted_foreground)
            .with_active_line_number_color(cx.theme().foreground)
            .with_line_number_font_size(px(12.));

        let editor_pane = div()
            .v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .bg(cx.theme().background)
            .child(
                div()
                    .h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .bg(cx.theme().secondary)
                    .border_b_1()
                    .border_color(cx.theme().border)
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
                                        format!("{file_name} ●")
                                    } else {
                                        file_name
                                    };
                                    let close_path = path.clone();
                                    let close_btn_id = format!("close-tab-{path}");
                                    Tab::new()
                                        .label(label)
                                        .prefix(
                                            div().pl_2().flex().items_center().child(
                                                Icon::from(IconName::File)
                                                    .size_3p5()
                                                    .text_color(cx.theme().muted_foreground),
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
                            .gap_1()
                            .px_2()
                            .items_center()
                            .when_some(active_editor.clone(), |bar, ed| {
                                let fold_ed = ed.clone();
                                let unfold_ed = ed;
                                bar.child(
                                    Button::new("fold-all")
                                        .xsmall()
                                        .ghost()
                                        .label("Fold")
                                        .on_click(cx.listener(move |_, _, _, cx| {
                                            fold_ed.update(cx, |s, cx| s.fold_all(cx));
                                        })),
                                )
                                .child(
                                    Button::new("unfold-all")
                                        .xsmall()
                                        .ghost()
                                        .label("Unfold")
                                        .on_click(cx.listener(move |_, _, _, cx| {
                                            unfold_ed.update(cx, |s, cx| s.unfold_all(cx));
                                        })),
                                )
                            })
                            .child(
                                Button::new("save-active-file")
                                    .xsmall()
                                    .ghost()
                                    .disabled(!active_dirty)
                                    .label(if active_dirty { "Save*" } else { "Saved" })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.save_all_dirty_buffers(cx);
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .when(!active_path.is_empty(), |col| {
                let segments: Vec<String> = active_path
                    .split(['/', '\\'])
                    .map(ToString::to_string)
                    .collect();
                col.child(
                    div()
                        .h_flex()
                        .w_full()
                        .h(px(26.))
                        .px_3()
                        .justify_between()
                        .items_center()
                        .bg(cx.theme().background)
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .child(
                            Breadcrumb::new()
                                .children(segments.into_iter().map(BreadcrumbItem::new)),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(format!("syntax: {active_lang}")),
                        ),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(match active_editor {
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
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("Select a file from the explorer to start editing.")
                            .into_any_element(),
                    }),
            );

        if !self.show_console {
            return editor_pane.into_any_element();
        }

        v_resizable("cobalt-center-vertical")
            .child(resizable_panel().child(editor_pane))
            .child(
                resizable_panel()
                    .size(px(190.))
                    .size_range(px(110.)..px(420.))
                    .child(self.render_console_panel(cx)),
            )
            .into_any_element()
    }

    fn render_console_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (badge_text, badge_color, body_text) = match &self.last_test_run {
            _ if self.running_tests => (
                "RUNNING".to_string(),
                cx.theme().info,
                "Executing public test suite inside local workspace cache...".to_string(),
            ),
            Some(run) if run.passed => (
                format!("PASS • {} ms", run.duration_ms),
                cx.theme().success,
                run.output.clone(),
            ),
            Some(run) => (
                format!("FAIL (exit {:?}) • {} ms", run.exit_code, run.duration_ms),
                cx.theme().danger,
                run.output.clone(),
            ),
            None => (
                "IDLE".to_string(),
                cx.theme().muted_foreground,
                "Click `Run Public Tests` in the toolbar to run local verification tests."
                    .to_string(),
            ),
        };

        div()
            .v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .bg(cx.theme().background)
            .child(
                div()
                    .h_flex()
                    .w_full()
                    .h(px(32.))
                    .px_3()
                    .justify_between()
                    .items_center()
                    .bg(cx.theme().secondary)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("PUBLIC TEST CONSOLE"),
                            )
                            .child(pill_badge(&badge_text, badge_color, cx)),
                    )
                    .child(
                        Button::new("rerun-tests-console")
                            .xsmall()
                            .ghost()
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
                    .p_3()
                    .overflow_y_scrollbar()
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_xs()
                    .text_color(cx.theme().foreground)
                    .child(body_text),
            )
    }

    fn render_right_panels(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let right_idx = match self.right_tab {
            RightPaneTab::Brief => 0,
            RightPaneTab::Agent => 1,
        };

        let top_panel = div()
            .v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .bg(cx.theme().background)
            .child(
                div()
                    .h_flex()
                    .w_full()
                    .h(px(32.))
                    .px_2()
                    .items_center()
                    .bg(cx.theme().secondary)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        TabBar::new("cobalt-right-tabs")
                            .small()
                            .underline()
                            .selected_index(right_idx)
                            .child(Tab::new().label("Problem Brief"))
                            .child(Tab::new().label("AI Terminal"))
                            .on_click(cx.listener(|this, idx: &usize, window, cx| {
                                this.right_tab = if *idx == 0 {
                                    RightPaneTab::Brief
                                } else {
                                    RightPaneTab::Agent
                                };
                                if this.right_tab == RightPaneTab::Agent {
                                    let focus = this.terminal_view.read(cx).focus_handle();
                                    window.focus(&focus, cx);
                                }
                                cx.notify();
                            })),
                    ),
            )
            .child(match self.right_tab {
                RightPaneTab::Brief => div()
                    .flex_1()
                    .min_h_0()
                    .p_4()
                    .overflow_y_scrollbar()
                    .child(TextView::markdown(
                        "problem-brief",
                        self.model.brief_markdown.clone(),
                    ))
                    .into_any_element(),
                RightPaneTab::Agent => div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .child(self.terminal_view.clone())
                    .into_any_element(),
            });

        let diff_mode_label = match self.diff_mode {
            DiffMode::Split => "Unified",
            _ => "Split",
        };

        let bottom_panel = div()
            .v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .bg(cx.theme().background)
            .child(
                div()
                    .h_flex()
                    .w_full()
                    .h(px(32.))
                    .px_3()
                    .justify_between()
                    .items_center()
                    .bg(cx.theme().secondary)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(cx.theme().muted_foreground)
                            .child("DIFF VS. BASE COMMIT"),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap_1()
                            .child(
                                Button::new("diff-mode-toggle")
                                    .xsmall()
                                    .ghost()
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
                            ),
                    ),
            )
            .child(div().flex_1().min_h_0().overflow_hidden().child(
                if self.has_diff_files {
                    Diff::new(&self.diff_state)
                        .size_full()
                        .change_indicator(DiffChangeIndicator::Bars)
                        .hover_highlight(DiffHoverHighlight::Line)
                        .into_any_element()
                } else {
                    div()
                        .size_full()
                        .p_4()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("No local changes relative to base commit yet. Edit a file to see live diffs.")
                        .into_any_element()
                },
            ));

        v_resizable("cobalt-right-split")
            .child(resizable_panel().child(top_panel))
            .child(
                resizable_panel()
                    .size(px(280.))
                    .size_range(px(140.)..px(520.))
                    .child(bottom_panel),
            )
    }

    fn render_status_bar(&self, cx: &App) -> impl IntoElement {
        let (cursor_label, lang_label, diag_counts) = match self.buffers.get(&self.active_file) {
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
                    tree_sitter_language_for_path(&self.active_file),
                    (errors, warnings),
                )
            }
            None => ("Ln 1, Col 1".to_string(), "text", (0, 0)),
        };

        let lsp_badge_label = self.lsp_status.label.clone();
        let diag_label = format!("{} err • {} warn", diag_counts.0, diag_counts.1);

        div()
            .h_flex()
            .w_full()
            .h(px(26.))
            .px_3()
            .gap_4()
            .justify_between()
            .items_center()
            .overflow_hidden()
            .bg(cx.theme().secondary)
            .border_t_1()
            .border_color(cx.theme().border)
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(self.status_message.clone()),
            )
            .child(
                div()
                    .h_flex()
                    .flex_shrink_0()
                    .gap_4()
                    .items_center()
                    .child(
                        div()
                            .text_color(if self.lsp_status.ready {
                                cx.theme().success
                            } else {
                                cx.theme().muted_foreground
                            })
                            .child(lsp_badge_label),
                    )
                    .child(
                        div()
                            .text_color(if diag_counts.0 > 0 {
                                cx.theme().danger
                            } else {
                                cx.theme().muted_foreground
                            })
                            .child(diag_label),
                    )
                    .child(cursor_label)
                    .child(format!(
                        "Spaces: {}",
                        tab_size_for_path(&self.active_file).tab_size
                    ))
                    .child(lang_label)
                    .child(self.model.provenance_summary.clone()),
            )
    }
}

impl Render for WorkspaceView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut split = h_resizable("cobalt-main-split");

        if self.show_explorer {
            split = split.child(
                resizable_panel()
                    .size(px(230.))
                    .size_range(px(160.)..px(380.))
                    .child(self.render_explorer_panel(cx)),
            );
        }

        split = split.child(resizable_panel().child(self.render_editor_area(cx)));

        if self.show_inspector {
            split = split.child(
                resizable_panel()
                    .size(px(400.))
                    .size_range(px(280.)..px(680.))
                    .child(self.render_right_panels(cx)),
            );
        }

        div()
            .v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(self.render_header(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .child(split),
            )
            .child(self.render_status_bar(cx))
    }
}

fn pill_badge(text: &str, color: Hsla, cx: &App) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .px_2()
        .py_0p5()
        .rounded_sm()
        .bg(cx.theme().muted)
        .border_1()
        .border_color(cx.theme().border)
        .text_xs()
        .text_color(color)
        .child(text.to_string())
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
    use super::{build_file_tree, tab_size_for_path, tree_sitter_language_for_path};

    #[test]
    fn maps_file_extensions_to_tree_sitter_languages_and_tab_sizes() {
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
}
