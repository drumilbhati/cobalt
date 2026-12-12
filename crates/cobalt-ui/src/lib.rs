//! Thin UI isolation wrapper over `gpui-kit` (ADR 0001).
//!
//! All direct `gpui-kit` / `gpui` imports live strictly inside this crate so
//! pre-1.0 upstream API churn never leaks into feature or domain crates.

use gpui_kit::component::{
    button::{Button, ButtonVariants},
    label::Label,
};
use gpui_kit::*;

/// Immutable view-model snapshot rendered by the Cobalt desktop shell.
#[derive(Debug, Clone)]
pub struct WorkspaceViewModel {
    pub problem_title: String,
    pub time_remaining_label: String,
    pub brief_markdown: String,
    pub files: Vec<String>,
    pub active_file: String,
    pub active_file_content: String,
    pub unified_diff: String,
    pub agent_transcript: Vec<String>,
    pub provenance_summary: String,
}

/// Root GPUI view for the Cobalt IDE & assessment shell.
pub struct CobaltShellView {
    model: WorkspaceViewModel,
    status_message: String,
}

impl CobaltShellView {
    pub fn new(model: WorkspaceViewModel) -> Self {
        Self {
            model,
            status_message: "Ready — ACP agent standby".to_string(),
        }
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .h_flex()
            .w_full()
            .px_4()
            .py_2()
            .justify_between()
            .items_center()
            .border_b_1()
            .child(
                div()
                    .h_flex()
                    .gap_3()
                    .items_center()
                    .child(Label::new(format!("Cobalt — {}", self.model.problem_title)))
                    .child(Label::new(format!(
                        "Time Remaining: {}",
                        self.model.time_remaining_label
                    ))),
            )
            .child(
                div()
                    .h_flex()
                    .gap_2()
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

    fn render_pane(title: &str, body: String) -> impl IntoElement {
        div()
            .v_flex()
            .flex_1()
            .p_3()
            .gap_2()
            .border_1()
            .child(Label::new(title.to_string()))
            .child(div().text_sm().child(body))
    }
}

impl Render for CobaltShellView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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

        div()
            .v_flex()
            .size_full()
            .child(self.render_header(cx))
            .child(
                div()
                    .h_flex()
                    .flex_1()
                    .gap_2()
                    .p_2()
                    .child(Self::render_pane(
                        "Problem Brief",
                        self.model.brief_markdown.clone(),
                    ))
                    .child(Self::render_pane(
                        &format!("Editor — {}", self.model.active_file),
                        self.model.active_file_content.clone(),
                    ))
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .gap_2()
                            .child(Self::render_pane("Local Agent (ACP)", agent_text))
                            .child(Self::render_pane("Split Diff vs. Base Commit", diff_text)),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .w_full()
                    .px_4()
                    .py_1()
                    .justify_between()
                    .border_t_1()
                    .child(Label::new(self.status_message.clone()))
                    .child(Label::new(self.model.provenance_summary.clone())),
            )
    }
}

/// Boots the native GPUI application window hosting the Cobalt shell.
pub fn run_desktop_app(initial_model: WorkspaceViewModel) {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            let model = initial_model.clone();
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|_| CobaltShellView::new(model))
            })
            .detach_and_log_err(cx);
        });
}
