//! Platform Auth manager and Control Plane backend trait (ADR 0004).

use std::fmt::Write as _;
use std::process::Command;
use std::time::Duration as StdDuration;

use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use chrono::{Duration, Utc};
use cobalt_protocol::{
    AuthSession, AuthenticatedUser, B2bInviteRedeemRequest, OAuthExchangeRequest, OAuthProvider,
    SessionMode,
};
use uuid::Uuid;

use crate::loopback::LoopbackServer;
use crate::pkce::PkceChallenge;
use crate::store::TokenStore;

/// Remote Control Plane authentication API contract.
#[async_trait]
pub trait AuthBackend: Send + Sync {
    async fn exchange_oauth(&self, req: OAuthExchangeRequest) -> Result<AuthSession>;
    async fn redeem_b2b_invite(&self, req: B2bInviteRedeemRequest) -> Result<AuthSession>;
}

/// Offline / local-dev `AuthBackend` that exercises the full PKCE, invite
/// validation, and token-persistence flow prior to Phase 4 Control Plane launch.
#[derive(Debug, Default, Clone)]
pub struct LocalDevAuthBackend;

#[async_trait]
impl AuthBackend for LocalDevAuthBackend {
    async fn exchange_oauth(&self, req: OAuthExchangeRequest) -> Result<AuthSession> {
        if req.code.trim().is_empty() || req.pkce_verifier.trim().is_empty() {
            bail!("OAuth authorization code and PKCE verifier are required");
        }
        let provider_slug = match req.provider {
            OAuthProvider::GitHub => "github",
            OAuthProvider::Google => "google",
        };
        Ok(AuthSession {
            access_token: format!("cobalt_dev_{}_{}", provider_slug, Uuid::new_v4().simple()),
            refresh_token: Some(format!("cobalt_ref_{}", Uuid::new_v4().simple())),
            expires_at: Utc::now() + Duration::hours(12),
            user: AuthenticatedUser {
                id: Uuid::new_v4(),
                email: format!("engineer@{provider_slug}.local"),
                display_name: format!("{} User (Local Dev)", req.provider.display_name()),
                provider: Some(req.provider),
            },
            mode: SessionMode::B2cPractice,
            invite_id: None,
        })
    }

    async fn redeem_b2b_invite(&self, req: B2bInviteRedeemRequest) -> Result<AuthSession> {
        let code = req.invite_code.trim();
        if code.len() < 6 {
            bail!("Invite code must be at least 6 characters (e.g. COBALT-TEAM-2026)");
        }
        let display_name = req
            .candidate_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Invited Candidate")
            .to_string();
        let email = req
            .candidate_email
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("candidate@invite.cobalt.local")
            .to_string();

        Ok(AuthSession {
            access_token: format!("cobalt_b2b_{}", Uuid::new_v4().simple()),
            refresh_token: None,
            expires_at: Utc::now() + Duration::hours(4),
            user: AuthenticatedUser {
                id: Uuid::new_v4(),
                email,
                display_name,
                provider: None,
            },
            mode: SessionMode::B2bAssessment,
            invite_id: Some(code.to_string()),
        })
    }
}

/// Coordinates session restoration, OAuth PKCE sign-in, B2B invite redemption,
/// and sign-out across a `TokenStore` and `AuthBackend`.
pub struct AuthManager<S, B> {
    store: S,
    backend: B,
}

impl<S: TokenStore, B: AuthBackend> AuthManager<S, B> {
    pub fn new(store: S, backend: B) -> Self {
        Self { store, backend }
    }

    /// Loads any persisted session; automatically clears and discards expired ones.
    pub fn restore_session(&self) -> Result<Option<AuthSession>> {
        let Some(session) = self.store.load()? else {
            return Ok(None);
        };
        if session.is_expired() {
            let _ = self.store.clear();
            return Ok(None);
        }
        Ok(Some(session))
    }

    /// Executes an OAuth PKCE flow against the configured backend (used in
    /// local-dev mode without launching an external browser) and persists it.
    pub async fn sign_in_oauth_local_dev(&self, provider: OAuthProvider) -> Result<AuthSession> {
        let pkce = PkceChallenge::generate();
        let req = OAuthExchangeRequest {
            provider,
            code: format!("dev_auth_code_{}", pkce.state),
            pkce_verifier: pkce.verifier,
            redirect_uri: "http://127.0.0.1:0/callback".to_string(),
        };
        let session = self.backend.exchange_oauth(req).await?;
        self.store.save(&session)?;
        Ok(session)
    }

    /// Exchanges a real OAuth authorization code (from `LoopbackServer`) and persists the session.
    pub async fn exchange_oauth_code(&self, req: OAuthExchangeRequest) -> Result<AuthSession> {
        let session = self.backend.exchange_oauth(req).await?;
        self.store.save(&session)?;
        Ok(session)
    }

