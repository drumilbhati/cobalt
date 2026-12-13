//! Topic Generator & MinIO Saved Archive catalog screen.
//!
//! Lets candidates pick an engineering topic (or enter a custom topic),
//! choose language, difficulty, and their local AI CLI (`claude`, `codex`,
//! `gemini`, `aider`, etc.) to scaffold a live problem workspace, or reopen
//! any previously generated problem & saved solution from MinIO.

use std::rc::Rc;
use std::sync::Arc;

use cobalt_protocol::{
    default_topics, ArchiveBundleKind, AuthSession, ProblemArchetype, SavedWorkspaceSummary,
    SessionMode, TopicDefinition, SUPPORTED_DIFFICULTIES, SUPPORTED_LANGUAGES,
};
use gpui_kit::component::{
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
    scroll::ScrollableElement as _,
    tab::{Tab, TabBar},
    ActiveTheme as _, Disableable as _, Sizable as _, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use uuid::Uuid;

use crate::theme::{
    colors, layout, periodic_tile_mark, radius, space, type_scale, vertical_divider,
};
use crate::{CatalogHandler, TerminalCliOption, WorkspaceViewModel};

type OpenWorkspaceCallback = Rc<dyn Fn(WorkspaceViewModel, &mut Window, &mut App)>;
type SignOutCallback = Rc<dyn Fn(&mut App)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CatalogTab {
    Topics,
    Archive,
}

pub struct CatalogView {
    catalog_handler: Arc<dyn CatalogHandler>,
    session: Option<AuthSession>,
    tab: CatalogTab,
    topics: Vec<TopicDefinition>,
    categories: Vec<String>,
    selected_category: String,
    selected_language: String,
    selected_difficulty: String,
    available_clis: Vec<TerminalCliOption>,
    selected_cli_id: String,
    topic_filter_input: Entity<InputState>,
    _filter_sub: Subscription,
    saved_workspaces: Vec<SavedWorkspaceSummary>,
    loading_archive: bool,
    busy_label: Option<String>,
    error_message: Option<String>,
    _task: Option<Task<()>>,
    on_open_workspace: OpenWorkspaceCallback,
    on_sign_out: SignOutCallback,
}

impl CatalogView {
    pub fn new(
        catalog_handler: Arc<dyn CatalogHandler>,
        initial_session: Option<AuthSession>,
        on_open_workspace: OpenWorkspaceCallback,
        on_sign_out: SignOutCallback,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let topics = default_topics();
        let mut categories = vec!["All".to_string()];
        for topic in &topics {
            if !categories.contains(&topic.category) {
                categories.push(topic.category.clone());
            }
        }

        let available_clis = catalog_handler.list_available_clis();
        let selected_cli_id = available_clis
            .iter()
            .find(|c| c.id != "shell")
            .or_else(|| available_clis.first())
            .map(|c| c.id.clone())
            .unwrap_or_else(|| "shell".to_string());

        let topic_filter_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search topics or type any custom engineering topic...")
        });
        let filter_sub = cx.subscribe(&topic_filter_input, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });

        let mut view = Self {
            catalog_handler,
            session: initial_session.clone(),
            tab: CatalogTab::Topics,
            topics,
            categories,
            selected_category: "All".to_string(),
            selected_language: "rust".to_string(),
            selected_difficulty: "medium".to_string(),
            available_clis,
            selected_cli_id,
            topic_filter_input,
            _filter_sub: filter_sub,
            saved_workspaces: Vec::new(),
            loading_archive: false,
            busy_label: None,
            error_message: None,
            _task: None,
            on_open_workspace,
            on_sign_out,
        };
        if let Some(session) = initial_session {
            view.refresh_archive(session, cx);
        }
        view
    }

    pub fn set_session_and_refresh(
        &mut self,
        session: Option<AuthSession>,
        cx: &mut Context<Self>,
    ) {
        self.session = session.clone();
        self.saved_workspaces.clear();
        self.error_message = None;
        self.busy_label = None;
        self.available_clis = self.catalog_handler.list_available_clis();
        if let Some(s) = session {
            self.refresh_archive(s, cx);
        } else {
            cx.notify();
        }
    }

    fn refresh_archive(&mut self, session: AuthSession, cx: &mut Context<Self>) {
        self.loading_archive = true;
        self.error_message = None;
        cx.notify();

        let handler = self.catalog_handler.clone();
        let token = session.access_token;
        self._task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { handler.list_saved_workspaces(&token) })
                .await;

            let _ = this.update(cx, |this, cx| {
                this.loading_archive = false;
                match result {
                    Ok(items) => this.saved_workspaces = items,
                    Err(err) => this.error_message = Some(err),
                }
                cx.notify();
            });
        }));
    }

    fn handle_scaffold_topic(
        &mut self,
        topic: TopicDefinition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.session.clone() else {
            return;
        };
        if self.busy_label.is_some() {
            return;
        }
        self.busy_label = Some(format!("Scaffolding `{}`...", topic.title));
        self.error_message = None;
        cx.notify();

        let handler = self.catalog_handler.clone();
        let token = session.access_token;
        let language = self.selected_language.clone();
        let difficulty = self.selected_difficulty.clone();
        let cli_id = self.selected_cli_id.clone();

        self._task = Some(cx.spawn_in(window, async move |this, window| {
            let result = window
                .background_executor()
                .spawn(async move {
                    handler.start_topic_scaffold(&token, topic, language, difficulty, cli_id)
                })
                .await;

            let _ = this.update_in(window, |this, window, cx| {
                this.busy_label = None;
                match result {
                    Ok(model) => {
                        (this.on_open_workspace)(model, window, cx);
                    }
                    Err(err) => {
                        this.error_message = Some(err);
                        cx.notify();
                    }
                }
            });
        }));
    }

    fn handle_open_archived(
        &mut self,
        workspace_id: Uuid,
        title: String,
        kind: ArchiveBundleKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.session.clone() else {
            return;
        };
        if self.busy_label.is_some() {
            return;
        }
        self.busy_label = Some(format!("Restoring `{title}` from MinIO..."));
        self.error_message = None;
        cx.notify();

        let handler = self.catalog_handler.clone();
        let token = session.access_token;

        self._task = Some(cx.spawn_in(window, async move |this, window| {
            let result = window
                .background_executor()
                .spawn(async move { handler.open_saved_workspace(&token, workspace_id, kind) })
                .await;

            let _ = this.update_in(window, |this, window, cx| {
                this.busy_label = None;
                match result {
                    Ok(model) => {
                        (this.on_open_workspace)(model, window, cx);
                    }
                    Err(err) => {
                        this.error_message = Some(err);
                        cx.notify();
                    }
                }
            });
        }));
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (mode_label, user_label) = match &self.session {
            Some(s) => {
                let mode = match s.mode {
                    SessionMode::B2cPractice => "B2C",
                    SessionMode::B2bAssessment => "B2B",
                };
                (mode, s.user.display_name.clone())
            }
            None => ("Guest", "Not signed in".to_string()),
        };

        div()
            .h_flex()
            .w_full()
            .h(layout::TOP_BAR_H)
            .px(space::S3)
            .gap(space::S3)
            .justify_between()
            .items_center()
            .overflow_hidden()
            .bg(colors::bg_chrome())
            .border_b_1()
            .border_color(colors::border_subtle())
            .child(
                div()
                    .h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(space::S2)
                    .items_center()
                    .overflow_hidden()
                    .child(periodic_tile_mark())
                    .child(vertical_divider(14.))
                    .child(
                        div()
                            .text_size(type_scale::BODY)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(colors::text_primary())
                            .child("Cobalt"),
                    )
                    .child(
                        div()
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_size(type_scale::META)
                            .text_color(colors::text_muted())
                            .child(format!("· {mode_label}")),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .flex_shrink_0()
                    .gap(space::S2)
                    .items_center()
                    .child(
                        div()
                            .text_size(type_scale::CONTROL)
                            .text_color(colors::text_secondary())
                            .child(user_label),
                    )
                    .child(vertical_divider(14.))
                    .child(
                        Button::new("refresh-archive")
                            .xsmall()
                            .ghost()
                            .rounded(radius::SM)
                            .label("Refresh")
                            .disabled(self.loading_archive || self.busy_label.is_some())
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(session) = this.session.clone() {
                                    this.refresh_archive(session, cx);
                                }
                            })),
                    )
                    .child(
                        Button::new("catalog-sign-out")
                            .xsmall()
                            .ghost()
                            .rounded(radius::SM)
                            .label("Sign Out")
                            .on_click(cx.listener(|_, _, _, cx| {
                                let cb = cx.entity().read(cx).on_sign_out.clone();
                                cx.defer(move |cx| (cb)(cx));
                            })),
                    ),
            )
    }

    fn render_tabs_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active_idx = match self.tab {
            CatalogTab::Topics => 0,
            CatalogTab::Archive => 1,
        };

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
                TabBar::new("cobalt-catalog-tabs")
                    .small()
                    .underline()
                    .selected_index(active_idx)
                    .child(Tab::new().label(format!("Topics ({})", self.topics.len())))
                    .child(
                        Tab::new()
                            .label(format!("Saved Archive ({})", self.saved_workspaces.len())),
                    )
                    .on_click(cx.listener(|this, idx: &usize, _, cx| {
                        this.tab = if *idx == 0 {
                            CatalogTab::Topics
                        } else {
                            CatalogTab::Archive
                        };
                        cx.notify();
                    })),
            )
            .when_some(self.busy_label.clone(), |bar, msg| {
                bar.child(
                    div()
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_size(type_scale::META)
                        .text_color(colors::accent())
                        .child(msg),
                )
            })
    }

    fn render_topics_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active_chip = ButtonCustomVariant::new(cx)
            .color(colors::accent_tint())
            .foreground(colors::text_primary())
            .hover(colors::accent_tint())
            .active(colors::accent_tint());

        let query_raw = self.topic_filter_input.read(cx).value().to_string();
        let query_norm = query_raw.trim().to_ascii_lowercase();
        let busy = self.busy_label.is_some();

        let filtered_topics: Vec<TopicDefinition> = self
            .topics
            .iter()
            .filter(|t| {
                let cat_ok =
                    self.selected_category == "All" || t.category == self.selected_category;
                let text_ok = query_norm.is_empty()
                    || t.title.to_ascii_lowercase().contains(&query_norm)
                    || t.category.to_ascii_lowercase().contains(&query_norm)
                    || t.summary.to_ascii_lowercase().contains(&query_norm);
                cat_ok && text_ok
            })
            .cloned()
            .collect();

        let categories = self.categories.clone();
        let clis = self.available_clis.clone();

        div()
            .v_flex()
            .w_full()
            .max_w(px(980.))
            .mx_auto()
            .gap(space::S3)
            .child(
                // Generation controls panel (Language, Difficulty, Local AI CLI, Search + Custom)
                div()
                    .v_flex()
                    .w_full()
                    .p(space::S3)
                    .gap(space::S2)
                    .rounded(radius::MD)
                    .bg(colors::bg_workspace())
                    .border_1()
                    .border_color(colors::border_subtle())
                    .child(
                        div()
                            .h_flex()
                            .w_full()
                            .gap(space::S2)
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(&self.topic_filter_input).small()),
                            )
                            .child(
                                Button::new("scaffold-custom-topic")
                                    .small()
                                    .primary()
                                    .rounded(radius::SM)
                                    .disabled(busy || query_raw.trim().is_empty())
                                    .label("Scaffold Custom")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let custom_name =
                                            this.topic_filter_input.read(cx).value().trim().to_string();
                                        if !custom_name.is_empty() {
                                            let topic = TopicDefinition::custom(
                                                custom_name,
                                                ProblemArchetype::ContractExtension,
                                            );
                                            this.handle_scaffold_topic(topic, window, cx);
                                        }
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap(space::S2)
                            .items_center()
                            .flex_wrap()
                            .child(
                                div()
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .text_size(type_scale::META)
                                    .text_color(colors::text_muted())
                                    .child("LANG"),
                            )
                            .children(SUPPORTED_LANGUAGES.iter().map(|lang| {
                                let is_sel = *lang == self.selected_language;
                                let val = (*lang).to_string();
                                let btn = Button::new(SharedString::from(format!("pick-lang-{lang}")))
                                    .xsmall()
                                    .rounded(radius::SM)
                                    .disabled(busy)
                                    .label(*lang)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.selected_language = val.clone();
                                        cx.notify();
                                    }));
                                if is_sel {
                                    btn.custom(active_chip)
                                } else {
                                    btn.ghost()
                                }
                            })),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap(space::S4)
                            .items_center()
                            .flex_wrap()
                            .child(
                                div()
                                    .h_flex()
                                    .gap(space::S1)
                                    .items_center()
                                    .child(
                                        div()
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .text_size(type_scale::META)
                                            .text_color(colors::text_muted())
                                            .child("LEVEL"),
                                    )
                                    .children(SUPPORTED_DIFFICULTIES.iter().map(|diff| {
                                        let is_sel = *diff == self.selected_difficulty;
                                        let val = (*diff).to_string();
                                        let btn = Button::new(SharedString::from(format!(
                                            "pick-diff-{diff}"
                                        )))
                                        .xsmall()
                                        .rounded(radius::SM)
                                        .disabled(busy)
                                        .label(*diff)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.selected_difficulty = val.clone();
                                            cx.notify();
                                        }));
                                        if is_sel {
                                            btn.custom(active_chip)
                                        } else {
                                            btn.ghost()
                                        }
                                    })),
                            )
                            .child(vertical_divider(12.))
                            .child(
                                div()
                                    .h_flex()
                                    .gap(space::S1)
                                    .items_center()
                                    .flex_wrap()
                                    .child(
                                        div()
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .text_size(type_scale::META)
                                            .text_color(colors::text_muted())
                                            .child("GENERATOR CLI"),
                                    )
                                    .children(clis.into_iter().map(|cli| {
                                        let is_sel = cli.id == self.selected_cli_id;
                                        let id_val = cli.id.clone();
                                        let btn = Button::new(SharedString::from(format!(
                                            "pick-cli-{}",
                                            cli.id
                                        )))
                                        .xsmall()
                                        .rounded(radius::SM)
                                        .disabled(busy)
                                        .label(cli.label)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.selected_cli_id = id_val.clone();
                                            cx.notify();
                                        }));
                                        if is_sel {
                                            btn.custom(active_chip)
                                        } else {
                                            btn.ghost()
                                        }
                                    })),
                            ),
                    ),
            )
            .child(
                // Category filter row
                div()
                    .h_flex()
                    .gap(space::S1)
                    .flex_wrap()
                    .items_center()
                    .children(categories.into_iter().map(|cat| {
                        let is_sel = cat == self.selected_category;
                        let val = cat.clone();
                        let btn = Button::new(SharedString::from(format!("cat-{cat}")))
                            .xsmall()
                            .rounded(radius::SM)
                            .label(cat)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected_category = val.clone();
                                cx.notify();
                            }));
                        if is_sel {
                            btn.custom(active_chip)
                        } else {
                            btn.ghost()
                        }
                    })),
            )
            .child(
                div()
                    .v_flex()
                    .w_full()
                    .rounded(radius::MD)
                    .overflow_hidden()
                    .border_1()
                    .border_color(colors::border_subtle())
                    .bg(colors::bg_workspace())
                    .when(filtered_topics.is_empty(), |el| {
                        el.child(
                            div()
                                .p(space::S4)
                                .text_size(type_scale::BODY)
                                .text_color(colors::text_secondary())
                                .child("No matching built-in topics. Click `Scaffold Custom` above to generate this custom topic directly."),
                        )
                    })
                    .children(filtered_topics.into_iter().enumerate().map(|(ix, topic)| {
                        self.render_topic_row(topic, ix == 0, busy, cx)
                    })),
            )
    }

    fn render_topic_row(
        &self,
        topic: TopicDefinition,
        is_first: bool,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let archetype_label = match topic.archetype {
            ProblemArchetype::Concurrency => "concurrency",
            ProblemArchetype::Idempotency => "idempotency",
            ProblemArchetype::PerformanceRegression => "performance",
            ProblemArchetype::ContractExtension => "contract",
        };
        let row_id = SharedString::from(format!("topic-row-{}", topic.slug));
        let btn_id = SharedString::from(format!("scaffold-btn-{}", topic.slug));
        let topic_for_click = topic.clone();

        div()
            .id(row_id)
            .h_flex()
            .w_full()
            .px(space::S4)
            .py(space::S3)
            .justify_between()
            .items_center()
            .gap(space::S4)
            .bg(colors::bg_workspace())
            .hover(|s| s.bg(colors::bg_hover()))
            .when(!is_first, |el| {
                el.border_t_1().border_color(colors::border_subtle())
            })
            .child(
                div()
                    .v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        div()
                            .h_flex()
                            .gap(space::S2)
                            .items_baseline()
                            .child(
                                div()
                                    .text_size(type_scale::SECTION_HEADER)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(colors::text_primary())
                                    .child(topic.title),
                            )
                            .child(
                                div()
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .font_features(type_scale::tabular_nums())
                                    .text_size(type_scale::META)
                                    .text_color(colors::text_muted())
                                    .child(format!(
                                        "{} · {archetype_label} · {}m",
                                        topic.category, topic.default_time_limit_minutes
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .text_size(type_scale::CONTROL)
                            .text_color(colors::text_secondary())
                            .child(topic.summary),
                    ),
            )
            .child(
                Button::new(btn_id)
                    .small()
                    .primary()
                    .rounded(radius::SM)
                    .disabled(busy)
                    .label("Scaffold")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.handle_scaffold_topic(topic_for_click.clone(), window, cx);
                    })),
            )
    }

    fn render_archive_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.busy_label.is_some();

        div()
            .v_flex()
            .w_full()
            .max_w(px(980.))
            .mx_auto()
            .gap(space::S3)
            .child(
                div()
                    .h_flex()
                    .justify_between()
                    .items_baseline()
                    .child(
                        div()
                            .text_size(type_scale::SECTION_HEADER)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(colors::text_primary())
                            .child("Saved Problem & Solution Archive (MinIO)"),
                    )
                    .child(
                        div()
                            .font_family(cx.theme().mono_font_family.clone())
                            .font_features(type_scale::tabular_nums())
                            .text_size(type_scale::META)
                            .text_color(colors::text_muted())
                            .child(format!("{} workspaces", self.saved_workspaces.len())),
                    ),
            )
            .when(self.loading_archive, |el| {
                el.child(
                    div()
                        .p(space::S4)
                        .rounded(radius::MD)
                        .bg(colors::bg_workspace())
                        .border_1()
                        .border_color(colors::border_subtle())
                        .text_size(type_scale::BODY)
                        .text_color(colors::text_secondary())
                        .child("Loading saved MinIO archives..."),
                )
            })
            .when(!self.loading_archive && self.saved_workspaces.is_empty(), |el| {
                el.child(
                    div()
                        .p(space::S4)
                        .rounded(radius::MD)
                        .bg(colors::bg_workspace())
                        .border_1()
                        .border_color(colors::border_subtle())
                        .text_size(type_scale::BODY)
                        .text_color(colors::text_secondary())
                        .child("No scaffolded workspaces archived yet. Pick a topic in the `Topics` tab to generate and save one."),
                )
            })
            .when(!self.loading_archive && !self.saved_workspaces.is_empty(), |el| {
                el.child(
                    div()
                        .v_flex()
                        .w_full()
                        .rounded(radius::MD)
                        .overflow_hidden()
                        .border_1()
                        .border_color(colors::border_subtle())
                        .bg(colors::bg_workspace())
                        .children(
                            self.saved_workspaces
                                .iter()
                                .enumerate()
                                .map(|(ix, item)| self.render_archive_row(item, ix == 0, busy, cx)),
                        ),
                )
            })
    }

    fn render_archive_row(
        &self,
        item: &SavedWorkspaceSummary,
        is_first: bool,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_solved = item.status == "solved";
        let status_dot = if is_solved {
            colors::pass()
        } else {
            colors::accent()
        };
        let status_text = match (is_solved, item.tests_passed) {
            (true, Some(true)) => "Solved · Tests Pass",
            (true, Some(false)) => "Saved · Tests Fail",
            (true, None) => "Solved",
            (false, _) => "Starter Saved",
        };
        let (added, removed) = item
            .unified_patch
            .as_deref()
            .map(count_patch_lines)
            .unwrap_or((0, 0));

        let secondary_btn = ButtonCustomVariant::new(cx)
            .color(colors::bg_elevated())
            .foreground(colors::text_primary())
            .hover(colors::bg_hover())
            .active(colors::border_subtle());

        let ws_id = item.id;
        let title_starter = item.title.clone();
        let title_solution = item.title.clone();

        div()
            .id(SharedString::from(format!("archive-row-{}", item.id)))
            .h_flex()
            .w_full()
            .px(space::S4)
            .py(space::S3)
            .justify_between()
            .items_center()
            .gap(space::S4)
            .bg(colors::bg_workspace())
            .hover(|s| s.bg(colors::bg_hover()))
            .when(!is_first, |el| {
                el.border_t_1().border_color(colors::border_subtle())
            })
            .child(
                div()
                    .v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(space::S1)
                    .child(
                        div()
                            .h_flex()
                            .gap(space::S2)
                            .items_center()
                            .child(div().size(px(6.)).rounded_full().bg(status_dot))
                            .child(
                                div()
                                    .text_size(type_scale::SECTION_HEADER)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(colors::text_primary())
                                    .child(item.title.clone()),
                            )
                            .child(
                                div()
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .text_size(type_scale::META)
                                    .text_color(if is_solved {
                                        colors::pass()
                                    } else {
                                        colors::text_secondary()
                                    })
                                    .child(status_text),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap(space::S2)
                            .items_center()
                            .font_family(cx.theme().mono_font_family.clone())
                            .font_features(type_scale::tabular_nums())
                            .text_size(type_scale::META)
                            .text_color(colors::text_muted())
                            .child(format!(
                                "{} · {} · {} · via {} · {}",
                                item.topic_category,
                                item.language,
                                item.difficulty,
                                item.generator_cli,
                                item.updated_at.format("%Y-%m-%d %H:%M")
                            ))
                            .when(added + removed > 0, |row| {
                                row.child(
                                    div().text_color(colors::pass()).child(format!("+{added}")),
                                )
                                .child(
                                    div()
                                        .text_color(colors::error())
                                        .child(format!("-{removed}")),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .flex_shrink_0()
                    .gap(space::S2)
                    .items_center()
                    .child(
                        Button::new(SharedString::from(format!("open-starter-{}", item.id)))
                            .small()
                            .custom(secondary_btn)
                            .rounded(radius::SM)
                            .border_1()
                            .border_color(colors::border_subtle())
                            .disabled(busy)
                            .label("Open Starter")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.handle_open_archived(
                                    ws_id,
                                    title_starter.clone(),
                                    ArchiveBundleKind::Starter,
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .when(is_solved, |row| {
                        row.child(
                            Button::new(SharedString::from(format!("open-solution-{}", item.id)))
                                .small()
                                .primary()
                                .rounded(radius::SM)
                                .disabled(busy)
                                .label("Open Solution")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.handle_open_archived(
                                        ws_id,
                                        title_solution.clone(),
                                        ArchiveBundleKind::Solution,
                                        window,
                                        cx,
                                    );
                                })),
                        )
                    }),
            )
    }
}

fn count_patch_lines(patch: &str) -> (usize, usize) {
    let mut added = 0usize;
    let mut removed = 0usize;
    for line in patch.lines() {
        if line.starts_with('+') && !line.starts_with("+++") {
            added += 1;
        } else if line.starts_with('-') && !line.starts_with("---") {
            removed += 1;
        }
    }
    (added, removed)
}

impl Render for CatalogView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let error_banner = self.error_message.as_ref().map(|msg| {
            div()
                .w_full()
                .max_w(px(980.))
                .mx_auto()
                .px(space::S3)
                .py(space::S2)
                .rounded(radius::SM)
                .border_1()
                .border_color(colors::error())
                .bg(colors::error_tint())
                .text_size(type_scale::CONTROL)
                .text_color(colors::error())
                .child(msg.clone())
        });

        div()
            .v_flex()
            .size_full()
            .bg(colors::bg_chrome())
            .text_color(colors::text_primary())
            .child(self.render_header(cx))
            .child(self.render_tabs_bar(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .p(space::S5)
                    .overflow_y_scrollbar()
                    .child(
                        div()
                            .v_flex()
                            .w_full()
                            .gap(space::S3)
                            .when_some(error_banner, |el, b| el.child(b))
                            .child(match self.tab {
                                CatalogTab::Topics => self.render_topics_tab(cx).into_any_element(),
                                CatalogTab::Archive => {
                                    self.render_archive_tab(cx).into_any_element()
                                }
                            }),
                    ),
            )
    }
}
