//! Topic Generator & MinIO Saved Archive catalog screen.
//!
//! Lets candidates pick an engineering topic (or enter a custom topic),
//! choose language, difficulty, and their local AI CLI (`claude`, `codex`,
//! `gemini`, `aider`, etc.) to scaffold a live problem workspace, or reopen
//! any previously generated problem & saved solution from MinIO.

use std::rc::Rc;
use std::sync::Arc;

use chrono::Utc;
use cobalt_protocol::{
    default_topics, ArchiveBundleKind, AuthSession, CustomProblemSpec, ProblemArchetype,
    ProctorConsentRecord, ProctorPermissionStatus, SavedWorkspaceSummary, SessionMode,
    TopicDefinition, CUSTOM_DOMAINS, CUSTOM_FAILURE_MODES, CUSTOM_FOCUS_AREAS, CUSTOM_REPO_SHAPES,
    CUSTOM_TIME_LIMITS, SUPPORTED_DIFFICULTIES, SUPPORTED_LANGUAGES,
};
use gpui_kit::component::{
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    scroll::ScrollableElement as _,
    select::{SearchableVec, Select, SelectEvent, SelectItem, SelectState},
    tab::{Tab, TabBar},
    ActiveTheme as _, Disableable as _, IndexPath, Sizable as _, StyledExt as _,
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

#[derive(Clone, Debug)]
struct SelectOption<V: Clone + PartialEq> {
    label: SharedString,
    value: V,
}

impl<V: Clone + PartialEq> SelectOption<V> {
    fn new(label: impl Into<SharedString>, value: V) -> Self {
        Self {
            label: label.into(),
            value,
        }
    }
}

impl<V: Clone + PartialEq> SelectItem for SelectOption<V> {
    type Value = V;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.value
    }
}

const ARCHETYPE_OPTIONS: &[(&str, ProblemArchetype)] = &[
    ("Concurrency & Locking", ProblemArchetype::Concurrency),
    ("Idempotency & Retries", ProblemArchetype::Idempotency),
    (
        "Performance & Latency",
        ProblemArchetype::PerformanceRegression,
    ),
    (
        "API Contract Extension",
        ProblemArchetype::ContractExtension,
    ),
];

#[derive(Clone)]
enum PendingLaunchAction {
    ScaffoldTopic(TopicDefinition),
    OpenSaved {
        workspace_id: Uuid,
        title: String,
        kind: ArchiveBundleKind,
    },
}

pub struct CatalogView {
    catalog_handler: Arc<dyn CatalogHandler>,
    session: Option<AuthSession>,
    tab: CatalogTab,
    self_proctor_b2c: bool,
    pending_launch: Option<PendingLaunchAction>,
    permission_status: Option<ProctorPermissionStatus>,
    consent_screenshots: bool,
    consent_camera: bool,
    topics: Vec<TopicDefinition>,
    categories: Vec<String>,
    selected_category: String,
    language_select: Entity<SelectState<SearchableVec<SelectOption<String>>>>,
    difficulty_select: Entity<SelectState<SearchableVec<SelectOption<String>>>>,
    cli_select: Entity<SelectState<SearchableVec<SelectOption<String>>>>,
    custom_builder_open: bool,
    custom_title_input: Entity<InputState>,
    custom_scenario_input: Entity<TextareaState>,
    archetype_select: Entity<SelectState<SearchableVec<SelectOption<ProblemArchetype>>>>,
    domain_select: Entity<SelectState<SearchableVec<SelectOption<String>>>>,
    repo_shape_select: Entity<SelectState<SearchableVec<SelectOption<String>>>>,
    time_select: Entity<SelectState<SearchableVec<SelectOption<u32>>>>,
    failure_mode_select: Entity<SelectState<SearchableVec<SelectOption<String>>>>,
    selected_focus_areas: Vec<String>,
    available_clis: Vec<TerminalCliOption>,
    topic_filter_input: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
    scroll_handle: ScrollHandle,
    saved_workspaces: Vec<SavedWorkspaceSummary>,
    loading_archive: bool,
    busy_label: Option<String>,
    error_message: Option<String>,
    _task: Option<Task<()>>,
    on_open_workspace: OpenWorkspaceCallback,
    on_sign_out: SignOutCallback,
}

