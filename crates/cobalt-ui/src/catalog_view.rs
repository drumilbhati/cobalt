//! Minimal dark-mode Problem Catalog listing multi-language repo-scale
//! problems from the Control Plane and hydrating MinIO bundles on launch.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use cobalt_protocol::{AuthSession, ProblemArchetype, ProblemSummary, SessionMode};
use gpui_kit::component::{
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    scroll::ScrollableElement as _,
    ActiveTheme as _, Disableable as _, Sizable as _, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::{
    colors, layout, periodic_tile_mark, radius, space, type_scale, vertical_divider,
};
use crate::{CatalogHandler, WorkspaceViewModel};

type OpenWorkspaceCallback = Rc<dyn Fn(WorkspaceViewModel, &mut Window, &mut App)>;
type SignOutCallback = Rc<dyn Fn(&mut App)>;

pub struct CatalogView {
    catalog_handler: Arc<dyn CatalogHandler>,
    session: Option<AuthSession>,
    problems: Vec<ProblemSummary>,
    selected_languages: HashMap<String, String>,
    loading: bool,
    starting_slug: Option<String>,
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
        cx: &mut Context<Self>,
    ) -> Self {
        let mut view = Self {
            catalog_handler,
            session: initial_session.clone(),
            problems: Vec::new(),
            selected_languages: HashMap::new(),
            loading: false,
            starting_slug: None,
            error_message: None,
            _task: None,
            on_open_workspace,
            on_sign_out,
        };
        if let Some(session) = initial_session {
            view.refresh_for_session(session, cx);
        }
        view
    }

    pub fn set_session_and_refresh(
        &mut self,
        session: Option<AuthSession>,
        cx: &mut Context<Self>,
    ) {
        self.session = session.clone();
        self.problems.clear();
        self.error_message = None;
        self.starting_slug = None;
        if let Some(s) = session {
            self.refresh_for_session(s, cx);
        } else {
            cx.notify();
        }
    }

    fn refresh_for_session(&mut self, session: AuthSession, cx: &mut Context<Self>) {
        self.loading = true;
        self.error_message = None;
        cx.notify();

        let handler = self.catalog_handler.clone();
        let token = session.access_token;
        self._task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { handler.list_problems(&token) })
                .await;

            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                match result {
                    Ok(problems) => this.problems = problems,
                    Err(err) => this.error_message = Some(err),
                }
                cx.notify();
            });
        }));
    }

    fn handle_start_problem(
        &mut self,
        problem: ProblemSummary,
        language: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.session.clone() else {
            return;
        };
        if self.starting_slug.is_some() {
            return;
        }
        self.starting_slug = Some(problem.slug.clone());
        self.error_message = None;
        cx.notify();

        let handler = self.catalog_handler.clone();
        let token = session.access_token;
        self._task = Some(cx.spawn_in(window, async move |this, window| {
            let result = window
                .background_executor()
                .spawn(async move { handler.start_problem(&token, problem, language) })
                .await;

            let _ = this.update_in(window, |this, window, cx| {
                this.starting_slug = None;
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
                            .child("Problem Catalog"),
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
                        Button::new("refresh-catalog")
                            .xsmall()
                            .ghost()
                            .rounded(radius::SM)
                            .label("Refresh")
                            .disabled(self.loading || self.starting_slug.is_some())
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(session) = this.session.clone() {
                                    this.refresh_for_session(session, cx);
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

    fn selected_language_for(&self, problem: &ProblemSummary) -> String {
        if let Some(selected) = self.selected_languages.get(&problem.slug) {
            if problem.available_languages.is_empty()
                || problem
                    .available_languages
                    .iter()
                    .any(|opt| opt.language == *selected)
            {
                return selected.clone();
            }
        }
        if problem
            .available_languages
            .iter()
            .any(|opt| opt.language == problem.primary_language)
        {
            return problem.primary_language.clone();
        }
        problem
            .available_languages
            .first()
            .map(|opt| opt.language.clone())
            .unwrap_or_else(|| problem.primary_language.clone())
    }

    fn render_problem_row(
        &self,
        problem: &ProblemSummary,
        is_first: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let archetype_label = match problem.archetype {
            ProblemArchetype::Concurrency => "Concurrency",
            ProblemArchetype::Idempotency => "Idempotency",
            ProblemArchetype::PerformanceRegression => "Performance",
            ProblemArchetype::ContractExtension => "Contract Extension",
        };
        let is_starting = self.starting_slug.as_deref() == Some(problem.slug.as_str());
        let busy = self.starting_slug.is_some();
        let selected_language = self.selected_language_for(problem);
        let active_variant = problem
            .available_languages
            .iter()
            .find(|opt| opt.language == selected_language);
        let display_version = active_variant
            .map(|v| v.latest_version.as_str())
            .unwrap_or(problem.latest_version.as_str());
        let display_time_limit = active_variant
            .map(|v| v.time_limit_minutes)
            .unwrap_or(problem.time_limit_minutes);
        let display_runtime = active_variant
            .map(|v| v.runtime_image.as_str())
            .unwrap_or(problem.runtime_image.as_str());

        let language_options: Vec<_> = if problem.available_languages.is_empty() {
            vec![selected_language.clone()]
        } else {
            problem
                .available_languages
                .iter()
                .map(|opt| opt.language.clone())
                .collect()
        };

        let active_lang_style = ButtonCustomVariant::new(cx)
            .color(colors::accent_tint())
            .foreground(colors::text_primary())
            .hover(colors::accent_tint())
            .active(colors::accent_tint());

        let problem_clone = problem.clone();
        let start_language = selected_language.clone();
        let btn_id = format!("start-{}", problem.slug);
        let row_id = format!("problem-row-{}", problem.slug);

        div()
            .id(SharedString::from(row_id))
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
                            .child(
                                div()
                                    .text_size(type_scale::SECTION_HEADER)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(colors::text_primary())
                                    .child(problem.title.clone()),
                            )
                            .child(
                                div()
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .text_size(type_scale::META)
                                    .text_color(colors::text_muted())
                                    .child(format!("{archetype_label} · {}", problem.difficulty)),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap(space::S1)
                            .items_center()
                            .flex_wrap()
                            .children(language_options.into_iter().map(|lang| {
                                let is_selected = lang == selected_language;
                                let pill_id = format!("lang-{}-{}", problem.slug, lang);
                                let prob_slug = problem.slug.clone();
                                let lang_value = lang.clone();
                                let btn = Button::new(SharedString::from(pill_id))
                                    .xsmall()
                                    .rounded(radius::SM)
                                    .label(lang)
                                    .disabled(busy)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.selected_languages
                                            .insert(prob_slug.clone(), lang_value.clone());
                                        cx.notify();
                                    }));
                                if is_selected {
                                    btn.custom(active_lang_style)
                                } else {
                                    btn.ghost()
                                }
                            }))
                            .child(
                                div()
                                    .pl(space::S2)
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .font_features(type_scale::tabular_nums())
                                    .text_size(type_scale::META)
                                    .text_color(colors::text_muted())
                                    .child(format!(
                                        "{} · v{} · {}m · {}",
                                        problem.slug,
                                        display_version,
                                        display_time_limit,
                                        display_runtime
                                    )),
                            ),
                    ),
            )
            .child(
                Button::new(SharedString::from(btn_id))
                    .small()
                    .primary()
                    .rounded(radius::SM)
                    .disabled(busy)
                    .label(if is_starting { "Opening..." } else { "Open" })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.handle_start_problem(
                            problem_clone.clone(),
                            start_language.clone(),
                            window,
                            cx,
                        );
                    })),
            )
    }
}