    /// Executes the full system-browser OAuth 2.0 + PKCE localhost loopback flow
    /// against `provider` and exchanges the code via the configured `AuthBackend`.
    pub async fn sign_in_oauth_browser(
        &self,
        provider: OAuthProvider,
        client_id: &str,
    ) -> Result<AuthSession> {
        let pkce = PkceChallenge::generate();
        let server = LoopbackServer::bind().await?;
        let redirect_uri = server.redirect_uri();
        let authorize_url = build_authorize_url(provider, client_id, &redirect_uri, &pkce);

        open_system_browser(&authorize_url)?;

        let code = server
            .wait_for_callback(&pkce.state, StdDuration::from_secs(180))
            .await?;

        let session = self
            .backend
            .exchange_oauth(OAuthExchangeRequest {
                provider,
                code,
                pkce_verifier: pkce.verifier,
                redirect_uri,
            })
            .await?;
        self.store.save(&session)?;
        Ok(session)
    }

    /// Returns a reference to the underlying backend.
    pub fn backend(&self) -> &B {
        &self.backend
    }

    /// Returns a reference to the underlying token store.
    pub fn store(&self) -> &S {
        &self.store
    }

    /// Redeems a single-use B2B employer invite code and persists the session.
    pub async fn redeem_b2b_invite(
        &self,
        invite_code: String,
        candidate_name: Option<String>,
        candidate_email: Option<String>,
    ) -> Result<AuthSession> {
        let session = self
            .backend
            .redeem_b2b_invite(B2bInviteRedeemRequest {
                invite_code,
                candidate_name,
                candidate_email,
            })
            .await?;
        self.store.save(&session)?;
        Ok(session)
    }

    /// Clears the persisted session.
    pub fn sign_out(&self) -> Result<()> {
        self.store.clear()
    }
}

/// Builds the OAuth 2.0 authorization URL for the user's system browser.
pub fn build_authorize_url(
    provider: OAuthProvider,
    client_id: &str,
    redirect_uri: &str,
    pkce: &PkceChallenge,
) -> String {
    let cid = percent_encode(client_id);
    let redir = percent_encode(redirect_uri);
    let state = percent_encode(&pkce.state);

    match provider {
        OAuthProvider::GitHub => format!(
            "https://github.com/login/oauth/authorize?client_id={cid}&redirect_uri={redir}&scope=read%3Auser%20user%3Aemail&state={state}"
        ),
        OAuthProvider::Google => {
            let challenge = percent_encode(&pkce.challenge);
            format!(
                "https://accounts.google.com/o/oauth2/v2/auth?client_id={cid}&redirect_uri={redir}&response_type=code&scope=openid%20email%20profile&state={state}&code_challenge={challenge}&code_challenge_method=S256&access_type=offline&prompt=consent"
            )
        }
    }
}

/// Opens a URL in the OS default web browser.
pub fn open_system_browser(url: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    let status = Command::new("open").arg(url).status();
    #[cfg(target_os = "linux")]
    let status = Command::new("xdg-open").arg(url).status();
    #[cfg(target_os = "windows")]
    let status = Command::new("cmd").args(["/C", "start", "", url]).status();

    let status = status.context("failed to launch system browser for OAuth sign-in")?;
    if !status.success() {
        bail!("system browser command exited with status {status}");
    }
    Ok(())
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::FileTokenStore;
    use tempfile::tempdir;

    #[tokio::test]
    async fn auth_manager_oauth_invite_restore_and_signout() {
        let dir = tempdir().unwrap();
        let store = FileTokenStore::new(dir.path().join("auth.json"));
        let manager = AuthManager::new(store, LocalDevAuthBackend);

        assert!(manager.restore_session().unwrap().is_none());

        // B2C OAuth flow
        let session = manager
            .sign_in_oauth_local_dev(OAuthProvider::GitHub)
            .await
            .unwrap();
        assert_eq!(session.mode, SessionMode::B2cPractice);
        assert_eq!(session.user.provider, Some(OAuthProvider::GitHub));
        assert_eq!(manager.restore_session().unwrap().unwrap(), session);

        manager.sign_out().unwrap();
        assert!(manager.restore_session().unwrap().is_none());

        // B2B invalid invite fails cleanly
        assert!(manager
            .redeem_b2b_invite("bad".into(), None, None)
            .await
            .is_err());

        // B2B valid invite succeeds and persists
        let b2b = manager
            .redeem_b2b_invite("COBALT-TEAM-2026".into(), Some("Ada Lovelace".into()), None)
            .await
            .unwrap();
        assert_eq!(b2b.mode, SessionMode::B2bAssessment);
        assert_eq!(b2b.user.display_name, "Ada Lovelace");
        assert_eq!(b2b.invite_id.as_deref(), Some("COBALT-TEAM-2026"));
    }

    #[test]
    fn builds_github_and_google_authorize_urls() {
        let pkce = PkceChallenge {
            verifier: "ver".into(),
            challenge: "chal_123".into(),
            state: "st_456".into(),
        };

        let gh = build_authorize_url(
            OAuthProvider::GitHub,
            "gh_client",
            "http://127.0.0.1:4321/callback",
            &pkce,
        );
        assert!(gh.starts_with("https://github.com/login/oauth/authorize?"));
        assert!(gh.contains("client_id=gh_client"));
        assert!(gh.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A4321%2Fcallback"));
        assert!(gh.contains("state=st_456"));

        let g = build_authorize_url(
            OAuthProvider::Google,
            "goog_client",
            "http://127.0.0.1:4321/callback",
            &pkce,
        );
        assert!(g.starts_with("https://accounts.google.com/o/oauth2/v2/auth?"));
        assert!(g.contains("code_challenge=chal_123"));
        assert!(g.contains("code_challenge_method=S256"));
    }
}
