use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::response::Response;
use axum::Json;
use futures::{stream, StreamExt};
use tokio_util::io::ReaderStream;

use crate::api::auth_middleware::{require_admin, AdminUser};
use crate::api::downloads::download_access::{invalid_link, DownloadAccess};
use crate::api::downloads::download_target::DownloadTarget;
use crate::api::error::ApiError;
use crate::api::handlers::downloads_handler::{encode_segment, link_response};
use crate::data::model::build_log_info::BuildLogInfo;
use crate::data::model::download_link::DownloadLink;
use crate::data::model::error_code::ErrorCode;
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
    state.active_games.require(&id).await?;
    Ok(Json(state.config.build_logs().list(&id)))
}

#[utoipa::path(
    get,
    path = "/api/v1/games/{id}/build-logs/{log_id}",
    tag = "Games",
    params(
        ("id" = String, Path, description = "Game ID"),
        ("log_id" = String, Path, description = "Log ID"),
        ("ticket" = Option<String>, Query, description = "From a link to this log")
    ),
    responses(
        (status = 200, description = "Text of the log", content_type = "text/plain", body = String),
        (status = 403, description = "Administrators only, or the link is not valid"),
        (status = 404, description = "Game or log not found")
    )
)]
pub async fn download_build_log(
    State(state): State<AppState>,
    DownloadAccess { user: admin, link_target, .. }: DownloadAccess,
    Path((id, log_id)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    require_admin(&admin)?;
    let requested = DownloadTarget::BuildLog { game_id: id.clone(), log_id: log_id.clone() };
    if link_target.is_some_and(|target| target != requested) {
        return Err(invalid_link());
    }
    state.active_games.require(&id).await?;
    // Open every part now: a running build can move them
    let mut parts = Vec::new();
    for path in state.config.build_logs().files(&id, &log_id) {
        if let Ok(file) = tokio::fs::File::open(path).await {
            parts.push(ReaderStream::new(file));
        }
    }
    if parts.is_empty() {
        return Err(log_not_found(&log_id));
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
        .map_err(|e| ApiError::internal(format!("failed to build log response: {}", e)))
}

#[utoipa::path(
    post,
    path = "/api/v1/games/{id}/build-logs/{log_id}",
    tag = "Games",
    params(
        ("id" = String, Path, description = "Game ID"),
        ("log_id" = String, Path, description = "Log ID")
    ),
    responses(
        (status = 200, description = "Short-lived link to download that log", body = DownloadLink),
        (status = 403, description = "Administrators only"),
        (status = 404, description = "Game or log not found")
    )
)]
pub async fn create_build_log_link(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path((id, log_id)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    state.active_games.require(&id).await?;
    if !state.config.build_logs().list(&id).iter().any(|log| log.id == log_id) {
        return Err(log_not_found(&log_id));
    }
    let path = format!(
        "/api/v1/games/{}/build-logs/{}",
        encode_segment(&id),
        encode_segment(&log_id)
    );
    Ok(link_response(&state, &admin, &path, DownloadTarget::BuildLog { game_id: id, log_id }))
}

fn log_not_found(log_id: &str) -> ApiError {
    ApiError::new(ErrorCode::BuildLogNotFound, format!("build log '{}' not found", log_id))
}
