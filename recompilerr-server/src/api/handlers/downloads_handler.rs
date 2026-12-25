use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE};
use axum::http::{HeaderValue, StatusCode};
use axum::response::Response;
use serde::Deserialize;
use tokio::fs::File;
use tokio_util::io::ReaderStream;
use utoipa::IntoParams;

use crate::api::auth_middleware::AuthUser;
use crate::api::error::ApiError;
use crate::api::handlers::cloud_handler::cloud_provider_unavailable;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::target_os::TargetOs;
use crate::di::app_state::AppState;
use crate::engine::cloud::cloud_path::parse_cloud_uri;
use crate::engine::cloud::cloud_storage_registry::CloudStorageRegistry;
use crate::util::app_logger;

#[derive(Debug, Deserialize, IntoParams)]
pub struct DownloadQuery {
    pub os: Option<String>,
    pub artifact_id: Option<String>,
    pub token: Option<String>,
}

#[utoipa::path(
    get,
    path = "/api/v1/games/{id}/download",
    tag = "Downloads",
    params(
        ("id" = String, Path, description = "Game ID"),
        DownloadQuery
    ),
    responses(
        (status = 200, description = "Portable .zip binary stream"),
        (status = 404, description = "Build artifact not found")
    )
)]
pub async fn download_build(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
    Query(query): Query<DownloadQuery>,
) -> Result<Response, ApiError> {
    state.active_games.require(&id).await?;
    let artifact = if let Some(art_id) = query
        .artifact_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let found = state
            .artifact_repo
            .find_by_id(art_id)
            .await?
            .ok_or_else(|| ApiError::new(ErrorCode::BuildNotFound, format!("artifact '{}' not found", art_id)))?;
        if found.game_id != id {
            return Err(ApiError::new(
                ErrorCode::BuildNotFound,
                "artifact does not belong to requested game",
            ));
        }
        found
    } else {
        let target_os = query
            .os
            .as_deref()
            .map(TargetOs::from_storage_value)
            .unwrap_or(TargetOs::Windows);
        state
            .artifact_repo
            .find_current_for_game_os(&id, target_os)
            .await?
            .ok_or_else(|| {
                ApiError::new(
                    ErrorCode::BuildNotFound,
                    format!(
                        "no compiled {} build available for game '{}'",
                        target_os.as_str(),
                        id
                    ),
                )
            })?
    };

    let safe_filename: String = artifact
        .file_name
        .chars()
        .filter(|c| *c != '"' && *c != '\r' && *c != '\n')
        .collect();
    let disposition = format!("attachment; filename=\"{}\"", safe_filename);

    if let Some((provider_id, file_id)) = parse_cloud_uri(&artifact.file_path) {
        let settings = state.settings_repo.get_settings().await?;
        let provider = state
            .cloud_registry
            .get(provider_id)
            .ok_or_else(cloud_provider_unavailable)?;
        let creds = CloudStorageRegistry::credentials_from_config(&settings.cloud)?;

        let cloud_stream = provider
            .open_download_stream(&creds, &file_id)
            .await
            .map_err(ApiError::cloud_provider)?;

        app_logger::info(
            "downloads_handler::download_build",
            &format!(
                "user={} streaming game={} artifact={} directly from {}",
                user.username,
                id,
                artifact.file_name,
                provider.name()
            ),
        );

        let mut builder = Response::builder()
            .status(StatusCode::OK)
            .header(CONTENT_TYPE, HeaderValue::from_static("application/zip"))
            .header(CONTENT_DISPOSITION, disposition);
        if let Some(len) = cloud_stream.content_length.or((artifact.size_bytes > 0).then_some(artifact.size_bytes)) {
            builder = builder.header(CONTENT_LENGTH, len.to_string());
        }
        return builder
            .body(Body::from_stream(cloud_stream.stream))
            .map_err(|e| ApiError::internal(format!("failed to build cloud stream response: {}", e)));
    }

    let file = File::open(&artifact.file_path).await.map_err(|_| {
        ApiError::new(
            ErrorCode::BuildFileMissing,
            format!("artifact file '{}' missing from storage", artifact.file_name),
        )
    })?;

    let metadata = file
        .metadata()
        .await
        .map_err(|e| ApiError::internal(format!("failed to read artifact metadata: {}", e)))?;

    let stream = ReaderStream::new(file);
    let body = Body::from_stream(stream);

    app_logger::info(
        "downloads_handler::download_build",
        &format!(
            "user={} downloading game={} artifact={} ({} bytes)",
            user.username,
            id,
            artifact.file_name,
            metadata.len()
        ),
    );

    Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, HeaderValue::from_static("application/zip"))
        .header(CONTENT_LENGTH, metadata.len().to_string())
        .header(CONTENT_DISPOSITION, disposition)
        .body(body)
        .map_err(|e| ApiError::internal(format!("failed to build stream response: {}", e)))
}
