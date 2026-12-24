use axum::body::Bytes;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::http::HeaderValue;
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::api::auth_middleware::{AdminUser, AuthUser};
use crate::api::error::ApiError;
use crate::data::model::console_id::ConsoleId;
use crate::data::model::game::Game;
use crate::data::model::sse_event::SseEvent;
use crate::data::model::target_os::TargetOs;
use crate::data::model::user_role::UserRole;
use crate::di::app_state::AppState;
use crate::engine::cloud::cloud_path::parse_cloud_uri;
use crate::engine::cloud::cloud_storage_registry::CloudStorageRegistry;
use crate::util::app_logger;

#[derive(Debug, Deserialize, IntoParams)]
pub struct ListGamesQuery {
    pub console: Option<String>,
    pub status: Option<String>,
    pub q: Option<String>,
    pub sort: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct UpdateGameRequest {
    pub title: Option<String>,
    pub clear_cover: Option<bool>,
}

#[derive(Debug, Deserialize, Default, ToSchema)]
pub struct RecompileRequest {
    /// Build during quiet hours too.
    pub force: Option<bool>,
    /// Build only these platforms, which must be enabled in Settings. By default, every enabled one.
    pub targets: Option<Vec<TargetOs>>,
    /// Without `targets`: build only the enabled platforms that the game does not have yet.
    pub only_missing: Option<bool>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct GameDeletedResponse {
    pub deleted: bool,
}

#[utoipa::path(
    get,
    path = "/api/v1/games",
    tag = "Games",
    params(ListGamesQuery),
    responses((status = 200, description = "List games in library", body = [Game]))
)]
pub async fn list_games(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Query(query): Query<ListGamesQuery>,
) -> Result<Json<Vec<Game>>, ApiError> {
    let console = query
        .console
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .and_then(ConsoleId::from_storage_value);

    let mut games = state
        .game_repo
        .list(
            console,
            query.status.as_deref(),
            query.q.as_deref(),
            query.sort.as_deref(),
        )
        .await?;

    if user.role != UserRole::Admin {
        games = games.into_iter().map(Game::redact_for_user).collect();
    }

    Ok(Json(games))
}

#[utoipa::path(
    get,
    path = "/api/v1/games/{id}",
    tag = "Games",
    params(("id" = String, Path, description = "Game ID")),
    responses((status = 200, description = "Game details", body = Game))
)]
pub async fn get_game(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Game>, ApiError> {
    let game = state
        .game_repo
        .find_by_id(&id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("game '{}' not found", id)))?;

    let out = if user.role == UserRole::Admin {
        game
    } else {
        game.redact_for_user()
    };

    Ok(Json(out))
}

#[utoipa::path(
    patch,
    path = "/api/v1/games/{id}",
    tag = "Games",
    params(("id" = String, Path, description = "Game ID")),
    request_body = UpdateGameRequest,
    responses((status = 200, description = "Updated game", body = Game))
)]
pub async fn update_game(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Path(id): Path<String>,
    Json(req): Json<UpdateGameRequest>,
) -> Result<Json<Game>, ApiError> {
    let mut game = state
        .game_repo
        .find_by_id(&id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("game '{}' not found", id)))?;

    let mut title_changed = false;
    if let Some(title) = req.title {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            return Err(ApiError::BadRequest("title cannot be empty".to_string()));
        }
        title_changed = trimmed != game.title;
        game.title = trimmed.to_string();
        game.initials = Game::compute_initials(trimmed);
    }

    if req.clear_cover == Some(true) {
        if let Some(path) = game.cover_path.take() {
            let _ = std::fs::remove_file(path);
        }
        game.cover_url = None;
    }

    game.updated_at = Utc::now().to_rfc3339();
    let updated = state.game_repo.upsert(&game).await?;
    let _ = state
        .sse_tx
        .send(SseEvent::GameUpdated(Box::new(updated.clone())));
    if title_changed && updated.cover_path.is_none() && req.clear_cover != Some(true) {
        state
            .cover_fetcher
            .spawn_fetch_if_missing(updated.id.clone());
    }
    Ok(Json(updated))
}

