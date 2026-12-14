//! Axum HTTP routes for Cobalt authentication, catalog, and sessions
//! backed by PostgreSQL + MinIO.

use axum::extract::{DefaultBodyLimit, Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use chrono::{Duration, Utc};
use cobalt_protocol::{
    ArchiveBundleKind, ArchiveBundleResponse, AssessmentSession, AuthResponse, AuthSession,
    AuthenticatedUser, B2bInviteRedeemRequest, CreateSessionRequest, LogoutRequest,
    OAuthExchangeRequest, OAuthProvider, OAuthProvidersConfig, ProblemArchetype,
    ProblemLanguageOption, ProblemSummary, ProctorAnomaly, ProctorAnomalySeverity,
    ProctorBatchRequest, ProctorSessionReport, ProctorSnapshotSummary,
    ProctorSnapshotUploadRequest, RefreshTokenRequest, SaveSolutionArchiveRequest,
    SaveStarterArchiveRequest, SavedWorkspaceSummary, SessionBundleResponse, SessionMode,
    SessionState,
};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row};
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;
use uuid::Uuid;

use crate::config::AppConfig;
use crate::jwt::{hash_token, mint_access_token, verify_access_token, JwtClaims};
use crate::oauth::exchange_oauth_code;
use crate::storage::MinioStore;

#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub config: AppConfig,
    pub http: reqwest::Client,
    pub storage: MinioStore,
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
        .route("/v1/problems", get(list_problems))
        .route("/v1/sessions", post(create_session))
        .route("/v1/sessions/{id}/bundle", get(get_session_bundle))
        .route("/v1/archive", get(list_archive))
        .route("/v1/archive/starter", post(save_starter_archive))
        .route("/v1/archive/{id}/solution", post(save_solution_archive))
        .route("/v1/archive/{id}/bundle", get(get_archive_bundle))
        .route("/v1/proctor/events", post(post_proctor_events))
        .route("/v1/proctor/snapshots", post(post_proctor_snapshot))
        .route("/v1/proctor/{id}", get(get_proctor_report))
        .layer(DefaultBodyLimit::max(16 * 1024 * 1024))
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
    let claims = authenticate(&state, &headers)?;

    Ok(Json(AuthenticatedUser {
        id: claims.sub,
        email: claims.email,
        display_name: claims.display_name,
        provider: None,
    }))
}

fn authenticate(state: &AppState, headers: &HeaderMap) -> Result<JwtClaims, ApiError> {
    let auth_header = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let token = auth_header
        .strip_prefix("Bearer ")
        .ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "Missing Bearer token"))?;

    verify_access_token(&state.config.jwt_secret, token)
        .map_err(|_| ApiError::new(StatusCode::UNAUTHORIZED, "Invalid or expired token"))
}

