//! Axum HTTP routes for Cobalt authentication backed by PostgreSQL.

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{Duration, Utc};
use cobalt_protocol::{
    AuthResponse, AuthSession, AuthenticatedUser, B2bInviteRedeemRequest, LogoutRequest,
    OAuthExchangeRequest, OAuthProvider, OAuthProvidersConfig, RefreshTokenRequest, SessionMode,
};
use serde_json::json;
use sqlx::{PgPool, Row};
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;
use uuid::Uuid;

use crate::config::AppConfig;
use crate::jwt::{hash_token, mint_access_token, verify_access_token};
use crate::oauth::exchange_oauth_code;

#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub config: AppConfig,
    pub http: reqwest::Client,
}

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/v1/auth/providers", get(get_providers))
        .route("/v1/auth/oauth/exchange", post(oauth_exchange))
        .route("/v1/auth/b2b/redeem", post(redeem_b2b_invite))
        .route("/v1/auth/refresh", post(refresh_session))
        .route("/v1/auth/logout", post(logout))
        .route("/v1/auth/me", get(me))
        .layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }

    fn internal(err: impl std::fmt::Display) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, err.to_string())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(json!({ "error": self.message }))).into_response()
    }
}

async fn health(State(state): State<AppState>) -> Result<Json<serde_json::Value>, ApiError> {
    sqlx::query("SELECT 1")
        .execute(&state.pool)
        .await
        .map_err(ApiError::internal)?;
    Ok(Json(json!({ "status": "ok" })))
}

async fn get_providers(State(state): State<AppState>) -> Json<OAuthProvidersConfig> {
    Json(OAuthProvidersConfig {
        github_client_id: state.config.github.as_ref().map(|c| c.client_id.clone()),
        google_client_id: state.config.google.as_ref().map(|c| c.client_id.clone()),
    })
}

