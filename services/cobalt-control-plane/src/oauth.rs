//! Real OAuth 2.0 code exchanges with GitHub and Google.

use anyhow::{bail, Context, Result};
use cobalt_protocol::OAuthProvider;
use serde::Deserialize;

use crate::config::OAuthClientCreds;

/// Normalized user profile extracted from an OAuth provider.
#[derive(Debug, Clone)]
pub struct ProviderProfile {
    pub provider: OAuthProvider,
    pub provider_user_id: String,
    pub email: String,
    pub display_name: String,
}

pub async fn exchange_oauth_code(
    http: &reqwest::Client,
    provider: OAuthProvider,
    creds: &OAuthClientCreds,
    code: &str,
    pkce_verifier: &str,
    redirect_uri: &str,
) -> Result<ProviderProfile> {
    match provider {
        OAuthProvider::GitHub => exchange_github(http, creds, code, redirect_uri).await,
        OAuthProvider::Google => {
            exchange_google(http, creds, code, pkce_verifier, redirect_uri).await
        }
    }
}

#[derive(Deserialize)]
struct GitHubTokenResponse {
    access_token: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

#[derive(Deserialize)]
struct GitHubUser {
    id: i64,
    login: String,
    name: Option<String>,
    email: Option<String>,
}

#[derive(Deserialize)]
struct GitHubEmail {
    email: String,
    primary: bool,
    verified: bool,
}

async fn exchange_github(
    http: &reqwest::Client,
    creds: &OAuthClientCreds,
    code: &str,
    redirect_uri: &str,
) -> Result<ProviderProfile> {
    let token_resp: GitHubTokenResponse = http
        .post("https://github.com/login/oauth/access_token")
        .header("Accept", "application/json")
        .form(&[
            ("client_id", creds.client_id.as_str()),
            ("client_secret", creds.client_secret.as_str()),
            ("code", code),
            ("redirect_uri", redirect_uri),
        ])
        .send()
        .await
        .context("failed contacting GitHub token endpoint")?
        .json()
        .await
        .context("failed parsing GitHub token response")?;

    let Some(access_token) = token_resp.access_token else {
        let msg = token_resp
            .error_description
            .or(token_resp.error)
            .unwrap_or_else(|| "missing access_token".to_string());
        bail!("GitHub OAuth token exchange failed: {msg}");
    };

    let user_resp = http
        .get("https://api.github.com/user")
        .header("User-Agent", "cobalt-control-plane")
        .bearer_auth(&access_token)
        .send()
        .await
        .context("failed fetching GitHub user profile")?;

    if !user_resp.status().is_success() {
        bail!("GitHub /user returned HTTP {}", user_resp.status());
    }
    let user: GitHubUser = user_resp.json().await?;

    let email = match user.email.filter(|e| !e.trim().is_empty()) {
        Some(e) => e,
        None => fetch_github_primary_email(http, &access_token, &user.login).await?,
    };

    let display_name = user
        .name
        .filter(|n| !n.trim().is_empty())
        .unwrap_or(user.login);

    Ok(ProviderProfile {
        provider: OAuthProvider::GitHub,
        provider_user_id: user.id.to_string(),
        email,
        display_name,
    })
}

async fn fetch_github_primary_email(
    http: &reqwest::Client,
    access_token: &str,
    login: &str,
) -> Result<String> {
    let resp = http
        .get("https://api.github.com/user/emails")
        .header("User-Agent", "cobalt-control-plane")
        .bearer_auth(access_token)
        .send()
        .await
        .context("failed fetching GitHub emails")?;

    if !resp.status().is_success() {
        return Ok(format!("{login}@users.noreply.github.com"));
    }

    let emails: Vec<GitHubEmail> = resp.json().await.unwrap_or_default();
    let best = emails
        .iter()
        .find(|e| e.primary && e.verified)
        .or_else(|| emails.iter().find(|e| e.verified))
        .or_else(|| emails.first());

    Ok(best
        .map(|e| e.email.clone())
        .unwrap_or_else(|| format!("{login}@users.noreply.github.com")))
}

#[derive(Deserialize)]
struct GoogleTokenResponse {
    access_token: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

#[derive(Deserialize)]
struct GoogleUserInfo {
    sub: String,
    email: Option<String>,
    name: Option<String>,
}

async fn exchange_google(
    http: &reqwest::Client,
    creds: &OAuthClientCreds,
    code: &str,
    pkce_verifier: &str,
    redirect_uri: &str,
) -> Result<ProviderProfile> {
    let token_resp: GoogleTokenResponse = http
        .post("https://oauth2.googleapis.com/token")
        .form(&[
            ("client_id", creds.client_id.as_str()),
            ("client_secret", creds.client_secret.as_str()),
            ("code", code),
            ("code_verifier", pkce_verifier),
            ("redirect_uri", redirect_uri),
            ("grant_type", "authorization_code"),
        ])
        .send()
        .await
        .context("failed contacting Google token endpoint")?
        .json()
        .await
        .context("failed parsing Google token response")?;

    let Some(access_token) = token_resp.access_token else {
        let msg = token_resp
            .error_description
            .or(token_resp.error)
            .unwrap_or_else(|| "missing access_token".to_string());
        bail!("Google OAuth token exchange failed: {msg}");
    };

    let user_resp = http
        .get("https://openidconnect.googleapis.com/v1/userinfo")
        .bearer_auth(&access_token)
        .send()
        .await
        .context("failed fetching Google userinfo")?;

    if !user_resp.status().is_success() {
        bail!("Google userinfo returned HTTP {}", user_resp.status());
    }

    let info: GoogleUserInfo = user_resp.json().await?;
    let email = info
        .email
        .filter(|e| !e.trim().is_empty())
        .context("Google userinfo did not include an email address")?;
    let display_name = info
        .name
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| email.clone());

    Ok(ProviderProfile {
        provider: OAuthProvider::Google,
        provider_user_id: info.sub,
        email,
        display_name,
    })
}