async fn list_problems(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<ProblemSummary>>, ApiError> {
    let _claims = authenticate(&state, &headers)?;

    let rows = sqlx::query(
        "SELECT DISTINCT ON (p.id, pv.language)
                p.id, p.slug, p.title, p.archetype, p.primary_language, p.difficulty,
                pv.language AS variant_language, pv.version, pv.time_limit_minutes, pv.runtime_image
         FROM problems p
         JOIN problem_versions pv ON pv.problem_id = p.id
         WHERE p.published = true
         ORDER BY p.id, pv.language, pv.created_at DESC",
    )
    .fetch_all(&state.pool)
    .await
    .map_err(ApiError::internal)?;

    let mut by_id: std::collections::BTreeMap<Uuid, ProblemSummary> =
        std::collections::BTreeMap::new();
    for row in rows {
        let problem_id: Uuid = row.get("id");
        let variant_language: String = row.get("variant_language");
        let version: String = row.get("version");
        let time_limit = (row.get::<i32, _>("time_limit_minutes")).max(1) as u32;
        let runtime_image: String = row.get("runtime_image");

        let option = ProblemLanguageOption {
            language: variant_language.clone(),
            latest_version: version.clone(),
            time_limit_minutes: time_limit,
            runtime_image: runtime_image.clone(),
        };

        let entry = by_id.entry(problem_id).or_insert_with(|| {
            let archetype_str: String = row.get("archetype");
            ProblemSummary {
                id: problem_id,
                slug: row.get("slug"),
                title: row.get("title"),
                archetype: parse_archetype(&archetype_str),
                primary_language: row.get("primary_language"),
                difficulty: row.get("difficulty"),
                latest_version: version.clone(),
                time_limit_minutes: time_limit,
                runtime_image: runtime_image.clone(),
                available_languages: Vec::new(),
            }
        });
        if variant_language == entry.primary_language {
            entry.latest_version = version;
            entry.time_limit_minutes = time_limit;
            entry.runtime_image = runtime_image;
        }
        entry.available_languages.push(option);
    }

    let mut out: Vec<ProblemSummary> = by_id.into_values().collect();
    out.sort_by(|a, b| a.slug.cmp(&b.slug));
    Ok(Json(out))
}

async fn create_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<CreateSessionRequest>,
) -> Result<Json<AssessmentSession>, ApiError> {
    let claims = authenticate(&state, &headers)?;
    let requested_language = req.language.trim().to_ascii_lowercase();

    let row = if requested_language.is_empty() {
        sqlx::query(
            "SELECT p.id AS problem_id, p.slug, p.title, pv.id AS version_id,
                    pv.language, pv.time_limit_minutes
             FROM problems p
             JOIN problem_versions pv ON pv.problem_id = p.id
             WHERE p.id = $1 AND p.published = true
             ORDER BY (pv.language = p.primary_language) DESC, pv.created_at DESC
             LIMIT 1",
        )
        .bind(req.problem_id)
        .fetch_optional(&state.pool)
        .await
        .map_err(ApiError::internal)?
    } else {
        sqlx::query(
            "SELECT p.id AS problem_id, p.slug, p.title, pv.id AS version_id,
                    pv.language, pv.time_limit_minutes
             FROM problems p
             JOIN problem_versions pv ON pv.problem_id = p.id
             WHERE p.id = $1 AND p.published = true AND pv.language = $2
             ORDER BY pv.created_at DESC
             LIMIT 1",
        )
        .bind(req.problem_id)
        .bind(&requested_language)
        .fetch_optional(&state.pool)
        .await
        .map_err(ApiError::internal)?
    };

    let Some(problem) = row else {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "Problem or requested language variant not found",
        ));
    };

    let session_id = Uuid::new_v4();
    let problem_version_id: Uuid = problem.get("version_id");
    let problem_slug: String = problem.get("slug");
    let problem_title: String = problem.get("title");
    let language: String = problem.get("language");
    let time_limit: i32 = problem.get("time_limit_minutes");
    let expires_at = Utc::now() + Duration::minutes(i64::from(time_limit));

    let mode_str = match claims.mode {
        SessionMode::B2cPractice => "b2c_practice",
        SessionMode::B2bAssessment => "b2b_assessment",
    };

    // Per-session ephemeral HMAC key for signing provenance telemetry logs.
    let hmac_key_hex = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());

    sqlx::query(
        "INSERT INTO sessions (id, user_id, problem_version_id, language, mode, state, provenance_hmac_key_hex, expires_at)
         VALUES ($1, $2, $3, $4, $5, 'active', $6, $7)",
    )
    .bind(session_id)
    .bind(claims.sub)
    .bind(problem_version_id)
    .bind(&language)
    .bind(mode_str)
    .bind(&hmac_key_hex)
    .bind(expires_at)
    .execute(&state.pool)
    .await
    .map_err(ApiError::internal)?;

    Ok(Json(AssessmentSession {
        id: session_id,
        problem_id: req.problem_id,
        problem_version_id,
        problem_slug,
        problem_title,
        language,
        state: SessionState::Active,
        mode: claims.mode,
        time_limit_minutes: time_limit.max(1) as u32,
        expires_at,
        provenance_hmac_key_hex: hmac_key_hex,
    }))
}

