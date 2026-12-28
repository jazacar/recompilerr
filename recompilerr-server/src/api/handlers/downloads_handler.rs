use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE};
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use serde::Deserialize;
use tokio::fs::File;
use tokio_util::io::ReaderStream;
use utoipa::IntoParams;

use crate::api::auth_middleware::AuthUser;
use crate::api::downloads::download_access::{invalid_link, DownloadAccess};
use crate::api::downloads::download_links::LINK_LIFETIME;
use crate::api::downloads::download_target::DownloadTarget;
use crate::api::error::ApiError;
use crate::api::handlers::cloud_handler::cloud_provider_unavailable;
use crate::data::model::build_artifact::BuildArtifact;
use crate::data::model::download_link::DownloadLink;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::target_os::TargetOs;
use crate::data::model::user::User;
use crate::di::app_state::AppState;
use crate::engine::cloud::cloud_path::parse_cloud_uri;
use crate::util::app_logger;

#[derive(Debug, Deserialize, IntoParams)]
pub struct DownloadQuery {
    pub os: Option<String>,
    pub artifact_id: Option<String>,
    pub token: Option<String>,
    /// From a download link. It decides the file, so `os` and `artifact_id` are ignored.
    pub ticket: Option<String>,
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
        (status = 403, description = "The download link is not valid"),
        (status = 404, description = "Build artifact not found")
    )
)]
pub async fn download_build(
    State(state): State<AppState>,
    DownloadAccess { user, link_target }: DownloadAccess,
    Path(id): Path<String>,
    Query(mut query): Query<DownloadQuery>,
) -> Result<Response, ApiError> {
    match link_target {
        None => {}
        Some(DownloadTarget::Build { game_id, artifact_id }) if game_id == id => {
            query.artifact_id = Some(artifact_id);
        }
        Some(_) => return Err(invalid_link()),
    }
    let artifact = find_artifact(&state, &id, &query).await?;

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
        let creds = state.cloud_registry.credentials_for(&settings.cloud)?;

        let cloud_stream = provider.open_download_stream(&creds, &file_id).await?;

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

#[utoipa::path(
    post,
    path = "/api/v1/games/{id}/download",
    tag = "Downloads",
    params(
        ("id" = String, Path, description = "Game ID"),
        ("os" = Option<String>, Query, description = "Platform of the build"),
        ("artifact_id" = Option<String>, Query, description = "A build other than the current one")
    ),
    responses(
        (status = 200, description = "Short-lived link to download that build", body = DownloadLink),
        (status = 404, description = "Build artifact not found")
    )
)]
pub async fn create_download_link(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
    Query(query): Query<DownloadQuery>,
) -> Result<Response, ApiError> {
    let artifact = find_artifact(&state, &id, &query).await?;
    let path = format!("/api/v1/games/{}/download", encode_segment(&id));
    let target = DownloadTarget::Build { game_id: id, artifact_id: artifact.id };
    Ok(link_response(&state, &user, &path, target))
}

const SEGMENT: &AsciiSet =
    &NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_').remove(b'~');

pub fn encode_segment(segment: &str) -> String {
    utf8_percent_encode(segment, SEGMENT).to_string()
}

/// Creates the link of a file that the user can download.
pub fn link_response(state: &AppState, user: &User, path: &str, target: DownloadTarget) -> Response {
    let ticket = state.download_links.create(&user.id, target);
    let link = DownloadLink {
        url: format!("{}?ticket={}", path, ticket),
        expires_in_secs: LINK_LIFETIME.as_secs(),
    };
    ([(CACHE_CONTROL, "no-store")], Json(link)).into_response()
}

async fn find_artifact(
    state: &AppState,
    id: &str,
    query: &DownloadQuery,
) -> Result<BuildArtifact, ApiError> {
    state.active_games.require(id).await?;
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
            .find_current_for_game_os(id, target_os)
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
    Ok(artifact)
}
