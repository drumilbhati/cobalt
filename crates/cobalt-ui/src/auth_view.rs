//! Minimal dark-mode Authentication screen supporting B2C OAuth (GitHub/Google)
//! and B2B single-use employer invite entry (ADR 0004).

use std::rc::Rc;
use std::sync::Arc;

use cobalt_protocol::{AuthSession, OAuthProvider};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    input::{Input, InputState},
    Disableable as _, Sizable as _, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::{colors, periodic_tile_mark, radius, space, type_scale};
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
            cx.new(|cx| InputState::new(window, cx).placeholder("Candidate name (optional)"));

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
            .small()
            .rounded(radius::SM)
            .label("Practice (B2C)")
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
            .small()
            .rounded(radius::SM)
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
            .gap(space::S1)
            .p(space::S1)
            .rounded(radius::MD)
            .bg(colors::bg_chrome())
            .border_1()
            .border_color(colors::border_subtle())
            .child(b2c_btn)
            .child(b2b_btn)
    }

    fn render_b2c_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.in_progress.is_some();

        div()
            .v_flex()
            .w_full()
            .gap(space::S2)
            .child(
                Button::new("oauth-github")
                    .primary()
                    .rounded(radius::SM)
                    .w_full()
                    .disabled(busy)
                    .label("Continue with GitHub")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.handle_oauth(OAuthProvider::GitHub, cx);
                    })),
            )
            .child(
                Button::new("oauth-google")
                    .secondary()
                    .rounded(radius::SM)
                    .w_full()
                    .disabled(busy)
                    .label("Continue with Google")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.handle_oauth(OAuthProvider::Google, cx);
                    })),
            )
    }

    fn render_b2b_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.in_progress.is_some();

        div()
            .v_flex()
            .w_full()
            .gap(space::S3)
            .child(
                div()
                    .v_flex()
                    .gap(space::S1)
                    .child(
                        div()
                            .text_size(type_scale::CONTROL)
                            .text_color(colors::text_secondary())
                            .child("Assessment Invite Code"),
                    )
                    .child(Input::new(&self.invite_code_input)),
            )
            .child(
                div()
                    .v_flex()
                    .gap(space::S1)
                    .child(
                        div()
                            .text_size(type_scale::CONTROL)
                            .text_color(colors::text_secondary())
                            .child("Candidate Name"),
                    )
                    .child(Input::new(&self.candidate_name_input)),
            )
            .child(
                Button::new("redeem-invite")
                    .primary()
                    .rounded(radius::SM)
                    .w_full()
                    .disabled(busy)
                    .label("Enter Assessment")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.handle_invite(cx);
                    })),
            )
    }
}

impl Render for AuthView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status_banner = self.in_progress.as_ref().map(|msg| {
            div()
                .w_full()
                .px(space::S3)
                .py(space::S2)
                .rounded(radius::SM)
                .border_1()
                .border_color(colors::border_focus())
                .bg(colors::bg_elevated())
                .text_size(type_scale::CONTROL)
                .text_color(colors::text_primary())
                .child(msg.clone())
        });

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

        div()
            .v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .bg(colors::bg_chrome())
            .text_color(colors::text_primary())
            .p(space::S6)
            .child(
                div()
                    .v_flex()
                    .w(px(420.))
                    .gap(space::S4)
                    .p(space::S6)
                    .rounded(radius::MD)
                    .bg(colors::bg_workspace())
                    .border_1()
                    .border_color(colors::border_subtle())
                    .child(
                        div()
                            .h_flex()
                            .gap(space::S3)
                            .items_center()
                            .child(periodic_tile_mark())
                            .child(
                                div()
                                    .v_flex()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(type_scale::SECTION_HEADER)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(colors::text_primary())
                                            .child("Cobalt"),
                                    )
                                    .child(
                                        div()
                                            .text_size(type_scale::CONTROL)
                                            .text_color(colors::text_secondary())
                                            .child("Local-agent coding assessment workstation"),
                                    ),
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
                            .pt(space::S3)
                            .border_t_1()
                            .border_color(colors::border_subtle())
                            .text_size(type_scale::META)
                            .text_color(colors::text_muted())
                            .child(self.auth_handler.backend_label()),
                    ),
            )
    }
}
