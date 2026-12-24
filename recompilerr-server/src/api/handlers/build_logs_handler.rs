use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::response::Response;
use axum::Json;
use futures::{stream, StreamExt};
use tokio_util::io::ReaderStream;

use crate::api::auth_middleware::AdminUser;
use crate::api::error::ApiError;
use crate::data::model::build_log_info::BuildLogInfo;
use crate::di::app_state::AppState;
use crate::util::app_logger;

#[utoipa::path(
    get,
    path = "/api/v1/games/{id}/build-logs",
    tag = "Games",
    params(("id" = String, Path, description = "Game ID")),
    responses(
        (status = 200, description = "Complete build logs, newest first", body = [BuildLogInfo]),
        (status = 403, description = "Administrators only"),
        (status = 404, description = "Game not found")
    )
)]
pub async fn list_build_logs(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Path(id): Path<String>,
) -> Result<Json<Vec<BuildLogInfo>>, ApiError> {
    require_game(&state, &id).await?;
    Ok(Json(state.config.build_logs().list(&id)))
}

#[utoipa::path(
    get,
    path = "/api/v1/games/{id}/build-logs/{log_id}",
    tag = "Games",
    params(
        ("id" = String, Path, description = "Game ID"),
        ("log_id" = String, Path, description = "Log ID")
    ),
    responses(
        (status = 200, description = "Text of the log", content_type = "text/plain", body = String),
        (status = 403, description = "Administrators only"),
        (status = 404, description = "Game or log not found")
    )
)]
pub async fn download_build_log(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path((id, log_id)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    require_game(&state, &id).await?;
    // Open every part now: a running build can move them
    let mut parts = Vec::new();
    for path in state.config.build_logs().files(&id, &log_id) {
        if let Ok(file) = tokio::fs::File::open(path).await {
            parts.push(ReaderStream::new(file));
        }
    }
    if parts.is_empty() {
        return Err(ApiError::NotFound(format!("build log '{}' not found", log_id)));
    }

    app_logger::info(
        "build_logs_handler::download_build_log",
        &format!("user={} downloading log={} of game={}", admin.username, log_id, id),
    );
    let name: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .collect();
    Response::builder()
        .header(CONTENT_TYPE, "text/plain; charset=utf-8")
        .header(CONTENT_DISPOSITION, format!("attachment; filename=\"{}-{}.log\"", name, log_id))
        .header(CACHE_CONTROL, "no-store")
        .body(Body::from_stream(stream::iter(parts).flatten()))
        .map_err(|e| ApiError::Internal(format!("failed to build log response: {}", e)))
}

async fn require_game(state: &AppState, id: &str) -> Result<(), ApiError> {
    match state.game_repo.find_by_id(id).await? {
        Some(_) => Ok(()),
        None => Err(ApiError::NotFound(format!("game '{}' not found", id))),
    }
}