impl Render for CatalogView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let error_banner = self.error_message.as_ref().map(|msg| {
            div()
                .w_full()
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

        let has_problems = !self.loading && !self.problems.is_empty();

        div()
            .v_flex()
            .size_full()
            .bg(colors::bg_chrome())
            .text_color(colors::text_primary())
            .child(self.render_header(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .p(space::S6)
                    .overflow_y_scrollbar()
                    .child(
                        div()
                            .v_flex()
                            .w_full()
                            .max_w(px(920.))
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
                                            .child("Assessment Workspaces"),
                                    )
                                    .child(
                                        div()
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .font_features(type_scale::tabular_nums())
                                            .text_size(type_scale::META)
                                            .text_color(colors::text_muted())
                                            .child(format!("{} available", self.problems.len())),
                                    ),
                            )
                            .when_some(error_banner, |el, b| el.child(b))
                            .when(self.loading, |el| {
                                el.child(
                                    div()
                                        .p(space::S4)
                                        .rounded(radius::MD)
                                        .bg(colors::bg_workspace())
                                        .border_1()
                                        .border_color(colors::border_subtle())
                                        .text_size(type_scale::BODY)
                                        .text_color(colors::text_secondary())
                                        .child("Loading catalog..."),
                                )
                            })
                            .when(
                                !self.loading
                                    && self.problems.is_empty()
                                    && self.error_message.is_none(),
                                |el| {
                                    el.child(
                                        div()
                                            .p(space::S4)
                                            .rounded(radius::MD)
                                            .bg(colors::bg_workspace())
                                            .border_1()
                                            .border_color(colors::border_subtle())
                                            .text_size(type_scale::BODY)
                                            .text_color(colors::text_secondary())
                                            .child(
                                                "No published problems found. Seed MinIO bundles via cobalt-control-plane.",
                                            ),
                                    )
                                },
                            )
                            .when(has_problems, |el| {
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
                                            self.problems.iter().enumerate().map(|(ix, p)| {
                                                self.render_problem_row(p, ix == 0, cx)
                                            }),
                                        ),
                                )
                            }),
                    ),
            )
    }
}
