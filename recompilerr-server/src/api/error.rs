use axum::http::header::RETRY_AFTER;
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Serialize;
use utoipa::ToSchema;

use crate::data::repo::repo_error::RepoError;
use crate::util::app_logger;

const DATABASE_BUSY_RETRY_SECS: u64 = 5;

#[derive(Debug, Serialize, ToSchema)]
pub struct ErrorBody {
    pub error: String,
    pub code: String,
}

#[derive(Debug)]
pub enum ApiError {
    BadRequest(String),
    Unauthorized(String),
    Forbidden(String),
    NotFound(String),
    Conflict(String),
    PayloadTooLarge(String),
    TooManyLoginAttempts { retry_after_secs: u64 },
    DatabaseBusy,
    Internal(String),
}

impl ApiError {
    /// Maps the plain-text errors of the engine services, which embed a `RepoError` message.
    pub fn from_engine_error(err: String) -> Self {
        if err.starts_with("database busy") {
            RepoError::Busy(err).into()
        } else if err.contains("not found") {
            ApiError::NotFound(err)
        } else {
            ApiError::Internal(err)
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let retry_after_secs = match &self {
            ApiError::TooManyLoginAttempts { retry_after_secs } => Some(*retry_after_secs),
            ApiError::DatabaseBusy => Some(DATABASE_BUSY_RETRY_SECS),
            _ => None,
        };
        let (status, code, message) = match self {
            ApiError::BadRequest(m) => (StatusCode::BAD_REQUEST, "bad_request", m),
            ApiError::Unauthorized(m) => (StatusCode::UNAUTHORIZED, "unauthorized", m),
            ApiError::Forbidden(m) => (StatusCode::FORBIDDEN, "forbidden", m),
            ApiError::NotFound(m) => (StatusCode::NOT_FOUND, "not_found", m),
            ApiError::Conflict(m) => (StatusCode::CONFLICT, "conflict", m),
            ApiError::PayloadTooLarge(m) => (StatusCode::PAYLOAD_TOO_LARGE, "payload_too_large", m),
            ApiError::TooManyLoginAttempts { retry_after_secs } => (
                StatusCode::TOO_MANY_REQUESTS,
                "too_many_login_attempts",
                format!("too many failed login attempts, try again in {} seconds", retry_after_secs),
            ),
            ApiError::DatabaseBusy => (
                StatusCode::SERVICE_UNAVAILABLE,
                "database_busy",
                "the server is busy, please try again in a few seconds".to_string(),
            ),
            ApiError::Internal(m) => (StatusCode::INTERNAL_SERVER_ERROR, "internal_error", m),
        };

        let mut response = (
            status,
            Json(ErrorBody {
                error: message,
                code: code.to_string(),
            }),
        )
            .into_response();
        if let Some(secs) = retry_after_secs {
            response.headers_mut().insert(RETRY_AFTER, HeaderValue::from(secs));
        }
        response
    }
}

impl From<RepoError> for ApiError {
    fn from(err: RepoError) -> Self {
        match err {
            RepoError::NotFound(m) => ApiError::NotFound(m),
            RepoError::Conflict(m) => ApiError::Conflict(m),
            RepoError::Busy(m) => {
                app_logger::warn("ApiError::from", &m);
                ApiError::DatabaseBusy
            }
            RepoError::Database(m) => ApiError::Internal(m),
        }
    }
}