#[utoipa::path(
    post,
    path = "/api/v1/games/{id}/cover",
    tag = "Games",
    params(("id" = String, Path, description = "Game ID")),
    responses((status = 200, description = "Updated game with cover", body = Game))
)]
pub async fn upload_cover(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Path(id): Path<String>,
    mut multipart: Multipart,
) -> Result<Json<Game>, ApiError> {
    let mut game = state
        .game_repo
        .find_by_id(&id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("game '{}' not found", id)))?;

    let mut image_payload: Option<(String, Option<String>, Vec<u8>)> = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::BadRequest(format!("invalid multipart form: {}", e)))?
    {
        let fname = field
            .file_name()
            .map(String::from)
            .unwrap_or_else(|| "cover.jpg".to_string());
        let content_type = field.content_type().map(String::from);
        let data = field
            .bytes()
            .await
            .map_err(|e| ApiError::BadRequest(format!("failed reading image bytes: {}", e)))?;
        if !data.is_empty() {
            image_payload = Some((fname, content_type, data.to_vec()));
            break;
        }
    }

    let (fname, content_type, data) =
        image_payload.ok_or_else(|| ApiError::BadRequest("no cover image file provided".to_string()))?;

    if data.len() > 15 * 1024 * 1024 {
        return Err(ApiError::PayloadTooLarge(
            "cover image exceeds 15 MiB limit".to_string(),
        ));
    }

    let ext = detect_image_extension(&fname, content_type.as_deref(), &data)
        .ok_or_else(|| ApiError::BadRequest("unsupported image format (use jpg, png, or webp)".to_string()))?;

    if let Some(old_path) = &game.cover_path {
        let _ = std::fs::remove_file(old_path);
    }

    let covers_dir = state.config.covers_dir();
    std::fs::create_dir_all(&covers_dir)
        .map_err(|e| ApiError::Internal(format!("failed to create covers dir: {}", e)))?;

    let cover_path = covers_dir.join(format!("{}.{}", game.id, ext));
    std::fs::write(&cover_path, &data)
        .map_err(|e| ApiError::Internal(format!("failed to write cover image: {}", e)))?;

    let ts = Utc::now().timestamp();
    game.cover_path = Some(cover_path.to_string_lossy().to_string());
    game.cover_url = Some(format!("/api/v1/games/{}/cover?v={}", game.id, ts));
    game.updated_at = Utc::now().to_rfc3339();

    let updated = state.game_repo.upsert(&game).await?;
    let _ = state
        .sse_tx
        .send(SseEvent::GameUpdated(Box::new(updated.clone())));
    Ok(Json(updated))
}

#[utoipa::path(
    post,
    path = "/api/v1/games/{id}/cover/fetch",
    tag = "Games",
    params(("id" = String, Path, description = "Game ID")),
    responses(
        (status = 200, description = "Fetched online cover art for game", body = Game),
        (status = 404, description = "Game or online cover not found")
    )
)]
pub async fn fetch_online_cover(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Path(id): Path<String>,
) -> Result<Json<Game>, ApiError> {
    match state.cover_fetcher.fetch_and_save_cover(&id, true).await {
        Ok(Some(updated)) => Ok(Json(updated)),
        Ok(None) => Err(ApiError::NotFound(
            "No online cover art was found for this title.".to_string(),
        )),
        Err(err) => Err(ApiError::from_engine_error(err)),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/games/{id}/cover",
    tag = "Games",
    params(("id" = String, Path, description = "Game ID")),
    responses(
        (status = 200, description = "Cover image bytes"),
        (status = 404, description = "Cover not found")
    )
)]
pub async fn get_cover(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let game = state
        .game_repo
        .find_by_id(&id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("game '{}' not found", id)))?;

    let cover_path = game
        .cover_path
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| ApiError::NotFound("game has no cover image".to_string()))?;

    let bytes = tokio::fs::read(cover_path)
        .await
        .map_err(|_| ApiError::NotFound("cover image file missing".to_string()))?;

    let mime = match std::path::Path::new(cover_path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        _ => "image/jpeg",
    };

    let mut resp = bytes.into_response();
    resp.headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static(mime));
    resp.headers_mut().insert(
        CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=300"),
    );
    Ok(resp)
}

#[utoipa::path(
    delete,
    path = "/api/v1/games/{id}",
    tag = "Games",
    params(("id" = String, Path, description = "Game ID")),
    responses((status = 200, description = "Game deleted", body = GameDeletedResponse))
)]
pub async fn delete_game(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Path(id): Path<String>,
) -> Result<Json<GameDeletedResponse>, ApiError> {
    let game = state
        .game_repo
        .find_by_id(&id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("game '{}' not found", id)))?;

    let settings = state.settings_repo.get_settings().await.unwrap_or_default();
    let cloud_creds = CloudStorageRegistry::credentials_from_config(&settings.cloud).ok();

    let artifacts = state.artifact_repo.delete_by_game(&id).await?;
    for art in artifacts {
        if let Some((pid, fid)) = parse_cloud_uri(&art.file_path) {
            if let (Some(prov), Some(creds)) = (state.cloud_registry.get(pid), cloud_creds.as_ref())
            {
                let _ = prov.delete_file(creds, &fid).await;
            }
        } else {
            let _ = std::fs::remove_file(&art.file_path);
        }
    }

    if let Some(rom) = &game.rom_path {
        if let Some((pid, fid)) = parse_cloud_uri(rom) {
            if let (Some(prov), Some(creds)) = (state.cloud_registry.get(pid), cloud_creds.as_ref())
            {
                let _ = prov.delete_file(creds, &fid).await;
            }
        } else {
            let _ = std::fs::remove_file(rom);
        }
    }
    if let Some(cover) = &game.cover_path {
        let _ = std::fs::remove_file(cover);
    }

    let game_builds_dir = state.config.builds_dir.join(&id);
    if game_builds_dir.exists() {
        let _ = std::fs::remove_dir_all(game_builds_dir);
    }

    state.game_repo.delete(&id).await?;
    state.scheduler.remove_work_folder(id.clone()).await;
    let _ = state.sse_tx.send(SseEvent::GameDeleted { id: id.clone() });
    state.scheduler.broadcast_server_status().await;

    app_logger::info("games_handler::delete_game", &format!("deleted game id={}", id));
    Ok(Json(GameDeletedResponse { deleted: true }))
}

