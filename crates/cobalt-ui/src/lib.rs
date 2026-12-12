//! Thin UI isolation wrapper over `gpui-kit` (ADR 0001).
//!
//! All direct `gpui-kit` / `gpui` imports live strictly inside this crate so
//! pre-1.0 upstream API churn never leaks into feature or domain crates.

mod auth_view;
mod workspace_view;

use std::rc::Rc;
use std::sync::Arc;

use cobalt_protocol::{AuthSession, OAuthProvider};
use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::*;

use auth_view::AuthView;
use workspace_view::WorkspaceView;

/// Callback bridge injected by `cobalt-app` so `cobalt-ui` never depends
/// directly on `cobalt-auth` or networking crates.
pub trait AuthHandler: Send + Sync + 'static {
    fn backend_label(&self) -> String;
    fn sign_in_oauth(&self, provider: OAuthProvider) -> Result<AuthSession, String>;
    fn redeem_invite(
        &self,
        code: String,
        candidate_name: Option<String>,
    ) -> Result<AuthSession, String>;
    fn sign_out(&self) -> Result<(), String>;
}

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

/// Root screen router switching cleanly between `AuthView` and `WorkspaceView`.
pub struct CobaltAppView {
    session: Option<AuthSession>,
    auth_handler: Arc<dyn AuthHandler>,
    auth_view: Entity<AuthView>,
    workspace_view: Entity<WorkspaceView>,
}

impl CobaltAppView {
    pub fn new(
        initial_session: Option<AuthSession>,
        model: WorkspaceViewModel,
        auth_handler: Arc<dyn AuthHandler>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let app_handle_login = cx.entity().downgrade();
        let on_authenticated = Rc::new(move |session: AuthSession, cx: &mut App| {
            let _ = app_handle_login.update(cx, |this, cx| {
                this.session = Some(session.clone());
                this.workspace_view.update(cx, |ws, cx| {
                    ws.set_session(Some(session), cx);
                });
                cx.notify();
            });
        });

        let app_handle_logout = cx.entity().downgrade();
        let logout_handler = auth_handler.clone();
        let on_sign_out = Rc::new(move |cx: &mut App| {
            let handler = logout_handler.clone();
            let app_handle = app_handle_logout.clone();
            cx.spawn(async move |cx| {
                let _ = cx
                    .background_executor()
                    .spawn(async move { handler.sign_out() })
                    .await;
                let _ = app_handle.update(cx, |this, cx| {
                    this.session = None;
                    cx.notify();
                });
            })
            .detach();
        });

        let auth_view =
            cx.new(|cx| AuthView::new(auth_handler.clone(), on_authenticated, window, cx));
        let workspace_view = cx
            .new(|cx| WorkspaceView::new(model, initial_session.clone(), on_sign_out, window, cx));

        Self {
            session: initial_session,
            auth_handler,
            auth_view,
            workspace_view,
        }
    }
}

impl Render for CobaltAppView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let _ = &self.auth_handler;
        if self.session.is_some() {
            self.workspace_view.clone().into_any_element()
        } else {
            self.auth_view.clone().into_any_element()
        }
    }
}

/// Boots the native GPUI application window hosting the Cobalt auth & workspace router.
pub fn run_desktop_app(
    initial_session: Option<AuthSession>,
    initial_model: WorkspaceViewModel,
    auth_handler: Arc<dyn AuthHandler>,
) {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            Theme::change(ThemeMode::Dark, None, cx);

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1360.), px(860.)),
                    cx,
                ))),
                ..Default::default()
            };

            let model = initial_model.clone();
            let session = initial_session.clone();
            let handler = auth_handler.clone();

            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| CobaltAppView::new(session, model, handler, window, cx))
            })
            .detach_and_log_err(cx);
        });
}