fn new_select_state<V: Clone + PartialEq + 'static>(
    options: Vec<SelectOption<V>>,
    initial_idx: usize,
    searchable: bool,
    window: &mut Window,
    cx: &mut Context<CatalogView>,
) -> Entity<SelectState<SearchableVec<SelectOption<V>>>> {
    let idx = if options.is_empty() {
        None
    } else {
        Some(IndexPath::new(initial_idx.min(options.len() - 1)))
    };
    cx.new(|cx| {
        SelectState::new(SearchableVec::new(options), idx, window, cx).searchable(searchable)
    })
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
        let default_cli_idx = available_clis
            .iter()
            .position(|c| c.id != "shell")
            .unwrap_or(0);

        let topic_filter_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Search topics or filter by keyword...")
        });
        let custom_title_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Problem title (e.g. Idempotent Webhook Retry Pipeline)")
        });
        let custom_scenario_input = cx.new(|cx| {
            TextareaState::new(window, cx).placeholder(
                "Describe concrete entities, public API signatures to preserve, concurrency/scale constraints, and edge cases...",
            )
        });

        let language_options: Vec<_> = SUPPORTED_LANGUAGES
            .iter()
            .map(|l| SelectOption::new(*l, (*l).to_string()))
            .collect();
        let difficulty_options: Vec<_> = SUPPORTED_DIFFICULTIES
            .iter()
            .map(|d| SelectOption::new(*d, (*d).to_string()))
            .collect();
        let cli_options: Vec<_> = available_clis
            .iter()
            .map(|c| SelectOption::new(c.label.clone(), c.id.clone()))
            .collect();
        let archetype_options: Vec<_> = ARCHETYPE_OPTIONS
            .iter()
            .map(|(label, arch)| SelectOption::new(*label, *arch))
            .collect();
        let domain_options: Vec<_> = CUSTOM_DOMAINS
            .iter()
            .map(|d| SelectOption::new(*d, (*d).to_string()))
            .collect();
        let repo_shape_options: Vec<_> = CUSTOM_REPO_SHAPES
            .iter()
            .map(|s| SelectOption::new(*s, (*s).to_string()))
            .collect();
        let time_options: Vec<_> = CUSTOM_TIME_LIMITS
            .iter()
            .map(|mins| SelectOption::new(format!("{mins} min"), *mins))
            .collect();
        let failure_mode_options: Vec<_> = CUSTOM_FAILURE_MODES
            .iter()
            .map(|m| SelectOption::new(*m, (*m).to_string()))
            .collect();

        let language_select = new_select_state(language_options, 0, true, window, cx);
        let difficulty_select = new_select_state(difficulty_options, 1, false, window, cx);
        let cli_select = new_select_state(cli_options, default_cli_idx, false, window, cx);
        let archetype_select = new_select_state(archetype_options, 0, false, window, cx);
        let domain_select = new_select_state(domain_options, 0, true, window, cx);
        let repo_shape_select = new_select_state(repo_shape_options, 0, false, window, cx);
        let time_select = new_select_state(time_options, 1, false, window, cx);
        let failure_mode_select = new_select_state(failure_mode_options, 0, false, window, cx);

        let subscriptions = vec![
            cx.subscribe(&topic_filter_input, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.subscribe(&custom_title_input, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.subscribe(&language_select, |_, _, _: &SelectEvent<_>, cx| cx.notify()),
            cx.subscribe(&difficulty_select, |_, _, _: &SelectEvent<_>, cx| {
                cx.notify()
            }),
            cx.subscribe(&cli_select, |_, _, _: &SelectEvent<_>, cx| cx.notify()),
            cx.subscribe(&archetype_select, |_, _, _: &SelectEvent<_>, cx| {
                cx.notify()
            }),
            cx.subscribe(&domain_select, |_, _, _: &SelectEvent<_>, cx| cx.notify()),
            cx.subscribe(&repo_shape_select, |_, _, _: &SelectEvent<_>, cx| {
                cx.notify()
            }),
            cx.subscribe(&time_select, |_, _, _: &SelectEvent<_>, cx| cx.notify()),
            cx.subscribe(&failure_mode_select, |_, _, _: &SelectEvent<_>, cx| {
                cx.notify()
            }),
        ];

        let mut view = Self {
            catalog_handler,
            session: initial_session.clone(),
            tab: CatalogTab::Topics,
            self_proctor_b2c: false,
            pending_launch: None,
            permission_status: None,
            consent_screenshots: true,
            consent_camera: true,
            topics,
            categories,
            selected_category: "All".to_string(),
            language_select,
            difficulty_select,
            cli_select,
            custom_builder_open: false,
            custom_title_input,
            custom_scenario_input,
            archetype_select,
            domain_select,
            repo_shape_select,
            time_select,
            failure_mode_select,
            selected_focus_areas: vec![
                CUSTOM_FOCUS_AREAS[0].to_string(),
                CUSTOM_FOCUS_AREAS[1].to_string(),
            ],
            available_clis,
            topic_filter_input,
            _subscriptions: subscriptions,
            scroll_handle: ScrollHandle::new(),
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

    fn selected_language(&self, cx: &App) -> String {
        self.language_select
            .read(cx)
            .selected_value()
            .cloned()
            .unwrap_or_else(|| "rust".to_string())
    }

    fn selected_difficulty(&self, cx: &App) -> String {
        self.difficulty_select
            .read(cx)
            .selected_value()
            .cloned()
            .unwrap_or_else(|| "medium".to_string())
    }

    fn selected_cli_id(&self, cx: &App) -> String {
        self.cli_select
            .read(cx)
            .selected_value()
            .cloned()
            .unwrap_or_else(|| {
                self.available_clis
                    .first()
                    .map(|c| c.id.clone())
                    .unwrap_or_else(|| "shell".to_string())
            })
    }

    fn selected_archetype(&self, cx: &App) -> ProblemArchetype {
        self.archetype_select
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or(ProblemArchetype::Concurrency)
    }

    fn selected_domain(&self, cx: &App) -> String {
        self.domain_select
            .read(cx)
            .selected_value()
            .cloned()
            .unwrap_or_else(|| CUSTOM_DOMAINS[0].to_string())
    }

    fn selected_repo_shape(&self, cx: &App) -> String {
        self.repo_shape_select
            .read(cx)
            .selected_value()
            .cloned()
            .unwrap_or_else(|| CUSTOM_REPO_SHAPES[0].to_string())
    }

    fn selected_time_minutes(&self, cx: &App) -> u32 {
        self.time_select
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or(45)
    }

    fn selected_failure_mode(&self, cx: &App) -> String {
        self.failure_mode_select
            .read(cx)
            .selected_value()
            .cloned()
            .unwrap_or_else(|| CUSTOM_FAILURE_MODES[0].to_string())
    }

    fn build_custom_topic(&self, cx: &App) -> Option<TopicDefinition> {
        let builder_title = self.custom_title_input.read(cx).value().trim().to_string();
        let fallback_title = self.topic_filter_input.read(cx).value().trim().to_string();
        let title = if !builder_title.is_empty() {
            builder_title
        } else if !fallback_title.is_empty() {
            fallback_title
        } else {
            return None;
        };

        let archetype = self.selected_archetype(cx);
        let time_limit = self.selected_time_minutes(cx);
        let spec = CustomProblemSpec {
            domain: self.selected_domain(cx),
            repo_shape: self.selected_repo_shape(cx),
            failure_mode: self.selected_failure_mode(cx),
            focus_areas: self.selected_focus_areas.clone(),
            scenario_details: self
                .custom_scenario_input
                .read(cx)
                .value()
                .trim()
                .to_string(),
        };
        Some(TopicDefinition::custom_with_spec(
            title, archetype, time_limit, spec,
        ))
    }

    fn reset_custom_builder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.custom_title_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.custom_scenario_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.archetype_select.update(cx, |s, cx| {
            s.set_selected_index(Some(IndexPath::new(0)), window, cx)
        });
        self.domain_select.update(cx, |s, cx| {
            s.set_selected_index(Some(IndexPath::new(0)), window, cx)
        });
        self.repo_shape_select.update(cx, |s, cx| {
            s.set_selected_index(Some(IndexPath::new(0)), window, cx)
        });
        self.time_select.update(cx, |s, cx| {
            s.set_selected_index(Some(IndexPath::new(1)), window, cx)
        });
        self.failure_mode_select.update(cx, |s, cx| {
            s.set_selected_index(Some(IndexPath::new(0)), window, cx)
        });
        self.selected_focus_areas = vec![
            CUSTOM_FOCUS_AREAS[0].to_string(),
            CUSTOM_FOCUS_AREAS[1].to_string(),
        ];
        cx.notify();
    }

    fn prefill_from_topic(
        &mut self,
        topic: &TopicDefinition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.custom_title_input.update(cx, |s, cx| {
            s.set_value(topic.title.clone(), window, cx);
        });
        self.custom_scenario_input.update(cx, |s, cx| {
            s.set_value(topic.summary.clone(), window, cx);
        });
        let arch_idx = ARCHETYPE_OPTIONS
            .iter()
            .position(|(_, a)| *a == topic.archetype)
            .unwrap_or(0);
        self.archetype_select.update(cx, |s, cx| {
            s.set_selected_index(Some(IndexPath::new(arch_idx)), window, cx);
        });
        let fail_idx = match topic.archetype {
            ProblemArchetype::Concurrency => 0,
            ProblemArchetype::Idempotency => 1,
            ProblemArchetype::PerformanceRegression => 2,
            ProblemArchetype::ContractExtension => 3,
        };
        self.failure_mode_select.update(cx, |s, cx| {
            s.set_selected_index(Some(IndexPath::new(fail_idx)), window, cx);
        });
        let domain_idx = CUSTOM_DOMAINS
            .iter()
            .position(|d| {
                d.to_ascii_lowercase().contains(
                    topic
                        .category
                        .split_whitespace()
                        .next()
                        .unwrap_or("")
                        .to_ascii_lowercase()
                        .as_str(),
                )
            })
            .unwrap_or(CUSTOM_DOMAINS.len() - 1);
        self.domain_select.update(cx, |s, cx| {
            s.set_selected_index(Some(IndexPath::new(domain_idx)), window, cx);
        });
        let time_idx = CUSTOM_TIME_LIMITS
            .iter()
            .position(|m| *m == topic.default_time_limit_minutes)
            .unwrap_or(1);
        self.time_select.update(cx, |s, cx| {
            s.set_selected_index(Some(IndexPath::new(time_idx)), window, cx);
        });
        self.custom_builder_open = true;
        self.scroll_handle.set_offset(point(px(0.), px(0.)));
        cx.notify();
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

    fn proctoring_required(&self) -> bool {
        match &self.session {
            Some(s) if s.mode == SessionMode::B2bAssessment => true,
            Some(_) => self.self_proctor_b2c,
            None => false,
        }
    }

    fn open_consent_gate(&mut self, action: PendingLaunchAction, cx: &mut Context<Self>) {
        self.permission_status = Some(self.catalog_handler.proctor_permission_status());
        self.pending_launch = Some(action);
        cx.notify();
    }

    fn handle_scaffold_topic(
        &mut self,
        topic: TopicDefinition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy_label.is_some() {
            return;
        }
        if self.proctoring_required() {
            self.open_consent_gate(PendingLaunchAction::ScaffoldTopic(topic), cx);
            return;
        }
        self.execute_scaffold_topic(topic, None, window, cx);
    }

    fn execute_scaffold_topic(
        &mut self,
        topic: TopicDefinition,
        proctor_consent: Option<ProctorConsentRecord>,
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
        let language = self.selected_language(cx);
        let difficulty = self.selected_difficulty(cx);
        let cli_id = self.selected_cli_id(cx);

        self._task = Some(cx.spawn_in(window, async move |this, window| {
            let result = window
                .background_executor()
                .spawn(async move {
                    handler.start_topic_scaffold(
                        &token,
                        topic,
                        language,
                        difficulty,
                        cli_id,
                        proctor_consent,
                    )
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
        if self.busy_label.is_some() {
            return;
        }
        if self.proctoring_required() {
            self.open_consent_gate(
                PendingLaunchAction::OpenSaved {
                    workspace_id,
                    title,
                    kind,
                },
                cx,
            );
            return;
        }
        self.execute_open_archived(workspace_id, title, kind, None, window, cx);
    }

    fn execute_open_archived(
        &mut self,
        workspace_id: Uuid,
        title: String,
        kind: ArchiveBundleKind,
        proctor_consent: Option<ProctorConsentRecord>,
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
                .spawn(async move {
                    handler.open_saved_workspace(&token, workspace_id, kind, proctor_consent)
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
                    .when(
                        self.session
                            .as_ref()
                            .is_some_and(|s| s.mode == SessionMode::B2cPractice),
                        |row| {
                            let proctor_btn_variant = ButtonCustomVariant::new(cx)
                                .color(if self.self_proctor_b2c {
                                    colors::accent_tint()
                                } else {
                                    colors::bg_elevated()
                                })
                                .foreground(colors::text_primary())
                                .hover(colors::bg_hover())
                                .active(colors::border_subtle());
                            row.child(
                                Button::new("b2c-self-proctor-toggle")
                                    .xsmall()
                                    .custom(proctor_btn_variant)
                                    .rounded(radius::SM)
                                    .border_1()
                                    .border_color(if self.self_proctor_b2c {
                                        colors::accent()
                                    } else {
                                        colors::border_subtle()
                                    })
                                    .label(if self.self_proctor_b2c {
                                        "Self-Proctor: On"
                                    } else {
                                        "Self-Proctor: Off"
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.self_proctor_b2c = !this.self_proctor_b2c;
                                        cx.notify();
                                    })),
                            )
                        },
                    )
                    .when(
                        self.session
                            .as_ref()
                            .is_some_and(|s| s.mode == SessionMode::B2bAssessment),
                        |row| {
                            row.child(
                                div()
                                    .px(space::S2)
                                    .py(px(2.))
                                    .rounded(radius::SM)
                                    .border_1()
                                    .border_color(colors::accent())
                                    .bg(colors::accent_tint())
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .text_size(type_scale::META)
                                    .text_color(colors::text_primary())
                                    .child("Proctored Exam"),
                            )
                        },
                    )
                    .child(vertical_divider(14.))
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
                            .on_click(cx.listener(|this, _, _, cx| {
                                let cb = this.on_sign_out.clone();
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

        let secondary_btn = ButtonCustomVariant::new(cx)
            .color(colors::bg_elevated())
            .foreground(colors::text_primary())
            .hover(colors::bg_hover())
            .active(colors::border_subtle());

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
        let builder_label = if self.custom_builder_open {
            "Custom Builder ▴"
        } else {
            "Custom Builder ▾"
        };

        let builder_toggle = Button::new("toggle-custom-builder")
            .small()
            .rounded(radius::SM)
            .border_1()
            .border_color(if self.custom_builder_open {
                colors::accent()
            } else {
                colors::border_subtle()
            })
            .disabled(busy)
            .label(builder_label)
            .on_click(cx.listener(|this, _, window, cx| {
                let opening = !this.custom_builder_open;
                if opening {
                    let existing_custom_title =
                        this.custom_title_input.read(cx).value().trim().to_string();
                    let search_q = this.topic_filter_input.read(cx).value().trim().to_string();
                    if existing_custom_title.is_empty() && !search_q.is_empty() {
                        this.custom_title_input.update(cx, |s, cx| {
                            s.set_value(search_q, window, cx);
                        });
                    }
                }
                this.custom_builder_open = opening;
                cx.notify();
            }));

        div()
            .v_flex()
            .w_full()
            .max_w(px(980.))
            .mx_auto()
            .gap(space::S3)
            .child(
                // Compact generation controls bar with Search + Select dropdowns + Custom Builder toggle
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
                            .flex_wrap()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(220.))
                                    .child(Input::new(&self.topic_filter_input).small()),
                            )
                            .child(
                                div().w(px(142.)).child(
                                    Select::new(&self.language_select)
                                        .small()
                                        .title_prefix("Lang: ")
                                        .disabled(busy),
                                ),
                            )
                            .child(
                                div().w(px(124.)).child(
                                    Select::new(&self.difficulty_select)
                                        .small()
                                        .title_prefix("Lvl: ")
                                        .disabled(busy),
                                ),
                            )
                            .child(
                                div().w(px(186.)).child(
                                    Select::new(&self.cli_select)
                                        .small()
                                        .title_prefix("CLI: ")
                                        .disabled(busy),
                                ),
                            )
                            .child(if self.custom_builder_open {
                                builder_toggle.custom(active_chip)
                            } else {
                                builder_toggle.custom(secondary_btn)
                            }),
                    )
                    .when(self.custom_builder_open, |panel| {
                        panel.child(self.render_custom_builder_dropdown(busy, cx))
                    }),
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
                                .h_flex()
                                .justify_between()
                                .items_center()
                                .p(space::S4)
                                .gap(space::S3)
                                .child(
                                    div()
                                        .text_size(type_scale::BODY)
                                        .text_color(colors::text_secondary())
                                        .child("No matching built-in topics. Open `Custom Builder` to craft a concrete problem spec."),
                                )
                                .child(
                                    Button::new("open-builder-empty-state")
                                        .small()
                                        .primary()
                                        .rounded(radius::SM)
                                        .disabled(busy)
                                        .label("Configure Custom Problem")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            let q = this
                                                .topic_filter_input
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_string();
                                            if !q.is_empty() {
                                                this.custom_title_input.update(cx, |s, cx| {
                                                    s.set_value(q, window, cx);
                                                });
                                            }
                                            this.custom_builder_open = true;
                                            cx.notify();
                                        })),
                                ),
                        )
                    })
                    .children(filtered_topics.into_iter().enumerate().map(|(ix, topic)| {
                        self.render_topic_row(topic, ix == 0, busy, cx)
                    })),
            )
    }

    fn render_custom_builder_dropdown(
        &self,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active_chip = ButtonCustomVariant::new(cx)
            .color(colors::accent_tint())
            .foreground(colors::text_primary())
            .hover(colors::accent_tint())
            .active(colors::accent_tint());

        let has_title = !self.custom_title_input.read(cx).value().trim().is_empty()
            || !self.topic_filter_input.read(cx).value().trim().is_empty();
        let lang = self.selected_language(cx);
        let diff = self.selected_difficulty(cx);
        let domain = self.selected_domain(cx);
        let time_mins = self.selected_time_minutes(cx);
        let invariant_count = self.selected_focus_areas.len();
        let arch_label = match self.selected_archetype(cx) {
            ProblemArchetype::Concurrency => "concurrency",
            ProblemArchetype::Idempotency => "idempotency",
            ProblemArchetype::PerformanceRegression => "performance",
            ProblemArchetype::ContractExtension => "contract",
        };

        div()
            .v_flex()
            .w_full()
            .p(space::S3)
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
                    .gap(space::S2)
                    .child(
                        div()
                            .v_flex()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(type_scale::SECTION_HEADER)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(colors::text_primary())
                                    .child("Custom Problem Specification"),
                            )
                            .child(
                                div()
                                    .text_size(type_scale::META)
                                    .text_color(colors::text_secondary())
                                    .child("Structured constraints injected directly into `.cobalt-scaffold.md` for higher-precision local AI problem generation."),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap(space::S1)
                            .items_center()
                            .child(
                                Button::new("custom-builder-reset")
                                    .xsmall()
                                    .ghost()
                                    .rounded(radius::SM)
                                    .disabled(busy)
                                    .label("Reset")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.reset_custom_builder(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("custom-builder-close")
                                    .xsmall()
                                    .ghost()
                                    .rounded(radius::SM)
                                    .label("Close")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.custom_builder_open = false;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .v_flex()
                    .gap(space::S1)
                    .child(builder_field_label("PROBLEM TITLE", cx))
                    .child(Input::new(&self.custom_title_input).small()),
            )
            .child(
                div()
                    .h_flex()
                    .w_full()
                    .gap(space::S2)
                    .flex_wrap()
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_w(px(190.))
                            .gap(space::S1)
                            .child(builder_field_label("ARCHETYPE", cx))
                            .child(
                                Select::new(&self.archetype_select)
                                    .small()
                                    .w_full()
                                    .disabled(busy),
                            ),
                    )
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_w(px(210.))
                            .gap(space::S1)
                            .child(builder_field_label("DOMAIN / SUBSYSTEM", cx))
                            .child(
                                Select::new(&self.domain_select)
                                    .small()
                                    .w_full()
                                    .disabled(busy),
                            ),
                    )
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_w(px(230.))
                            .gap(space::S1)
                            .child(builder_field_label("REPO STRUCTURE", cx))
                            .child(
                                Select::new(&self.repo_shape_select)
                                    .small()
                                    .w_full()
                                    .menu_width(px(360.))
                                    .disabled(busy),
                            ),
                    )
                    .child(
                        div()
                            .v_flex()
                            .w(px(110.))
                            .gap(space::S1)
                            .child(builder_field_label("TIME LIMIT", cx))
                            .child(
                                Select::new(&self.time_select)
                                    .small()
                                    .w_full()
                                    .disabled(busy),
                            ),
                    ),
            )
            .child(
                div()
                    .v_flex()
                    .w_full()
                    .gap(space::S1)
                    .child(builder_field_label("PRIMARY FAILURE MODE / STARTER GAP", cx))
                    .child(
                        Select::new(&self.failure_mode_select)
                            .small()
                            .w_full()
                            .disabled(busy),
                    ),
            )
            .child(
                div()
                    .v_flex()
                    .w_full()
                    .gap(space::S1)
                    .child(builder_field_label(
                        "INVARIANTS & TEST FOCUS (SELECT MULTIPLE)",
                        cx,
                    ))
                    .child(
                        div()
                            .h_flex()
                            .w_full()
                            .gap(space::S1)
                            .flex_wrap()
                            .children(CUSTOM_FOCUS_AREAS.iter().enumerate().map(|(idx, area)| {
                                let is_sel =
                                    self.selected_focus_areas.iter().any(|a| a == area);
                                let area_val = (*area).to_string();
                                let label = if is_sel {
                                    format!("✓ {area}")
                                } else {
                                    (*area).to_string()
                                };
                                let btn = Button::new(SharedString::from(format!(
                                    "focus-area-{idx}"
                                )))
                                .xsmall()
                                .rounded(radius::SM)
                                .border_1()
                                .border_color(if is_sel {
                                    colors::accent()
                                } else {
                                    colors::border_subtle()
                                })
                                .disabled(busy)
                                .label(label)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(pos) = this
                                        .selected_focus_areas
                                        .iter()
                                        .position(|a| a == &area_val)
                                    {
                                        this.selected_focus_areas.remove(pos);
                                    } else {
                                        this.selected_focus_areas.push(area_val.clone());
                                    }
                                    cx.notify();
                                }));
                                if is_sel {
                                    btn.custom(active_chip)
                                } else {
                                    btn.ghost()
                                }
                            })),
                    ),
            )
            .child(
                div()
                    .v_flex()
                    .w_full()
                    .gap(space::S1)
                    .child(builder_field_label(
                        "SCENARIO, ENTITIES, SIGNATURES & EDGE CASES",
                        cx,
                    ))
                    .child(Textarea::new(&self.custom_scenario_input).small().h(px(84.))),
            )
            .child(
                div()
                    .h_flex()
                    .w_full()
                    .pt(space::S1)
                    .justify_between()
                    .items_center()
                    .gap(space::S2)
                    .border_t_1()
                    .border_color(colors::border_subtle())
                    .child(
                        div()
                            .font_family(cx.theme().mono_font_family.clone())
                            .font_features(type_scale::tabular_nums())
                            .text_size(type_scale::META)
                            .text_color(colors::text_muted())
                            .child(format!(
                                "{domain} · {arch_label} · {invariant_count} invariants · {time_mins}m · {lang}/{diff}"
                            )),
                    )
                    .child(
                        Button::new("scaffold-custom-problem")
                            .small()
                            .primary()
                            .rounded(radius::SM)
                            .disabled(busy || !has_title)
                            .label("Scaffold Custom Problem")
                            .on_click(cx.listener(|this, _, window, cx| {
                                if let Some(topic) = this.build_custom_topic(cx) {
                                    this.handle_scaffold_topic(topic, window, cx);
                                }
                            })),
                    ),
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
        let customize_id = SharedString::from(format!("customize-btn-{}", topic.slug));
        let btn_id = SharedString::from(format!("scaffold-btn-{}", topic.slug));
        let topic_for_customize = topic.clone();
        let topic_for_click = topic.clone();

        let secondary_btn = ButtonCustomVariant::new(cx)
            .color(colors::bg_elevated())
            .foreground(colors::text_primary())
            .hover(colors::bg_hover())
            .active(colors::border_subtle());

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
                div()
                    .h_flex()
                    .flex_shrink_0()
                    .gap(space::S2)
                    .items_center()
                    .child(
                        Button::new(customize_id)
                            .small()
                            .custom(secondary_btn)
                            .rounded(radius::SM)
                            .border_1()
                            .border_color(colors::border_subtle())
                            .disabled(busy)
                            .label("Customize")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.prefill_from_topic(&topic_for_customize, window, cx);
                            })),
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
                    ),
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