async fn get_session_bundle(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(session_id): AxumPath<Uuid>,
) -> Result<Json<SessionBundleResponse>, ApiError> {
    let claims = authenticate(&state, &headers)?;

    let row = sqlx::query(
        "SELECT s.user_id, pv.candidate_bundle_key, pv.candidate_bundle_sha256, pv.base_commit_sha
         FROM sessions s
         JOIN problem_versions pv ON pv.id = s.problem_version_id
         WHERE s.id = $1",
    )
    .bind(session_id)
    .fetch_optional(&state.pool)
    .await
    .map_err(ApiError::internal)?;

    let Some(rec) = row else {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "Session not found"));
    };

    let owner_id: Uuid = rec.get("user_id");
    if owner_id != claims.sub {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "Session does not belong to authenticated user",
        ));
    }

    let key: String = rec.get("candidate_bundle_key");
    let sha256_hex: String = rec.get("candidate_bundle_sha256");
    let base_commit_sha: String = rec.get("base_commit_sha");

    let download_url = state
        .storage
        .presign_get_url(&key, 900)
        .map_err(ApiError::internal)?;

    Ok(Json(SessionBundleResponse {
        session_id,
        download_url,
        sha256_hex,
        base_commit_sha,
    }))
}

fn parse_archetype(s: &str) -> ProblemArchetype {
    match s {
        "idempotency" => ProblemArchetype::Idempotency,
        "performance_regression" => ProblemArchetype::PerformanceRegression,
        "contract_extension" => ProblemArchetype::ContractExtension,
        _ => ProblemArchetype::Concurrency,
    }
}

#[derive(Deserialize)]
struct ArchiveBundleQuery {
    kind: Option<String>,
}

async fn list_archive(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<SavedWorkspaceSummary>>, ApiError> {
    let claims = authenticate(&state, &headers)?;

    let rows = sqlx::query(
        "SELECT id, topic_slug, topic_category, title, language, difficulty, generator_cli,
                base_commit_sha, status, tests_passed, unified_patch, created_at, updated_at
         FROM saved_workspaces
         WHERE user_id = $1
         ORDER BY updated_at DESC",
    )
    .bind(claims.sub)
    .fetch_all(&state.pool)
    .await
    .map_err(ApiError::internal)?;

    let items = rows
        .into_iter()
        .map(|row| SavedWorkspaceSummary {
            id: row.get("id"),
            topic_slug: row.get("topic_slug"),
            topic_category: row.get("topic_category"),
            title: row.get("title"),
            language: row.get("language"),
            difficulty: row.get("difficulty"),
            generator_cli: row.get("generator_cli"),
            base_commit_sha: row.get("base_commit_sha"),
            status: row.get("status"),
            tests_passed: row.get("tests_passed"),
            unified_patch: row.get("unified_patch"),
            created_at: row.get("created_at"),
            updated_at: row.get("updated_at"),
        })
        .collect();

    Ok(Json(items))
}

async fn save_starter_archive(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<SaveStarterArchiveRequest>,
) -> Result<Json<SavedWorkspaceSummary>, ApiError> {
    let claims = authenticate(&state, &headers)?;
    let bundle_bytes = BASE64
        .decode(req.starter_bundle_base64.trim())
        .map_err(|e| ApiError::new(StatusCode::BAD_REQUEST, format!("invalid base64: {e}")))?;
    let sha256_hex = hex::encode(Sha256::digest(&bundle_bytes));

    let starter_key = format!(
        "archives/{}/{}/starter.tar.gz",
        claims.sub, req.workspace_id
    );
    state
        .storage
        .ensure_bucket()
        .await
        .map_err(ApiError::internal)?;
    state
        .storage
        .put_object(&starter_key, bundle_bytes, "application/gzip")
        .await
        .map_err(ApiError::internal)?;

    let row = sqlx::query(
        "INSERT INTO saved_workspaces (
             id, user_id, topic_slug, topic_category, title, language, difficulty,
             generator_cli, base_commit_sha, starter_bundle_key, starter_bundle_sha256, status
         )
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, 'scaffolded')
         ON CONFLICT (id) DO UPDATE SET
             title = EXCLUDED.title,
             base_commit_sha = EXCLUDED.base_commit_sha,
             starter_bundle_key = EXCLUDED.starter_bundle_key,
             starter_bundle_sha256 = EXCLUDED.starter_bundle_sha256,
             updated_at = NOW()
         RETURNING id, topic_slug, topic_category, title, language, difficulty, generator_cli,
                   base_commit_sha, status, tests_passed, unified_patch, created_at, updated_at",
    )
    .bind(req.workspace_id)
    .bind(claims.sub)
    .bind(&req.topic_slug)
    .bind(&req.topic_category)
    .bind(&req.title)
    .bind(&req.language)
    .bind(&req.difficulty)
    .bind(&req.generator_cli)
    .bind(&req.base_commit_sha)
    .bind(&starter_key)
    .bind(&sha256_hex)
    .fetch_one(&state.pool)
    .await
    .map_err(ApiError::internal)?;

    Ok(Json(SavedWorkspaceSummary {
        id: row.get("id"),
        topic_slug: row.get("topic_slug"),
        topic_category: row.get("topic_category"),
        title: row.get("title"),
        language: row.get("language"),
        difficulty: row.get("difficulty"),
        generator_cli: row.get("generator_cli"),
        base_commit_sha: row.get("base_commit_sha"),
        status: row.get("status"),
        tests_passed: row.get("tests_passed"),
        unified_patch: row.get("unified_patch"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
    }))
}

