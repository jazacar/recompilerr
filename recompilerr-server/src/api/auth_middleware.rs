use axum::extract::FromRequestParts;
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;
use chrono::{DateTime, Utc};

use crate::api::error::ApiError;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::user::User;
use crate::data::model::user_role::UserRole;
use crate::di::app_state::AppState;
use crate::util::app_logger;
use crate::util::crypto::{hash_api_token, verify_jwt, API_TOKEN_PREFIX};

pub struct AuthUser(pub User);

pub struct AdminUser(pub User);

fn extract_token(parts: &Parts) -> Option<String> {
    if let Some(auth_header) = parts.headers.get(AUTHORIZATION) {
        if let Ok(value) = auth_header.to_str() {
            let trimmed = value.trim();
            if let Some(token) = trimmed
                .strip_prefix("Bearer ")
                .or_else(|| trimmed.strip_prefix("bearer "))
            {
                let t = token.trim();
                if !t.is_empty() {
                    return Some(t.to_string());
                }
            }
        }
    }

    if let Some(api_key_header) = parts.headers.get("x-api-key") {
        if let Ok(value) = api_key_header.to_str() {
            let t = value.trim();
            if !t.is_empty() {
                return Some(t.to_string());
            }
        }
    }

    if let Some(query) = parts.uri.query() {
        for pair in query.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                if k == "token" && !v.trim().is_empty() {
                    return Some(v.trim().to_string());
                }
            }
        }
    }

    None
}

async fn authenticate_api_token(state: &AppState, raw_token: &str) -> Result<User, ApiError> {
    let token_hash = hash_api_token(raw_token);
    let record = state
        .api_token_repo
        .find_active_by_hash(&token_hash)
        .await?
        .ok_or_else(|| ApiError::new(ErrorCode::SessionInvalid, "invalid or revoked API token"))?;

    if let Some(exp_raw) = record.expires_at.as_deref() {
        let expired = DateTime::parse_from_rfc3339(exp_raw)
            .map(|dt| dt.with_timezone(&Utc) <= Utc::now())
            .unwrap_or(true);
        if expired {
            return Err(ApiError::new(
                ErrorCode::SessionInvalid,
                "API token has expired",
            ));
        }
    }

    let user = state
        .user_repo
        .find_by_id(&record.user_id)
        .await?
        .ok_or_else(|| ApiError::new(ErrorCode::SessionInvalid, "API token owner no longer exists"))?;

    if !user.active || user.role != UserRole::Admin {
        return Err(ApiError::new(
            ErrorCode::SessionInvalid,
            "API token owner is no longer an active administrator",
        ));
    }

    // Throttle last_used_at writes (at most once per minute per token) to avoid SQLite contention.
    let should_touch = record
        .last_used_at
        .as_deref()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|last| Utc::now().signed_duration_since(last.with_timezone(&Utc)).num_seconds() >= 60)
        .unwrap_or(true);
    if should_touch {
        let repo = state.api_token_repo.clone();
        let id = record.id.clone();
        let now = Utc::now().to_rfc3339();
        tokio::spawn(async move {
            let _ = repo.touch_last_used(&id, &now).await;
        });
    }

    app_logger::debug(
        "auth_middleware",
        &format!(
            "authenticated user={} source=api_token:{}",
            user.username, record.id
        ),
    );
    Ok(user)
}

async fn authenticate_unauthenticated_admin(state: &AppState) -> Result<Option<User>, ApiError> {
    if state.config.force_auth {
        return Ok(None);
    }
    let settings = state.settings_repo.get_settings().await?;
    if settings.api_auth_required {
        return Ok(None);
    }
    let Some(admin_id) = settings
        .api_unauthenticated_admin_user_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Ok(None);
    };

    let Some(user) = state.user_repo.find_by_id(admin_id).await? else {
        return Ok(None);
    };
    if !user.active || user.role != UserRole::Admin {
        return Ok(None);
    }
    app_logger::debug(
        "auth_middleware",
        &format!(
            "authenticated user={} source=unauthenticated_as:{}",
            user.username, user.username
        ),
    );
    Ok(Some(user))
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let Some(token) = extract_token(parts) else {
            if let Some(admin) = authenticate_unauthenticated_admin(state).await? {
                return Ok(AuthUser(admin));
            }
            return Err(ApiError::new(
                ErrorCode::SessionMissing,
                "missing authentication token",
            ));
        };

        if token.starts_with(API_TOKEN_PREFIX) {
            let user = authenticate_api_token(state, &token).await?;
            return Ok(AuthUser(user));
        }

        let claims = verify_jwt(&token, &state.config.jwt_secret)
            .map_err(|_| ApiError::new(ErrorCode::SessionInvalid, "invalid or expired token"))?;

        let user = state
            .user_repo
            .find_by_id(&claims.sub)
            .await?
            .ok_or_else(|| ApiError::new(ErrorCode::SessionInvalid, "user account not found"))?;

        if !user.active {
            return Err(ApiError::new(
                ErrorCode::AccountDisabled,
                "user account is disabled",
            ));
        }

        app_logger::debug(
            "auth_middleware",
            &format!("authenticated user={} source=jwt", user.username),
        );
        Ok(AuthUser(user))
    }
}

impl FromRequestParts<AppState> for AdminUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let AuthUser(user) = AuthUser::from_request_parts(parts, state).await?;
        require_admin(&user)?;
        Ok(AdminUser(user))
    }
}

pub fn require_admin(user: &User) -> Result<(), ApiError> {
    if user.role == UserRole::Admin {
        return Ok(());
    }
    Err(ApiError::new(ErrorCode::AdminRequired, "administrator privileges required"))
}
