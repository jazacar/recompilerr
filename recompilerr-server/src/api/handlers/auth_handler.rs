use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::api::auth_middleware::AuthUser;
use crate::api::error::ApiError;
use crate::config::APP_VERSION;
use crate::data::model::user::User;
use crate::data::model::user_role::UserRole;
use crate::di::app_state::AppState;
use crate::util::app_logger;
use crate::util::crypto::{decoy_password_hash, hash_password, sign_jwt, verify_password};

/// How long a login waits for its `last_login_at` write, which goes on in the background after that.
const LAST_LOGIN_WAIT: Duration = Duration::from_secs(1);

#[derive(Debug, Serialize, ToSchema)]
pub struct HealthResponse {
    pub status: String,
    pub version: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AuthStatusResponse {
    pub needs_setup: bool,
    pub version: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct SetupRequest {
    pub username: String,
    pub display_name: Option<String>,
    pub password: String,
    pub opencode_token: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
    pub remember: Option<bool>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AuthResponse {
    pub token: String,
    pub user: User,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct ChangePasswordRequest {
    pub current_password: String,
    pub new_password: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct OkResponse {
    pub ok: bool,
}

#[utoipa::path(
    get,
    path = "/api/v1/health",
    tag = "System",
    responses((status = 200, description = "Server health check", body = HealthResponse))
)]
pub async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok".to_string(),
        version: APP_VERSION.to_string(),
    })
}