async fn save_solution_archive(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(workspace_id): AxumPath<Uuid>,
    Json(req): Json<SaveSolutionArchiveRequest>,
) -> Result<Json<SavedWorkspaceSummary>, ApiError> {
    let claims = authenticate(&state, &headers)?;

    let owner_row = sqlx::query("SELECT user_id FROM saved_workspaces WHERE id = $1")
        .bind(workspace_id)
        .fetch_optional(&state.pool)
        .await
        .map_err(ApiError::internal)?;

    let Some(owner) = owner_row else {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "Archived starter workspace not found",
        ));
    };
    let owner_id: Uuid = owner.get("user_id");
    if owner_id != claims.sub {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "Workspace does not belong to authenticated user",
        ));
    }

    let solution_bytes = BASE64
        .decode(req.solution_bundle_base64.trim())
        .map_err(|e| ApiError::new(StatusCode::BAD_REQUEST, format!("invalid base64: {e}")))?;
    let solution_sha = hex::encode(Sha256::digest(&solution_bytes));
    let solution_key = format!("archives/{}/{}/solution.tar.gz", claims.sub, workspace_id);

    state
        .storage
        .ensure_bucket()
        .await
        .map_err(ApiError::internal)?;
    state
        .storage
        .put_object(&solution_key, solution_bytes, "application/gzip")
        .await
        .map_err(ApiError::internal)?;

    let provenance_val = serde_json::to_value(&req.provenance).map_err(ApiError::internal)?;

    let row = sqlx::query(
        "UPDATE saved_workspaces
         SET solution_bundle_key = $1,
             solution_bundle_sha256 = $2,
             unified_patch = $3,
             provenance_json = $4,
             tests_passed = $5,
             status = 'solved',
             updated_at = NOW()
         WHERE id = $6
         RETURNING id, topic_slug, topic_category, title, language, difficulty, generator_cli,
                   base_commit_sha, status, tests_passed, unified_patch, created_at, updated_at",
    )
    .bind(&solution_key)
    .bind(&solution_sha)
    .bind(&req.unified_patch)
    .bind(&provenance_val)
    .bind(req.tests_passed)
    .bind(workspace_id)
    .fetch_one(&state.pool)
    .await
    .map_err(ApiError::internal)?;

    Ok(Json(SavedWorkspaceSummary {
        id: row.get("id"),
        topic_slug: row.get("topic_slug"),
        topic_category: row.get("topic_category"),
        title: row.get("title"),
        language: row.get("language"),
        difficulty: row.get("difficulty"),
        generator_cli: row.get("generator_cli"),
        base_commit_sha: row.get("base_commit_sha"),
        status: row.get("status"),
        tests_passed: row.get("tests_passed"),
        unified_patch: row.get("unified_patch"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
    }))
}

