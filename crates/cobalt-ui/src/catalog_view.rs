//! Dark-themed Problem Catalog screen listing multi-language repo-scale
//! problems from the Control Plane and hydrating MinIO bundles on launch.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use cobalt_protocol::{AuthSession, ProblemArchetype, ProblemSummary, SessionMode};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    label::Label,
    scroll::ScrollableElement as _,
    ActiveTheme as _, Disableable as _, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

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
                        let cb = this.on_open_workspace.clone();
                        cx.defer(move |cx| {
                            // Hand off on next frame; WorkspaceView update handles editor sync.
                            let _ = &cb;
                            let _ = cx;
                        });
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
                    SessionMode::B2cPractice => "B2C Practice",
                    SessionMode::B2bAssessment => "B2B Assessment",
                };
                (mode, s.user.display_name.clone())
            }
            None => ("Guest", "Not signed in".to_string()),
        };

        div()
            .h_flex()
            .w_full()
            .h(px(48.))
            .px_4()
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
                    .gap_3()
                    .items_center()
                    .overflow_hidden()
                    .child(Label::new("Cobalt — Problem Catalog"))
                    .child(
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
                            .text_color(cx.theme().muted_foreground)
                            .child(mode_label),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .flex_shrink_0()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .mr_2()
                            .child(user_label),
                    )
                    .child(
                        Button::new("refresh-catalog")
                            .label("Refresh")
                            .disabled(self.loading || self.starting_slug.is_some())
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(session) = this.session.clone() {
                                    this.refresh_for_session(session, cx);
                                }
                            })),
                    )
                    .child(Button::new("catalog-sign-out").label("Sign Out").on_click(
                        cx.listener(|this, _, _, cx| {
                            let cb = this.on_sign_out.clone();
                            cx.defer(move |cx| (cb)(cx));
                        }),
                    )),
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

    fn render_problem_card(
        &self,
        problem: &ProblemSummary,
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

        let language_pills: Vec<_> = if problem.available_languages.is_empty() {
            vec![selected_language.clone()]
        } else {
            problem
                .available_languages
                .iter()
                .map(|opt| opt.language.clone())
                .collect()
        };

        let problem_clone = problem.clone();
        let start_language = selected_language.clone();
        let btn_id = format!("start-{}", problem.slug);

        div()
            .h_flex()
            .w_full()
            .p_5()
            .justify_between()
            .items_center()
            .gap_4()
            .rounded_lg()
            .bg(cx.theme().secondary)
            .border_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .v_flex()
                    .gap_2()
                    .child(
                        div()
                            .h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .text_base()
                                    .font_semibold()
                                    .child(problem.title.clone()),
                            )
                            .child(badge(archetype_label, cx))
                            .child(badge(&problem.difficulty, cx)),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Language:"),
                            )
                            .children(language_pills.into_iter().map(|lang| {
                                let is_selected = lang == selected_language;
                                let pill_id = format!("lang-{}-{}", problem.slug, lang);
                                let prob_slug = problem.slug.clone();
                                let lang_value = lang.clone();
                                Button::new(SharedString::from(pill_id))
                                    .label(lang)
                                    .when(is_selected, |b| b.primary())
                                    .disabled(busy)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.selected_languages
                                            .insert(prob_slug.clone(), lang_value.clone());
                                        cx.notify();
                                    }))
                            })),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "{} • {} • v{} • {} min • sandbox {}",
                                problem.slug,
                                selected_language,
                                display_version,
                                display_time_limit,
                                display_runtime
                            )),
                    ),
            )
            .child(
                Button::new(SharedString::from(btn_id))
                    .primary()
                    .disabled(busy)
                    .label(if is_starting {
                        "Hydrating Bundle..."
                    } else {
                        "Start Problem"
                    })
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

fn badge(text: &str, cx: &App) -> impl IntoElement {
    div()
        .px_2()
        .py_0p5()
        .rounded_sm()
        .bg(cx.theme().muted)
        .border_1()
        .border_color(cx.theme().border)
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text.to_string())
}

impl Render for CatalogView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let error_banner = self.error_message.as_ref().map(|msg| {
            div()
                .w_full()
                .px_4()
                .py_3()
                .rounded_md()
                .border_1()
                .border_color(cx.theme().danger)
                .bg(cx.theme().muted)
                .text_xs()
                .text_color(cx.theme().danger)
                .child(msg.clone())
        });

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
                    .p_6()
                    .overflow_y_scrollbar()
                    .child(
                        div()
                            .v_flex()
                            .w_full()
                            .max_w(px(960.))
                            .mx_auto()
                            .gap_4()
                            .child(
                                div()
                                    .v_flex()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_lg()
                                            .font_semibold()
                                            .child("Select an Assessment Problem"),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(
                                                "Bundles are fetched from MinIO, SHA-256 verified, and hydrated into an isolated local Git workspace.",
                                            ),
                                    ),
                            )
                            .when_some(error_banner, |el, b| el.child(b))
                            .when(self.loading, |el| {
                                el.child(
                                    div()
                                        .p_6()
                                        .rounded_lg()
                                        .bg(cx.theme().secondary)
                                        .border_1()
                                        .border_color(cx.theme().border)
                                        .text_sm()
                                        .text_color(cx.theme().muted_foreground)
                                        .child("Loading problem catalog..."),
                                )
                            })
                            .when(!self.loading && self.problems.is_empty() && self.error_message.is_none(), |el| {
                                el.child(
                                    div()
                                        .p_6()
                                        .rounded_lg()
                                        .bg(cx.theme().secondary)
                                        .border_1()
                                        .border_color(cx.theme().border)
                                        .text_sm()
                                        .text_color(cx.theme().muted_foreground)
                                        .child("No published problems found yet. Add problem bundles under ./problems and restart cobalt-control-plane."),
                                )
                            })
                            .children(
                                self.problems
                                    .iter()
                                    .map(|p| self.render_problem_card(p, cx)),
                            ),
                    ),
            )
    }
}