#[utoipa::path(
    get,
    path = "/api/v1/auth/status",
    tag = "Auth",
    responses((status = 200, description = "Initialization status", body = AuthStatusResponse))
)]
pub async fn auth_status(
    State(state): State<AppState>,
) -> Result<Json<AuthStatusResponse>, ApiError> {
    let count = state.user_repo.count().await?;
    Ok(Json(AuthStatusResponse {
        needs_setup: count == 0,
        version: APP_VERSION.to_string(),
    }))
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/setup",
    tag = "Auth",
    request_body = SetupRequest,
    responses(
        (status = 201, description = "Primary admin initialized", body = AuthResponse),
        (status = 409, description = "Server already initialized")
    )
)]
pub async fn setup(
    State(state): State<AppState>,
    Json(req): Json<SetupRequest>,
) -> Result<(StatusCode, Json<AuthResponse>), ApiError> {
    let existing = state.user_repo.count().await?;
    if existing > 0 {
        return Err(ApiError::Conflict(
            "server has already been initialized".to_string(),
        ));
    }

    let username = req.username.trim().to_string();
    if username.len() < 3 {
        return Err(ApiError::BadRequest(
            "username must be at least 3 characters".to_string(),
        ));
    }
    if req.password.len() < 6 {
        return Err(ApiError::BadRequest(
            "password must be at least 6 characters".to_string(),
        ));
    }

    let display_name = req
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&username)
        .to_string();

    let now = Utc::now().to_rfc3339();
    let password_hash =
        hash_password(&req.password).map_err(ApiError::Internal)?;

    let user = User {
        id: format!("u-{}", Uuid::new_v4().simple()),
        username: username.clone(),
        display_name: display_name.clone(),
        initials: User::compute_initials(&display_name, &username),
        role: UserRole::Admin,
        active: true,
        password_hash,
        last_login_at: Some(now.clone()),
        created_at: now,
    };

    let created = state.user_repo.create(&user).await?;

    if let Some(tok) = req
        .opencode_token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let mut settings = state.settings_repo.get_settings().await?;
        settings.opencode_token_raw = Some(tok.to_string());
        settings.opencode_connected = true;
        settings.refresh_masked_tokens();
        state.settings_repo.save_settings(&settings).await?;
    }

    let token = sign_jwt(&created, &state.config.jwt_secret, true)
        .map_err(ApiError::Internal)?;

    app_logger::info(
        "auth_handler::setup",
        &format!("initialized primary admin username={}", created.username),
    );

    Ok((StatusCode::CREATED, Json(AuthResponse { token, user: created })))
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/login",
    tag = "Auth",
    request_body = LoginRequest,
    responses(
        (status = 200, description = "Authenticated session", body = AuthResponse),
        (status = 401, description = "Invalid credentials or disabled user"),
        (status = 503, description = "Database busy; retry after the seconds in Retry-After")
    )
)]
pub async fn login(
    State(state): State<AppState>,
    Json(req): Json<LoginRequest>,
) -> Result<Json<AuthResponse>, ApiError> {
    // Created on first use, which costs one extra hash. Do it for every username, so that the first
    // login after a restart does not reveal an unknown one.
    let decoy_hash = decoy_password_hash();
    let found = state
        .user_repo
        .find_by_username(req.username.trim())
        .await?;

    // Always verify one hash and check the password before anything else about the account, so
    // the response does not reveal whether a username exists.
    let password_hash = match &found {
        Some(user) => user.password_hash.as_str(),
        None => decoy_hash,
    };
    let password_ok = verify_password(&req.password, password_hash);
    let mut user = found
        .filter(|_| password_ok)
        .ok_or_else(|| ApiError::Unauthorized("invalid username or password".to_string()))?;

    if !user.active {
        return Err(ApiError::Unauthorized(
            "this user account is disabled".to_string(),
        ));
    }

    let now = Utc::now().to_rfc3339();
    // Best effort: a busy database must neither reject nor delay a correct login. A write that waits
    // for the lock keeps its connection for the whole busy timeout, even if it is cancelled, so only
    // one runs at a time: otherwise a few logins would use up the pool.
    let user_repo = Arc::clone(&state.user_repo);
    let slot = Arc::clone(&state.last_login_slot);
    let (user_id, timestamp) = (user.id.clone(), now.clone());
    let write = tokio::spawn(async move {
        let Ok(Ok(_permit)) = tokio::time::timeout(LAST_LOGIN_WAIT, slot.acquire()).await else {
            app_logger::warn(
                "auth_handler::login",
                &format!("last login of user id={} not saved: the database is busy", user_id),
            );
            return;
        };
        if let Err(err) = user_repo.update_last_login(&user_id, &timestamp).await {
            app_logger::warn(
                "auth_handler::login",
                &format!("could not save last login of user id={}: {}", user_id, err),
            );
        }
    });
    let _ = tokio::time::timeout(LAST_LOGIN_WAIT, write).await;
    user.last_login_at = Some(now);

    let token = sign_jwt(&user, &state.config.jwt_secret, req.remember.unwrap_or(false))
        .map_err(ApiError::Internal)?;

    app_logger::info(
        "auth_handler::login",
        &format!("authenticated user={}", user.username),
    );

    Ok(Json(AuthResponse { token, user }))
}

#[utoipa::path(
    get,
    path = "/api/v1/auth/me",
    tag = "Auth",
    responses((status = 200, description = "Current authenticated user", body = User))
)]
pub async fn me(AuthUser(user): AuthUser) -> Json<User> {
    Json(user)
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/change-password",
    tag = "Auth",
    request_body = ChangePasswordRequest,
    responses((status = 200, description = "Password updated", body = OkResponse))
)]
pub async fn change_password(
    State(state): State<AppState>,
    AuthUser(mut user): AuthUser,
    Json(req): Json<ChangePasswordRequest>,
) -> Result<Json<OkResponse>, ApiError> {
    if !verify_password(&req.current_password, &user.password_hash) {
        return Err(ApiError::Unauthorized(
            "current password is incorrect".to_string(),
        ));
    }
    if req.new_password.len() < 6 {
        return Err(ApiError::BadRequest(
            "new password must be at least 6 characters".to_string(),
        ));
    }

    user.password_hash =
        hash_password(&req.new_password).map_err(ApiError::Internal)?;
    state.user_repo.update(&user).await?;

    app_logger::info(
        "auth_handler::change_password",
        &format!("updated password for user={}", user.username),
    );

    Ok(Json(OkResponse { ok: true }))
}
