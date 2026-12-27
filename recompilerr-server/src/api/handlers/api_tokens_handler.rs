use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::api::auth_middleware::AdminUser;
use crate::api::error::ApiError;
use crate::data::model::api_token::ApiToken;
use crate::data::model::create_api_token_request::CreateApiTokenRequest;
use crate::data::model::create_api_token_response::CreateApiTokenResponse;
use crate::data::model::error_code::ErrorCode;
use crate::di::app_state::AppState;
use crate::util::app_logger;
use crate::util::crypto::generate_api_token;

pub const MAX_API_TOKEN_NAME_LEN: usize = 100;

#[derive(Debug, Serialize, ToSchema)]
pub struct ApiTokenRevokedResponse {
    pub revoked: bool,
}

#[utoipa::path(
    get,
    path = "/api/v1/api-tokens",
    tag = "API Tokens",
    responses((status = 200, description = "List active admin API tokens", body = [ApiToken]))
)]
pub async fn list_api_tokens(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
) -> Result<Json<Vec<ApiToken>>, ApiError> {
    let tokens = state.api_token_repo.list_active().await?;
    Ok(Json(tokens))
}

#[utoipa::path(
    post,
    path = "/api/v1/api-tokens",
    tag = "API Tokens",
    request_body = CreateApiTokenRequest,
    responses(
        (status = 201, description = "Created admin API token (secret revealed once)", body = CreateApiTokenResponse),
        (status = 400, description = "Empty, oversized, or invalid token name, or invalid expiration")
    )
)]
pub async fn create_api_token(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Json(req): Json<CreateApiTokenRequest>,
) -> Result<(StatusCode, Json<CreateApiTokenResponse>), ApiError> {
    let name = req.name.trim().to_string();
    if name.is_empty() {
        return Err(ApiError::new(
            ErrorCode::ApiTokenNameEmpty,
            "API token name cannot be empty",
        ));
    }
    if name.chars().count() > MAX_API_TOKEN_NAME_LEN {
        return Err(ApiError::new(
            ErrorCode::ApiTokenNameTooLong,
            format!(
                "API token name must be at most {} characters",
                MAX_API_TOKEN_NAME_LEN
            ),
        )
        .with("max", MAX_API_TOKEN_NAME_LEN));
    }
    if name.chars().any(|c| c.is_control()) {
        return Err(ApiError::new(
            ErrorCode::InvalidRequest,
            "API token name cannot contain control characters",
        ));
    }

    let now = Utc::now();
    let expires_at = if let Some(raw_exp) = req.expires_at.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let parsed = DateTime::parse_from_rfc3339(raw_exp).map_err(|_| {
            ApiError::new(
                ErrorCode::ApiTokenExpirationInvalid,
                "expires_at must be a valid RFC 3339 timestamp in the future",
            )
        })?;
        if parsed.with_timezone(&Utc) <= now {
            return Err(ApiError::new(
                ErrorCode::ApiTokenExpirationInvalid,
                "expires_at must be in the future",
            ));
        }
        Some(parsed.with_timezone(&Utc).to_rfc3339())
    } else if let Some(days) = req.expires_in_days {
        if days == 0 || days > 3650 {
            return Err(ApiError::new(
                ErrorCode::ApiTokenExpirationInvalid,
                "expires_in_days must be between 1 and 3650",
            ));
        }
        Some((now + Duration::days(days as i64)).to_rfc3339())
    } else {
        None
    };

    let (raw_token, token_prefix, token_hash) = generate_api_token();
    let record = ApiToken {
        id: format!("tok-{}", Uuid::new_v4().simple()),
        user_id: admin.id.clone(),
        owner_username: Some(admin.username.clone()),
        name,
        token_prefix,
        token_hash,
        created_at: now.to_rfc3339(),
        last_used_at: None,
        expires_at,
        revoked_at: None,
    };

    let created = state.api_token_repo.create(&record).await?;
    app_logger::info(
        "api_tokens_handler::create_api_token",
        &format!(
            "admin={} created api_token id={} name={}",
            admin.username, created.id, created.name
        ),
    );
    Ok((
        StatusCode::CREATED,
        Json(CreateApiTokenResponse {
            token: raw_token,
            api_token: created,
        }),
    ))
}

#[utoipa::path(
    delete,
    path = "/api/v1/api-tokens/{id}",
    tag = "API Tokens",
    params(("id" = String, Path, description = "API token ID")),
    responses(
        (status = 200, description = "Revoked API token", body = ApiTokenRevokedResponse),
        (status = 404, description = "API token not found")
    )
)]
pub async fn revoke_api_token(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<String>,
) -> Result<Json<ApiTokenRevokedResponse>, ApiError> {
    let revoked = state
        .api_token_repo
        .revoke(&id, &Utc::now().to_rfc3339())
        .await?;
    if !revoked {
        return Err(ApiError::new(
            ErrorCode::ApiTokenNotFound,
            format!("API token '{}' not found", id),
        ));
    }
    app_logger::info(
        "api_tokens_handler::revoke_api_token",
        &format!("admin={} revoked api_token id={}", admin.username, id),
    );
    Ok(Json(ApiTokenRevokedResponse { revoked: true }))
}
