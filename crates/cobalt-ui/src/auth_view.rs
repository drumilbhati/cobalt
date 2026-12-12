//! Dark-themed Authentication screen supporting B2C OAuth (GitHub/Google)
//! and B2B single-use employer invite entry (ADR 0004).

use std::rc::Rc;
use std::sync::Arc;

use cobalt_protocol::{AuthSession, OAuthProvider};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    input::{Input, InputState},
    label::Label,
    ActiveTheme as _, Disableable as _, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::AuthHandler;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AuthTab {
    B2cPractice,
    B2bInvite,
}

type AuthenticatedCallback = Rc<dyn Fn(AuthSession, &mut App)>;

pub struct AuthView {
    auth_handler: Arc<dyn AuthHandler>,
    tab: AuthTab,
    invite_code_input: Entity<InputState>,
    candidate_name_input: Entity<InputState>,
    in_progress: Option<String>,
    error_message: Option<String>,
    _auth_task: Option<Task<()>>,
    on_authenticated: AuthenticatedCallback,
}

impl AuthView {
    pub fn new(
        auth_handler: Arc<dyn AuthHandler>,
        on_authenticated: AuthenticatedCallback,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let invite_code_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Invite code (e.g. COBALT-TEAM-2026)")
        });
        let candidate_name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Your full name (optional)"));

        Self {
            auth_handler,
            tab: AuthTab::B2cPractice,
            invite_code_input,
            candidate_name_input,
            in_progress: None,
            error_message: None,
            _auth_task: None,
            on_authenticated,
        }
    }

    fn run_auth_in_background<F>(&mut self, status: String, job: F, cx: &mut Context<Self>)
    where
        F: FnOnce(Arc<dyn AuthHandler>) -> Result<AuthSession, String> + Send + 'static,
    {
        if self.in_progress.is_some() {
            return;
        }
        self.error_message = None;
        self.in_progress = Some(status);
        cx.notify();

        let handler = self.auth_handler.clone();
        self._auth_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { job(handler) })
                .await;

            let _ = this.update(cx, |this, cx| {
                this.in_progress = None;
                match result {
                    Ok(session) => (this.on_authenticated)(session, cx),
                    Err(err) => {
                        this.error_message = Some(err);
                        cx.notify();
                    }
                }
            });
        }));
    }

    fn handle_oauth(&mut self, provider: OAuthProvider, cx: &mut Context<Self>) {
        let status = format!(
            "Waiting for {} sign-in in browser...",
            provider.display_name()
        );
        self.run_auth_in_background(status, move |handler| handler.sign_in_oauth(provider), cx);
    }

    fn handle_invite(&mut self, cx: &mut Context<Self>) {
        let code = self.invite_code_input.read(cx).value().to_string();
        let name_raw = self.candidate_name_input.read(cx).value().to_string();
        let candidate_name = if name_raw.trim().is_empty() {
            None
        } else {
            Some(name_raw)
        };

        self.run_auth_in_background(
            "Redeeming assessment invite...".to_string(),
            move |handler| handler.redeem_invite(code, candidate_name),
            cx,
        );
    }

    fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.in_progress.is_some();

        let b2c_btn = Button::new("tab-b2c")
            .label("Practice Sign-In (B2C)")
            .flex_1()
            .disabled(busy)
            .on_click(cx.listener(|this, _, _, cx| {
                this.tab = AuthTab::B2cPractice;
                this.error_message = None;
                cx.notify();
            }));
        let b2c_btn = if self.tab == AuthTab::B2cPractice {
            b2c_btn.primary()
        } else {
            b2c_btn.ghost()
        };

        let b2b_btn = Button::new("tab-b2b")
            .label("Employer Invite (B2B)")
            .flex_1()
            .disabled(busy)
            .on_click(cx.listener(|this, _, _, cx| {
                this.tab = AuthTab::B2bInvite;
                this.error_message = None;
                cx.notify();
            }));
        let b2b_btn = if self.tab == AuthTab::B2bInvite {
            b2b_btn.primary()
        } else {
            b2b_btn.ghost()
        };

        div()
            .h_flex()
            .w_full()
            .gap_2()
            .p_1()
            .rounded_md()
            .bg(cx.theme().muted)
            .child(b2c_btn)
            .child(b2b_btn)
    }

    fn render_b2c_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.in_progress.is_some();

        div()
            .v_flex()
            .w_full()
            .gap_3()
            .child(
                Button::new("oauth-github")
                    .primary()
                    .w_full()
                    .disabled(busy)
                    .label("Continue with GitHub")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.handle_oauth(OAuthProvider::GitHub, cx);
                    })),
            )
            .child(
                Button::new("oauth-google")
                    .w_full()
                    .disabled(busy)
                    .label("Continue with Google")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.handle_oauth(OAuthProvider::Google, cx);
                    })),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(self.auth_handler.backend_label()),
            )
    }

    fn render_b2b_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.in_progress.is_some();

        div()
            .v_flex()
            .w_full()
            .gap_3()
            .child(
                div()
                    .v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("Assessment Invite Code"),
                    )
                    .child(Input::new(&self.invite_code_input)),
            )
            .child(
                div()
                    .v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("Candidate Name"),
                    )
                    .child(Input::new(&self.candidate_name_input)),
            )
            .child(
                Button::new("redeem-invite")
                    .primary()
                    .w_full()
                    .disabled(busy)
                    .label("Enter Assessment")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.handle_invite(cx);
                    })),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(self.auth_handler.backend_label()),
            )
    }
}

impl Render for AuthView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status_banner = self.in_progress.as_ref().map(|msg| {
            div()
                .w_full()
                .px_3()
                .py_2()
                .rounded_md()
                .border_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().muted)
                .text_xs()
                .text_color(cx.theme().foreground)
                .child(msg.clone())
        });

        let error_banner = self.error_message.as_ref().map(|msg| {
            div()
                .w_full()
                .px_3()
                .py_2()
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
            .items_center()
            .justify_center()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .p_6()
            .child(
                div()
                    .v_flex()
                    .w(px(460.))
                    .gap_5()
                    .p_8()
                    .rounded_lg()
                    .bg(cx.theme().secondary)
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .v_flex()
                            .gap_1()
                            .child(div().text_xl().font_semibold().child("Cobalt"))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("AI-Assisted Coding Assessment Platform"),
                            ),
                    )
                    .child(self.render_tabs(cx))
                    .when_some(status_banner, |el, banner| el.child(banner))
                    .when_some(error_banner, |el, banner| el.child(banner))
                    .child(match self.tab {
                        AuthTab::B2cPractice => self.render_b2c_panel(cx).into_any_element(),
                        AuthTab::B2bInvite => self.render_b2b_panel(cx).into_any_element(),
                    })
                    .child(
                        div()
                            .pt_3()
                            .border_t_1()
                            .border_color(cx.theme().border)
                            .child(
                                Label::new(
                                    "BYO Local Agents: Claude Code, Codex, and agy-acp credentials never leave your machine.",
                                )
                                .text_xs()
                                .text_color(cx.theme().muted_foreground),
                            ),
                    ),
            )
    }
}
