use axum::http::header::RETRY_AFTER;
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Serialize;
use utoipa::ToSchema;

use crate::data::repo::repo_error::RepoError;
use crate::util::app_logger;

const DATABASE_BUSY_RETRY_SECS: &str = "5";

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
    DatabaseBusy,
    Internal(String),
}

impl ApiError {
    /// Maps the plain-text errors of the engine services, which embed a `RepoError` message.
    pub fn from_engine_error(err: String) -> Self {
        if err.contains("not found") {
            ApiError::NotFound(err)
        } else if err.starts_with("database busy") {
            RepoError::Busy(err).into()
        } else {
            ApiError::Internal(err)
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let busy = matches!(self, ApiError::DatabaseBusy);
        let (status, code, message) = match self {
            ApiError::BadRequest(m) => (StatusCode::BAD_REQUEST, "bad_request", m),
            ApiError::Unauthorized(m) => (StatusCode::UNAUTHORIZED, "unauthorized", m),
            ApiError::Forbidden(m) => (StatusCode::FORBIDDEN, "forbidden", m),
            ApiError::NotFound(m) => (StatusCode::NOT_FOUND, "not_found", m),
            ApiError::Conflict(m) => (StatusCode::CONFLICT, "conflict", m),
            ApiError::PayloadTooLarge(m) => (StatusCode::PAYLOAD_TOO_LARGE, "payload_too_large", m),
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
        if busy {
            response
                .headers_mut()
                .insert(RETRY_AFTER, HeaderValue::from_static(DATABASE_BUSY_RETRY_SECS));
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
