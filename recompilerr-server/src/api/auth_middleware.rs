use axum::extract::FromRequestParts;
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;

use crate::api::error::ApiError;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::user::User;
use crate::data::model::user_role::UserRole;
use crate::di::app_state::AppState;
use crate::util::crypto::verify_jwt;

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

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let token = extract_token(parts)
            .ok_or_else(|| ApiError::new(ErrorCode::SessionMissing, "missing authentication token"))?;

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
        if user.role != UserRole::Admin {
            return Err(ApiError::new(
                ErrorCode::AdminRequired,
                "administrator privileges required",
            ));
        }
        Ok(AdminUser(user))
    }
}