async fn oauth_exchange(
    State(state): State<AppState>,
    Json(req): Json<OAuthExchangeRequest>,
) -> Result<Json<AuthResponse>, ApiError> {
    let creds = match req.provider {
        OAuthProvider::GitHub => state.config.github.as_ref(),
        OAuthProvider::Google => state.config.google.as_ref(),
    }
    .ok_or_else(|| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            format!(
                "{} OAuth is not configured on the Control Plane",
                req.provider.display_name()
            ),
        )
    })?;

    let profile = exchange_oauth_code(
        &state.http,
        req.provider,
        creds,
        &req.code,
        &req.pkce_verifier,
        &req.redirect_uri,
    )
    .await
    .map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, format!("{e:#}")))?;

    let provider_str = match profile.provider {
        OAuthProvider::GitHub => "github",
        OAuthProvider::Google => "google",
    };

    let mut tx = state.pool.begin().await.map_err(ApiError::internal)?;

    // 1. Check if this (provider, provider_user_id) already maps to a user.
    let existing_identity = sqlx::query(
        "SELECT user_id FROM oauth_identities WHERE provider = $1 AND provider_user_id = $2",
    )
    .bind(provider_str)
    .bind(&profile.provider_user_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(ApiError::internal)?;

    let user_id: Uuid = if let Some(row) = existing_identity {
        let uid: Uuid = row.get("user_id");
        sqlx::query("UPDATE users SET display_name = $1, updated_at = NOW() WHERE id = $2")
            .bind(&profile.display_name)
            .bind(uid)
            .execute(&mut *tx)
            .await
            .map_err(ApiError::internal)?;
        uid
    } else {
        // Upsert by email so linking GitHub & Google with the same email merges cleanly.
        let new_id = Uuid::new_v4();
        let row = sqlx::query(
            "INSERT INTO users (id, email, display_name)
             VALUES ($1, $2, $3)
             ON CONFLICT (email) DO UPDATE SET display_name = EXCLUDED.display_name, updated_at = NOW()
             RETURNING id",
        )
        .bind(new_id)
        .bind(&profile.email)
        .bind(&profile.display_name)
        .fetch_one(&mut *tx)
        .await
        .map_err(ApiError::internal)?;

        let uid: Uuid = row.get("id");
        sqlx::query(
            "INSERT INTO oauth_identities (id, user_id, provider, provider_user_id, email)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(Uuid::new_v4())
        .bind(uid)
        .bind(provider_str)
        .bind(&profile.provider_user_id)
        .bind(&profile.email)
        .execute(&mut *tx)
        .await
        .map_err(ApiError::internal)?;
        uid
    };

    let raw_refresh = format!("cob_ref_{}", Uuid::new_v4().simple());
    let refresh_expires = Utc::now() + Duration::days(30);
    sqlx::query(
        "INSERT INTO refresh_tokens (id, user_id, token_hash, expires_at) VALUES ($1, $2, $3, $4)",
    )
    .bind(Uuid::new_v4())
    .bind(user_id)
    .bind(hash_token(&raw_refresh))
    .bind(refresh_expires)
    .execute(&mut *tx)
    .await
    .map_err(ApiError::internal)?;

    tx.commit().await.map_err(ApiError::internal)?;

    let (access_token, expires_at) = mint_access_token(
        &state.config.jwt_secret,
        user_id,
        &profile.email,
        &profile.display_name,
        SessionMode::B2cPractice,
        None,
        Duration::hours(1),
    )
    .map_err(ApiError::internal)?;

    Ok(Json(AuthResponse {
        session: AuthSession {
            access_token,
            refresh_token: Some(raw_refresh),
            expires_at,
            user: AuthenticatedUser {
                id: user_id,
                email: profile.email,
                display_name: profile.display_name,
                provider: Some(profile.provider),
            },
            mode: SessionMode::B2cPractice,
            invite_id: None,
        },
    }))
}

async fn redeem_b2b_invite(
    State(state): State<AppState>,
    Json(req): Json<B2bInviteRedeemRequest>,
) -> Result<Json<AuthResponse>, ApiError> {
    let code = req.invite_code.trim();
    if code.is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "Invite code cannot be empty",
        ));
    }

    let mut tx = state.pool.begin().await.map_err(ApiError::internal)?;

    let row = sqlx::query(
        "SELECT id, candidate_email, expires_at, redeemed_at
         FROM b2b_invites
         WHERE code = $1
         FOR UPDATE",
    )
    .bind(code)
    .fetch_optional(&mut *tx)
    .await
    .map_err(ApiError::internal)?;

    let Some(invite) = row else {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "Invalid B2B invite code",
        ));
    };

    let invite_uuid: Uuid = invite.get("id");
    let redeemed_at: Option<chrono::DateTime<Utc>> = invite.get("redeemed_at");
    let invite_expires_at: chrono::DateTime<Utc> = invite.get("expires_at");
    let bound_email: Option<String> = invite.get("candidate_email");

    if redeemed_at.is_some() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "This invite code has already been redeemed",
        ));
    }
    if Utc::now() >= invite_expires_at {
        return Err(ApiError::new(
            StatusCode::GONE,
            "This invite code has expired",
        ));
    }

    let email = req
        .candidate_email
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .or(bound_email)
        .unwrap_or_else(|| format!("candidate-{}@invite.cobalt.local", invite_uuid.simple()));

    let display_name = req
        .candidate_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Invited Candidate")
        .to_string();

    let user_row = sqlx::query(
        "INSERT INTO users (id, email, display_name)
         VALUES ($1, $2, $3)
         ON CONFLICT (email) DO UPDATE SET display_name = EXCLUDED.display_name, updated_at = NOW()
         RETURNING id",
    )
    .bind(Uuid::new_v4())
    .bind(&email)
    .bind(&display_name)
    .fetch_one(&mut *tx)
    .await
    .map_err(ApiError::internal)?;
    let user_id: Uuid = user_row.get("id");

    sqlx::query(
        "UPDATE b2b_invites SET redeemed_at = NOW(), redeemed_by_user_id = $1 WHERE id = $2",
    )
    .bind(user_id)
    .bind(invite_uuid)
    .execute(&mut *tx)
    .await
    .map_err(ApiError::internal)?;

    tx.commit().await.map_err(ApiError::internal)?;

    let (access_token, expires_at) = mint_access_token(
        &state.config.jwt_secret,
        user_id,
        &email,
        &display_name,
        SessionMode::B2bAssessment,
        Some(code.to_string()),
        Duration::hours(4),
    )
    .map_err(ApiError::internal)?;

    Ok(Json(AuthResponse {
        session: AuthSession {
            access_token,
            refresh_token: None,
            expires_at,
            user: AuthenticatedUser {
                id: user_id,
                email,
                display_name,
                provider: None,
            },
            mode: SessionMode::B2bAssessment,
            invite_id: Some(code.to_string()),
        },
    }))
}