async fn get_archive_bundle(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(workspace_id): AxumPath<Uuid>,
    Query(query): Query<ArchiveBundleQuery>,
) -> Result<Json<ArchiveBundleResponse>, ApiError> {
    let claims = authenticate(&state, &headers)?;

    let row = sqlx::query(
        "SELECT user_id, base_commit_sha, starter_bundle_key, starter_bundle_sha256,
                solution_bundle_key, solution_bundle_sha256, unified_patch
         FROM saved_workspaces
         WHERE id = $1",
    )
    .bind(workspace_id)
    .fetch_optional(&state.pool)
    .await
    .map_err(ApiError::internal)?;

    let Some(rec) = row else {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "Saved workspace not found",
        ));
    };
    let owner_id: Uuid = rec.get("user_id");
    if owner_id != claims.sub {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "Workspace does not belong to authenticated user",
        ));
    }

    let requested_kind = match query.kind.as_deref() {
        Some("solution") => ArchiveBundleKind::Solution,
        _ => ArchiveBundleKind::Starter,
    };

    let (key, sha256_hex) = match requested_kind {
        ArchiveBundleKind::Starter => (
            rec.get::<String, _>("starter_bundle_key"),
            rec.get::<String, _>("starter_bundle_sha256"),
        ),
        ArchiveBundleKind::Solution => {
            let k: Option<String> = rec.get("solution_bundle_key");
            let s: Option<String> = rec.get("solution_bundle_sha256");
            match (k, s) {
                (Some(key), Some(sha)) => (key, sha),
                _ => {
                    return Err(ApiError::new(
                        StatusCode::NOT_FOUND,
                        "No solution has been saved for this workspace yet",
                    ));
                }
            }
        }
    };

    let download_url = state
        .storage
        .presign_get_url(&key, 900)
        .map_err(ApiError::internal)?;

    Ok(Json(ArchiveBundleResponse {
        workspace_id,
        kind: requested_kind,
        download_url,
        sha256_hex,
        base_commit_sha: rec.get("base_commit_sha"),
        unified_patch: rec.get("unified_patch"),
    }))
}

async fn post_proctor_events(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<ProctorBatchRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let claims = authenticate(&state, &headers)?;
    let mut inserted = 0usize;

    if let Some(consent) = &body.consent {
        let payload = serde_json::to_value(consent).map_err(ApiError::internal)?;
        sqlx::query(
            "INSERT INTO proctor_events (id, workspace_id, user_id, event_kind, severity, message, payload_json, recorded_at)
             VALUES ($1, $2, $3, 'consent', NULL, NULL, $4, $5)",
        )
        .bind(Uuid::new_v4())
        .bind(body.workspace_id)
        .bind(claims.sub)
        .bind(payload)
        .bind(consent.consented_at)
        .execute(&state.pool)
        .await
        .map_err(ApiError::internal)?;
        inserted += 1;
    }

    for sample in &body.samples {
        let payload = serde_json::to_value(sample).map_err(ApiError::internal)?;
        sqlx::query(
            "INSERT INTO proctor_events (id, workspace_id, user_id, event_kind, severity, message, payload_json, recorded_at)
             VALUES ($1, $2, $3, 'sample', NULL, NULL, $4, $5)",
        )
        .bind(Uuid::new_v4())
        .bind(body.workspace_id)
        .bind(claims.sub)
        .bind(payload)
        .bind(sample.captured_at)
        .execute(&state.pool)
        .await
        .map_err(ApiError::internal)?;
        inserted += 1;
    }

    for anomaly in &body.anomalies {
        let sev = match anomaly.severity {
            ProctorAnomalySeverity::Warning => "warning",
            ProctorAnomalySeverity::Flag => "flag",
        };
        let payload = serde_json::to_value(anomaly).map_err(ApiError::internal)?;
        sqlx::query(
            "INSERT INTO proctor_events (id, workspace_id, user_id, event_kind, severity, message, payload_json, recorded_at)
             VALUES ($1, $2, $3, 'anomaly', $4, $5, $6, $7)
             ON CONFLICT (id) DO NOTHING",
        )
        .bind(anomaly.id)
        .bind(body.workspace_id)
        .bind(claims.sub)
        .bind(sev)
        .bind(&anomaly.message)
        .bind(payload)
        .bind(anomaly.detected_at)
        .execute(&state.pool)
        .await
        .map_err(ApiError::internal)?;
        inserted += 1;
    }

    Ok(Json(json!({ "ok": true, "inserted": inserted })))
}