#[utoipa::path(
    post,
    path = "/api/v1/games/{id}/search",
    tag = "Games",
    params(("id" = String, Path, description = "Game ID")),
    responses((status = 200, description = "Discovery started", body = Game))
)]
pub async fn search_game_projects(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Path(id): Path<String>,
) -> Result<Json<Game>, ApiError> {
    let updated = state
        .scheduler
        .trigger_discovery(id, false)
        .await
        .map_err(ApiError::from_engine_error)?;
    Ok(Json(updated))
}

#[utoipa::path(
    post,
    path = "/api/v1/games/{id}/recompile",
    tag = "Games",
    params(("id" = String, Path, description = "Game ID")),
    request_body(content = Option<RecompileRequest>, description = "Optional force flag and platforms to build"),
    responses(
        (status = 200, description = "Game queued for recompilation. If it is being built, it is built again afterwards", body = Game),
        (status = 400, description = "Invalid body, or a platform that is unknown or not enabled"),
        (status = 404, description = "Game not found"),
        (status = 409, description = "`only_missing`, but every enabled platform is already built")
    )
)]
pub async fn recompile_game(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Path(id): Path<String>,
    body: Bytes,
) -> Result<Json<Game>, ApiError> {
    let req: RecompileRequest = if body.is_empty() {
        RecompileRequest::default()
    } else {
        serde_json::from_slice(&body)
            .map_err(|e| ApiError::BadRequest(format!("invalid JSON body: {}", e)))?
    };

    let force = req.force.unwrap_or(false);
    let targets = requested_targets(&state, &id, &req).await?;
    let updated = match targets {
        Some(targets) => state.scheduler.enqueue_targets(id, force, targets).await,
        None => state.scheduler.enqueue_recompile(id, force).await,
    }
    .map_err(ApiError::from_engine_error)?;

    Ok(Json(updated))
}

/// The platforms that the request is limited to, or `None` for a full build.
async fn requested_targets(
    state: &AppState,
    game_id: &str,
    req: &RecompileRequest,
) -> Result<Option<Vec<TargetOs>>, ApiError> {
    let only_missing = req.only_missing.unwrap_or(false);
    if req.targets.is_none() && !only_missing {
        return Ok(None);
    }
    let enabled = state.settings_repo.get_settings().await?.target_os;
    let mut targets = enabled.enabled_targets();

    if let Some(requested) = &req.targets {
        if requested.is_empty() {
            return Err(ApiError::BadRequest(
                "targets must name at least one platform".to_string(),
            ));
        }
        if let Some(disabled) = requested.iter().find(|os| !enabled.get_os(**os)) {
            return Err(ApiError::BadRequest(format!(
                "{} is not enabled in Settings",
                disabled.display_name()
            )));
        }
        targets.retain(|os| requested.contains(os));
    } else {
        let game = state
            .game_repo
            .find_by_id(game_id)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("game {} not found", game_id)))?;
        targets.retain(|os| !game.os_ready.get_os(*os));
        if targets.is_empty() {
            return Err(ApiError::Conflict(
                "every enabled platform is already built".to_string(),
            ));
        }
    }
    Ok(Some(targets))
}

#[utoipa::path(
    post,
    path = "/api/v1/games/{id}/cancel",
    tag = "Games",
    params(("id" = String, Path, description = "Game ID")),
    responses(
        (status = 200, description = "Build cancelled; the builds that exist stay available", body = Game),
        (status = 404, description = "Game not found"),
        (status = 409, description = "The game has no queued or running build"),
        (status = 503, description = "Still cancelling; retry after the seconds in Retry-After")
    )
)]
pub async fn cancel_game_build(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Path(id): Path<String>,
) -> Result<Json<Game>, ApiError> {
    let cancelled = state
        .scheduler
        .cancel_build(&id)
        .await
        .map_err(ApiError::from_engine_error)?
        .ok_or_else(|| {
            ApiError::Conflict("the game has no queued or running build".to_string())
        })?;
    Ok(Json(cancelled))
}

fn detect_image_extension(
    file_name: &str,
    content_type: Option<&str>,
    bytes: &[u8],
) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47]) {
        return Some("png");
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("jpg");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("webp");
    }

    if let Some(ct) = content_type {
        let low = ct.to_ascii_lowercase();
        if low.contains("png") {
            return Some("png");
        }
        if low.contains("webp") {
            return Some("webp");
        }
        if low.contains("jpeg") || low.contains("jpg") {
            return Some("jpg");
        }
    }

    match std::path::Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => Some("png"),
        Some("webp") => Some("webp"),
        Some("jpg") | Some("jpeg") => Some("jpg"),
        _ => None,
    }
}
