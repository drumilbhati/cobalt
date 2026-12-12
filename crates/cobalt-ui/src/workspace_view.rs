//! Dark-themed IDE Workspace screen using `gpui-component` resizable splits,
//! Markdown `TextView`, `Editor`, and themed panels.

use std::rc::Rc;

use cobalt_protocol::{AuthSession, SessionMode};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    input::{Editor, EditorState},
    label::Label,
    resizable::{h_resizable, resizable_panel, v_resizable},
    scroll::ScrollableElement as _,
    text::TextView,
    theme::{Theme, ThemeMode},
    ActiveTheme as _, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::WorkspaceViewModel;

type SignOutCallback = Rc<dyn Fn(&mut App)>;
type BackToCatalogCallback = Rc<dyn Fn(&mut App)>;

pub struct WorkspaceView {
    model: WorkspaceViewModel,
    session: Option<AuthSession>,
    editor_state: Entity<EditorState>,
    status_message: String,
    is_dark: bool,
    on_back_to_catalog: BackToCatalogCallback,
    on_sign_out: SignOutCallback,
}

impl WorkspaceView {
    pub fn new(
        model: WorkspaceViewModel,
        session: Option<AuthSession>,
        on_back_to_catalog: BackToCatalogCallback,
        on_sign_out: SignOutCallback,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial_code = model.active_file_content.clone();
        let editor_state = cx.new(|cx| EditorState::new(window, cx).default_value(initial_code));

        Self {
            model,
            session,
            editor_state,
            status_message: "Ready — ACP agent standby".to_string(),
            is_dark: true,
            on_back_to_catalog,
            on_sign_out,
        }
    }

    pub fn load_model(
        &mut self,
        model: WorkspaceViewModel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let code = model.active_file_content.clone();
        self.model = model;
        self.editor_state
            .update(cx, |ed, cx| ed.set_value(code, window, cx));
        self.status_message = "Workspace hydrated — ready".to_string();
        cx.notify();
    }

    pub fn set_session(&mut self, session: Option<AuthSession>, cx: &mut Context<Self>) {
        self.session = session;
        self.status_message = "Authenticated — workspace ready".to_string();
        cx.notify();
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

        let theme_label = if self.is_dark { "Light" } else { "Dark" };

        div()
            .h_flex()
            .w_full()
            .h(px(48.))
            .px_4()
            .justify_between()
            .items_center()
            .bg(cx.theme().secondary)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .h_flex()
                    .gap_3()
                    .items_center()
                    .child(Label::new(format!("Cobalt — {}", self.model.problem_title)))
                    .when(!self.model.language.is_empty(), |row| {
                        row.child(
                            div()
                                .px_2()
                                .py_0p5()
                                .rounded_sm()
                                .bg(cx.theme().muted)
                                .border_1()
                                .border_color(cx.theme().border)
                                .text_xs()
                                .text_color(cx.theme().accent)
                                .child(self.model.language.clone()),
                        )
                    })
                    .child(
                        div()
                            .px_2()
                            .py_0p5()
                            .rounded_sm()
                            .bg(cx.theme().muted)
                            .border_1()
                            .border_color(cx.theme().border)
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(mode_label),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!("Time: {}", self.model.time_remaining_label)),
                    ),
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
                            .mr_2()
                            .child(user_label),
                    )
                    .child(
                        Button::new("toggle-theme")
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
                            .label("Catalog")
                            .on_click(cx.listener(|this, _, _, cx| {
                                let cb = this.on_back_to_catalog.clone();
                                cx.defer(move |cx| (cb)(cx));
                            })),
                    )
                    .child(
                        Button::new("sign-out")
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
                            .label("Run Public Tests")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.status_message =
                                    "Running local public tests (convenience only)...".into();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("submit-grading")
                            .primary()
                            .label("Submit for Grading")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.status_message =
                                    "Generating .patch & signing provenance log for submission..."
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
            .h(px(34.))
            .px_3()
            .items_center()
            .bg(cx.theme().secondary)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(div().text_xs().font_semibold().child(title.to_string()))
    }

    fn render_brief_panel(&self, cx: &App) -> impl IntoElement {
        div()
            .v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .bg(cx.theme().background)
            .child(Self::render_panel_header("Problem Brief", cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .p_4()
                    .overflow_y_scrollbar()
                    .child(TextView::markdown(
                        "problem-brief",
                        self.model.brief_markdown.clone(),
                    )),
            )
    }

    fn render_editor_panel(&self, cx: &App) -> impl IntoElement {
        div()
            .v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .bg(cx.theme().background)
            .child(Self::render_panel_header(
                &format!("Editor — {}", self.model.active_file),
                cx,
            ))
            .child(
                div().flex_1().min_h_0().overflow_hidden().child(
                    Editor::new(&self.editor_state)
                        .h(relative(1.))
                        .bordered(false),
                ),
            )
    }

    fn render_right_panels(&self, cx: &App) -> impl IntoElement {
        let diff_text = if self.model.unified_diff.trim().is_empty() {
            "No local changes relative to base commit yet.".to_string()
        } else {
            self.model.unified_diff.clone()
        };

        let agent_text = if self.model.agent_transcript.is_empty() {
            "No ACP turns yet. Send a prompt to your local agent.".to_string()
        } else {
            self.model.agent_transcript.join("\n")
        };

        v_resizable("cobalt-right-split")
            .child(
                resizable_panel().child(
                    div()
                        .v_flex()
                        .size_full()
                        .min_w_0()
                        .min_h_0()
                        .overflow_hidden()
                        .bg(cx.theme().background)
                        .child(Self::render_panel_header("Local Agent (ACP)", cx))
                        .child(
                            div()
                                .flex_1()
                                .min_h_0()
                                .p_3()
                                .overflow_y_scrollbar()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(agent_text),
                        ),
                ),
            )
            .child(
                resizable_panel().size(px(260.)).child(
                    div()
                        .v_flex()
                        .size_full()
                        .min_w_0()
                        .min_h_0()
                        .overflow_hidden()
                        .bg(cx.theme().background)
                        .child(Self::render_panel_header("Diff vs. Base Commit", cx))
                        .child(
                            div()
                                .flex_1()
                                .min_h_0()
                                .p_3()
                                .overflow_y_scrollbar()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(diff_text),
                        ),
                ),
            )
    }
}

impl Render for WorkspaceView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(self.render_header(cx))
            .child(
                div().flex_1().min_h_0().w_full().overflow_hidden().child(
                    h_resizable("cobalt-main-split")
                        .child(
                            resizable_panel()
                                .size(px(360.))
                                .size_range(px(240.)..px(560.))
                                .child(self.render_brief_panel(cx)),
                        )
                        .child(resizable_panel().child(self.render_editor_panel(cx)))
                        .child(
                            resizable_panel()
                                .size(px(380.))
                                .size_range(px(260.)..px(640.))
                                .child(self.render_right_panels(cx)),
                        ),
                ),
            )
            .child(
                div()
                    .h_flex()
                    .w_full()
                    .h(px(28.))
                    .px_4()
                    .justify_between()
                    .items_center()
                    .bg(cx.theme().secondary)
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(self.status_message.clone())
                    .child(self.model.provenance_summary.clone()),
            )
    }
}