async fn refresh_session(
    State(state): State<AppState>,
    Json(req): Json<RefreshTokenRequest>,
) -> Result<Json<AuthResponse>, ApiError> {
    let old_hash = hash_token(&req.refresh_token);
    let mut tx = state.pool.begin().await.map_err(ApiError::internal)?;

    let row = sqlx::query(
        "SELECT rt.id AS token_id, rt.expires_at, rt.revoked_at, u.id AS user_id, u.email, u.display_name
         FROM refresh_tokens rt
         JOIN users u ON u.id = rt.user_id
         WHERE rt.token_hash = $1
         FOR UPDATE",
    )
    .bind(&old_hash)
    .fetch_optional(&mut *tx)
    .await
    .map_err(ApiError::internal)?;

    let Some(rec) = row else {
        return Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "Invalid refresh token",
        ));
    };

    let token_id: Uuid = rec.get("token_id");
    let revoked_at: Option<chrono::DateTime<Utc>> = rec.get("revoked_at");
    let token_exp: chrono::DateTime<Utc> = rec.get("expires_at");
    if revoked_at.is_some() || Utc::now() >= token_exp {
        return Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "Refresh token expired or revoked",
        ));
    }

    sqlx::query("UPDATE refresh_tokens SET revoked_at = NOW() WHERE id = $1")
        .bind(token_id)
        .execute(&mut *tx)
        .await
        .map_err(ApiError::internal)?;

    let user_id: Uuid = rec.get("user_id");
    let email: String = rec.get("email");
    let display_name: String = rec.get("display_name");

    let new_refresh = format!("cob_ref_{}", Uuid::new_v4().simple());
    sqlx::query(
        "INSERT INTO refresh_tokens (id, user_id, token_hash, expires_at) VALUES ($1, $2, $3, $4)",
    )
    .bind(Uuid::new_v4())
    .bind(user_id)
    .bind(hash_token(&new_refresh))
    .bind(Utc::now() + Duration::days(30))
    .execute(&mut *tx)
    .await
    .map_err(ApiError::internal)?;

    tx.commit().await.map_err(ApiError::internal)?;

    let (access_token, expires_at) = mint_access_token(
        &state.config.jwt_secret,
        user_id,
        &email,
        &display_name,
        SessionMode::B2cPractice,
        None,
        Duration::hours(1),
    )
    .map_err(ApiError::internal)?;

    Ok(Json(AuthResponse {
        session: AuthSession {
            access_token,
            refresh_token: Some(new_refresh),
            expires_at,
            user: AuthenticatedUser {
                id: user_id,
                email,
                display_name,
                provider: None,
            },
            mode: SessionMode::B2cPractice,
            invite_id: None,
        },
    }))
}

async fn logout(
    State(state): State<AppState>,
    Json(req): Json<LogoutRequest>,
) -> Result<StatusCode, ApiError> {
    sqlx::query("UPDATE refresh_tokens SET revoked_at = NOW() WHERE token_hash = $1")
        .bind(hash_token(&req.refresh_token))
        .execute(&state.pool)
        .await
        .map_err(ApiError::internal)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn me(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<AuthenticatedUser>, ApiError> {
    let auth_header = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let token = auth_header
        .strip_prefix("Bearer ")
        .ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "Missing Bearer token"))?;

    let claims = verify_access_token(&state.config.jwt_secret, token)
        .map_err(|_| ApiError::new(StatusCode::UNAUTHORIZED, "Invalid or expired token"))?;

    Ok(Json(AuthenticatedUser {
        id: claims.sub,
        email: claims.email,
        display_name: claims.display_name,
        provider: None,
    }))
}