fn builder_field_label(label: &'static str, cx: &App) -> Div {
    div()
        .font_family(cx.theme().mono_font_family.clone())
        .text_size(type_scale::META)
        .text_color(colors::text_muted())
        .child(label)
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

impl CatalogView {
    fn render_consent_modal(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pending = self.pending_launch.clone()?;
        let is_b2b = self
            .session
            .as_ref()
            .is_some_and(|s| s.mode == SessionMode::B2bAssessment);
        let perm = self
            .permission_status
            .clone()
            .unwrap_or(ProctorPermissionStatus {
                screen_recording_granted: false,
                camera_permission_granted: false,
                can_prompt: false,
                platform_note: String::new(),
            });

        let secondary_btn = ButtonCustomVariant::new(cx)
            .color(colors::bg_workspace())
            .foreground(colors::text_primary())
            .hover(colors::bg_hover())
            .active(colors::border_subtle());

        let snapshot_toggle_variant = ButtonCustomVariant::new(cx)
            .color(if self.consent_screenshots {
                colors::accent_tint()
            } else {
                colors::bg_workspace()
            })
            .foreground(colors::text_primary())
            .hover(colors::bg_hover())
            .active(colors::border_subtle());

        Some(
            div()
                .id("proctor-consent-backdrop")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(0x000000A8))
                .p(space::S5)
                .child(
                    div()
                        .v_flex()
                        .w_full()
                        .max_w(px(520.))
                        .p(space::S5)
                        .gap(space::S3)
                        .rounded(radius::MD)
                        .bg(colors::bg_elevated())
                        .border_1()
                        .border_color(colors::border_focus())
                        .child(
                            div()
                                .v_flex()
                                .gap(space::S1)
                                .child(
                                    div()
                                        .text_size(type_scale::SECTION_HEADER)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(colors::text_primary())
                                        .child(if is_b2b {
                                            "Employer Assessment Proctoring Consent"
                                        } else {
                                            "Self-Proctoring Session Consent"
                                        }),
                                )
                                .child(
                                    div()
                                        .text_size(type_scale::CONTROL)
                                        .text_color(colors::text_secondary())
                                        .child("Cobalt records only explicit session integrity telemetry while this workspace is open:"),
                                ),
                        )
                        .child(
                            div()
                                .v_flex()
                                .p(space::S3)
                                .gap(space::S1)
                                .rounded(radius::SM)
                                .bg(colors::bg_workspace())
                                .border_1()
                                .border_color(colors::border_subtle())
                                .text_size(type_scale::CONTROL)
                                .text_color(colors::text_secondary())
                                .child("• Active application & window title metadata")
                                .child("• Connected display count & running process names")
                                .child("• Periodic low-FPS screen snapshots (stored in Neon Object Storage)")
                                .child("• Real-time UI warnings + flagged session log entries on anomalies"),
                        )
                        .child(
                            div()
                                .h_flex()
                                .justify_between()
                                .items_center()
                                .gap(space::S2)
                                .p(space::S2)
                                .rounded(radius::SM)
                                .bg(colors::bg_workspace())
                                .border_1()
                                .border_color(colors::border_subtle())
                                .child(
                                    div()
                                        .v_flex()
                                        .flex_1()
                                        .gap(px(2.))
                                        .child(
                                            div()
                                                .h_flex()
                                                .gap(space::S2)
                                                .items_center()
                                                .child(
                                                    div()
                                                        .size(px(6.))
                                                        .rounded_full()
                                                        .bg(if perm.screen_recording_granted {
                                                            colors::pass()
                                                        } else {
                                                            colors::warning()
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(type_scale::CONTROL)
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(colors::text_primary())
                                                        .child(if perm.screen_recording_granted {
                                                            "Screen Recording: Granted"
                                                        } else {
                                                            "Screen Recording: Permission Needed"
                                                        }),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_size(type_scale::META)
                                                .text_color(colors::text_muted())
                                                .child(perm.platform_note),
                                        ),
                                )
                                .when(!perm.screen_recording_granted && perm.can_prompt, |row| {
                                    row.child(
                                        Button::new("grant-screen-recording")
                                            .xsmall()
                                            .custom(secondary_btn)
                                            .rounded(radius::SM)
                                            .border_1()
                                            .border_color(colors::border_subtle())
                                            .label("Grant Access")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.permission_status = Some(
                                                    this.catalog_handler
                                                        .request_proctor_permission(),
                                                );
                                                cx.notify();
                                            })),
                                    )
                                }),
                        )
                        .when(!is_b2b, |modal| {
                            modal.child(
                                div()
                                    .h_flex()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(type_scale::CONTROL)
                                            .text_color(colors::text_secondary())
                                            .child("Include low-FPS screen snapshots"),
                                    )
                                    .child(
                                        Button::new("toggle-consent-snapshots")
                                            .xsmall()
                                            .custom(snapshot_toggle_variant)
                                            .rounded(radius::SM)
                                            .border_1()
                                            .border_color(if self.consent_screenshots {
                                                colors::accent()
                                            } else {
                                                colors::border_subtle()
                                            })
                                            .label(if self.consent_screenshots {
                                                "Snapshots: On"
                                            } else {
                                                "Snapshots: Off"
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.consent_screenshots =
                                                    !this.consent_screenshots;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("toggle-consent-camera")
                                            .xsmall()
                                            .custom(snapshot_toggle_variant)
                                            .rounded(radius::SM)
                                            .border_1()
                                            .border_color(if self.consent_camera {
                                                colors::accent()
                                            } else {
                                                colors::border_subtle()
                                            })
                                            .label(if self.consent_camera {
                                                "Camera: On"
                                            } else {
                                                "Camera: Off"
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.consent_camera = !this.consent_camera;
                                                cx.notify();
                                            })),
                                    ),
                            )
                        })
                        .child(
                            div()
                                .h_flex()
                                .justify_end()
                                .gap(space::S2)
                                .pt(space::S1)
                                .child(
                                    Button::new("consent-cancel")
                                        .small()
                                        .custom(secondary_btn)
                                        .rounded(radius::SM)
                                        .border_1()
                                        .border_color(colors::border_subtle())
                                        .label("Cancel")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.pending_launch = None;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("consent-accept")
                                        .small()
                                        .primary()
                                        .rounded(radius::SM)
                                        .label("I Consent & Start Session")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let mode = this
                                                .session
                                                .as_ref()
                                                .map(|s| s.mode)
                                                .unwrap_or(SessionMode::B2cPractice);
                                            let capture = is_b2b || this.consent_screenshots;
                                            let capture_camera = is_b2b || this.consent_camera;
                                            let granted = this
                                                .permission_status
                                                .as_ref()
                                                .is_some_and(|p| p.screen_recording_granted);
                                            let cam_granted = this
                                                .permission_status
                                                .as_ref()
                                                .is_some_and(|p| p.camera_permission_granted);
                                            let consent = ProctorConsentRecord {
                                                consented: true,
                                                consented_at: Utc::now(),
                                                mode,
                                                capture_screenshots: capture,
                                                screen_recording_granted: granted,
                                                capture_camera,
                                                camera_permission_granted: cam_granted,
                                            };
                                            this.pending_launch = None;
                                            match pending.clone() {
                                                PendingLaunchAction::ScaffoldTopic(topic) => {
                                                    this.execute_scaffold_topic(
                                                        topic,
                                                        Some(consent),
                                                        window,
                                                        cx,
                                                    );
                                                }
                                                PendingLaunchAction::OpenSaved {
                                                    workspace_id,
                                                    title,
                                                    kind,
                                                } => {
                                                    this.execute_open_archived(
                                                        workspace_id,
                                                        title,
                                                        kind,
                                                        Some(consent),
                                                        window,
                                                        cx,
                                                    );
                                                }
                                            }
                                        })),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }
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
            .relative()
            .size_full()
            .bg(colors::bg_chrome())
            .text_color(colors::text_primary())
            .child(self.render_header(cx))
            .child(self.render_tabs_bar(cx))
            .child(
                div()
                    .id("catalog-scroll-area")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .p(space::S5)
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll_handle)
                    .vertical_scrollbar(&self.scroll_handle)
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
            .when_some(self.render_consent_modal(cx), |root, modal| {
                root.child(modal)
            })
    }
}