async fn post_proctor_snapshot(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<ProctorSnapshotUploadRequest>,
) -> Result<Json<ProctorSnapshotSummary>, ApiError> {
    let claims = authenticate(&state, &headers)?;
    let image_bytes = BASE64.decode(body.image_base64.trim()).map_err(|err| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            format!("invalid base64 snapshot: {err}"),
        )
    })?;

    let computed_sha = hex::encode(Sha256::digest(&image_bytes));
    if !body.sha256_hex.is_empty() && body.sha256_hex != computed_sha {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "snapshot sha256 mismatch",
        ));
    }

    let snap_id = Uuid::new_v4();
    let mime_type = if body.mime_type.contains("png") {
        "image/png"
    } else {
        "image/jpeg"
    };
    let ext = if mime_type == "image/png" {
        "png"
    } else {
        "jpg"
    };
    let object_key = format!(
        "proctor/{}/{}/{snap_id}.{ext}",
        claims.sub, body.workspace_id
    );
    state
        .storage
        .put_object(&object_key, image_bytes, mime_type)
        .await
        .map_err(ApiError::internal)?;

    let source = if body.source.trim().eq_ignore_ascii_case("camera") {
        "camera"
    } else {
        "screen"
    };

    sqlx::query(
        "INSERT INTO proctor_snapshots
         (id, workspace_id, user_id, object_key, sha256_hex, mime_type, display_count, active_app, active_window_title, source, captured_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
    )
    .bind(snap_id)
    .bind(body.workspace_id)
    .bind(claims.sub)
    .bind(&object_key)
    .bind(&computed_sha)
    .bind(&body.mime_type)
    .bind(body.display_count as i32)
    .bind(&body.active_app)
    .bind(&body.active_window_title)
    .bind(source)
    .bind(body.captured_at)
    .execute(&state.pool)
    .await
    .map_err(ApiError::internal)?;

    let download_url = state
        .storage
        .presign_get_url(&object_key, 900)
        .map_err(ApiError::internal)?;

    Ok(Json(ProctorSnapshotSummary {
        id: snap_id,
        captured_at: body.captured_at,
        display_count: body.display_count,
        active_app: body.active_app,
        active_window_title: body.active_window_title,
        sha256_hex: computed_sha,
        download_url,
        source: source.to_string(),
    }))
}

async fn get_proctor_report(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(workspace_id): AxumPath<Uuid>,
) -> Result<Json<ProctorSessionReport>, ApiError> {
    let claims = authenticate(&state, &headers)?;

    let samples_row = sqlx::query(
        "SELECT COUNT(*)::BIGINT AS cnt FROM proctor_events WHERE workspace_id = $1 AND user_id = $2 AND event_kind = 'sample'",
    )
    .bind(workspace_id)
    .bind(claims.sub)
    .fetch_one(&state.pool)
    .await
    .map_err(ApiError::internal)?;
    let samples_count = samples_row.get::<i64, _>("cnt").max(0) as usize;

    let anomaly_rows = sqlx::query(
        "SELECT payload_json FROM proctor_events
         WHERE workspace_id = $1 AND user_id = $2 AND event_kind = 'anomaly'
         ORDER BY recorded_at ASC",
    )
    .bind(workspace_id)
    .bind(claims.sub)
    .fetch_all(&state.pool)
    .await
    .map_err(ApiError::internal)?;

    let mut anomalies = Vec::with_capacity(anomaly_rows.len());
    for row in anomaly_rows {
        let payload: serde_json::Value = row.get("payload_json");
        if let Ok(parsed) = serde_json::from_value::<ProctorAnomaly>(payload) {
            anomalies.push(parsed);
        }
    }

    let snap_rows = sqlx::query(
        "SELECT id, object_key, sha256_hex, display_count, active_app, active_window_title, source, captured_at
         FROM proctor_snapshots
         WHERE workspace_id = $1 AND user_id = $2
         ORDER BY captured_at ASC",
    )
    .bind(workspace_id)
    .bind(claims.sub)
    .fetch_all(&state.pool)
    .await
    .map_err(ApiError::internal)?;

    let mut snapshots = Vec::with_capacity(snap_rows.len());
    for row in snap_rows {
        let object_key: String = row.get("object_key");
        let download_url = state
            .storage
            .presign_get_url(&object_key, 900)
            .map_err(ApiError::internal)?;
        snapshots.push(ProctorSnapshotSummary {
            id: row.get("id"),
            captured_at: row.get("captured_at"),
            display_count: row.get::<i32, _>("display_count").max(0) as u32,
            active_app: row.get("active_app"),
            active_window_title: row.get("active_window_title"),
            sha256_hex: row.get("sha256_hex"),
            download_url,
            source: row.get("source"),
        });
    }

    Ok(Json(ProctorSessionReport {
        workspace_id,
        samples_count,
        anomalies,
        snapshots,
    }))
}
