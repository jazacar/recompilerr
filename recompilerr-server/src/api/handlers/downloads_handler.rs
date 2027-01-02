use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::header::{
    ACCEPT_RANGES, CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, ETAG,
};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures::TryStreamExt;
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use serde::Deserialize;
use utoipa::IntoParams;

use crate::api::auth_middleware::AuthUser;
use crate::api::downloads::build_source::{BuildSource, BuildVersion};
use crate::api::downloads::byte_range::{requested_bytes, RequestedBytes};
use crate::api::downloads::download_access::{invalid_link, DownloadAccess};
use crate::api::downloads::download_links::LINK_LIFETIME;
use crate::api::downloads::download_target::DownloadTarget;
use crate::api::error::ApiError;
use crate::data::model::build_artifact::BuildArtifact;
use crate::data::model::download_link::DownloadLink;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::gpu_vendor::GpuVendor;
use crate::data::model::target_os::TargetOs;
use crate::data::model::user::User;
use crate::di::app_state::AppState;
use crate::util::app_logger;

#[derive(Debug, Deserialize, IntoParams)]
pub struct DownloadQuery {
    pub os: Option<String>,
    /// Optional GPU vendor filter (`nvidia`, `amd_dedicated`, `amd_integrated`, `intel`).
    pub gpu: Option<String>,
    pub artifact_id: Option<String>,
    pub token: Option<String>,
    /// From a download link. It decides the file, so `os`, `gpu`, and `artifact_id` are ignored.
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
        (status = 200, description = "Portable .zip binary stream. `Accept-Ranges: bytes` says that a `Range` can be asked for, and `ETag` identifies the content"),
        (status = 206, description = "The part of the file in `Range`"),
        (status = 403, description = "The download link is not valid"),
        (status = 404, description = "Build artifact not found"),
        (status = 412, description = "The file is not the one of `If-Match`"),
        (status = 416, description = "The part is outside of the file")
    )
)]
pub async fn download_build(
    State(state): State<AppState>,
    DownloadAccess { user, link_target, ticket }: DownloadAccess,
    Path(id): Path<String>,
    Query(mut query): Query<DownloadQuery>,
    method: Method,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    match link_target {
        None => {}
        Some(DownloadTarget::Build { game_id, artifact_id }) if game_id == id => {
            query.artifact_id = Some(artifact_id);
        }
        Some(_) => return Err(invalid_link()),
    }
    let artifact = find_artifact(&state, &id, &query).await?;
    let source = BuildSource::open(&state, &artifact).await?;
    let etag = source.version.as_ref().map(|version| version.etag.clone());
    let is_head = method == Method::HEAD;

    let mut part = None;
    if let Some(BuildVersion { size, etag }) = &source.version {
        // The current build of a platform can be another one than in the last request
        let is_same_build = query.artifact_id.as_deref().is_some_and(|id| id.trim() == artifact.id);
        let can_join = ticket.as_ref().map_or(is_same_build, |ticket| {
            state.download_links.has_only_sent(ticket, etag)
        });
        match requested_bytes(&headers, etag, *size, can_join) {
            RequestedBytes::Changed => return Ok(StatusCode::PRECONDITION_FAILED.into_response()),
            // Only a GET has parts
            _ if is_head => {}
            RequestedBytes::Whole => {}
            RequestedBytes::Part(range) => part = Some(range),
            RequestedBytes::Outside => {
                let range = [(CONTENT_RANGE, format!("bytes */{}", size))];
                return Ok((StatusCode::RANGE_NOT_SATISFIABLE, range).into_response());
            }
        }
    }

    let known_size = source.version.as_ref().map(|version| version.size);
    let content = if is_head && known_size.is_some() {
        None
    } else {
        Some(source.read(part.clone()).await?)
    };
    let part = part.filter(|_| content.as_ref().is_some_and(|content| content.is_part));
    let length = content
        .as_ref()
        .and_then(|content| content.size)
        .or(part.as_ref().map(|part| part.end - part.start))
        .or(known_size)
        .or((artifact.size_bytes > 0).then_some(artifact.size_bytes));

    let safe_filename: String = artifact
        .file_name
        .chars()
        .filter(|c| *c != '"' && *c != '\r' && *c != '\n')
        .collect();
    let mut builder = Response::builder()
        .header(CONTENT_TYPE, "application/zip")
        .header(CONTENT_DISPOSITION, format!("attachment; filename=\"{}\"", safe_filename))
        // Without this header, Firefox asks for the rest anyway
        .header(ACCEPT_RANGES, if etag.is_some() { "bytes" } else { "none" });
    if let Some(length) = length {
        builder = builder.header(CONTENT_LENGTH, length);
    }
    if let Some(etag) = &etag {
        builder = builder.header(ETAG, etag);
    }
    if let (Some(part), Some(size)) = (&part, known_size) {
        let range = format!("bytes {}-{}/{}", part.start, part.end - 1, size);
        builder = builder.status(StatusCode::PARTIAL_CONTENT).header(CONTENT_RANGE, range);
    }

    let body = match content {
        Some(content) if !is_head => {
            let first_byte = part.as_ref().map_or(0, |part| part.start);
            app_logger::info(
                "downloads_handler::download_build",
                &format!(
                    "user={} downloading game={} artifact={} from byte {} ({} bytes)",
                    user.username,
                    id,
                    artifact.file_name,
                    first_byte,
                    length.map_or("unknown".to_string(), |length| length.to_string())
                ),
            );
            // Without a part, the length is the one of the content that is really sent
            let size = if part.is_some() { known_size } else { length };
            let mut connection = ticket
                .map(|ticket| state.download_links.start(&ticket, etag.as_deref(), size, first_byte));
            Body::from_stream(content.stream.inspect_ok(move |block| {
                if let Some(connection) = &mut connection {
                    connection.add_sent(block.len());
                }
            }))
        }
        _ => Body::empty(),
    };
    builder
        .body(body)
        .map_err(|e| ApiError::internal(format!("failed to build download response: {}", e)))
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
        let gpu_vendor = match query
            .gpu
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            None => None,
            Some(raw) => match GpuVendor::from_storage_value(raw) {
                Some(v) => Some(v),
                None => {
                    let allowed = GpuVendor::ALL.map(|v| v.as_str()).join(", ");
                    return Err(ApiError::invalid_request(format!(
                        "Unknown gpu '{}'. Allowed values: {}",
                        raw, allowed
                    )));
                }
            },
        };
        let found = if gpu_vendor.is_some() {
            state
                .artifact_repo
                .find_current_for_game_os_gpu(id, target_os, gpu_vendor)
                .await?
        } else {
            state
                .artifact_repo
                .find_current_for_game_os(id, target_os)
                .await?
        };
        found.ok_or_else(|| {
            let gpu_suffix = gpu_vendor
                .map(|v| format!(" ({})", v.as_str()))
                .unwrap_or_default();
            ApiError::new(
                ErrorCode::BuildNotFound,
                format!(
                    "no compiled {}{} build available for game '{}'",
                    target_os.as_str(),
                    gpu_suffix,
                    id
                ),
            )
        })?
    };
    Ok(artifact)
}
