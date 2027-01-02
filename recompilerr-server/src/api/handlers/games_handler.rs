use std::time::Duration;

use axum::extract::{Multipart, Path, Query, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::http::HeaderValue;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::{Deserialize, Serialize};
use tokio::task::JoinHandle;
use tokio::time::timeout;
use utoipa::{IntoParams, ToSchema};

use crate::api::auth_middleware::{AdminUser, AuthUser};
use crate::api::error::ApiError;
use crate::api::optional_json::OptionalJson;
use crate::data::model::ai_config_mode::AiConfigMode;
use crate::data::model::console_id::ConsoleId;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::game::Game;
use crate::data::model::game_status::GameStatus;
use crate::data::model::gpu_vendor::GpuVendor;
use crate::data::model::job_log::JobLog;
use crate::data::model::platform_repo_assignment::PlatformRepoAssignment;
use crate::data::model::platform_repo_status::PlatformRepoStatus;
use crate::data::model::project_candidate::ProjectCandidate;
use crate::data::model::sse_event::SseEvent;
use crate::data::model::target_os::TargetOs;
use crate::data::model::target_os_flags::TargetOsFlags;
use crate::data::model::user_role::UserRole;
use crate::di::app_state::AppState;
use crate::engine::ai::ai_runtime_config::AiRuntimeConfig;
use crate::engine::cloud::cloud_path::is_cloud_uri;
use crate::engine::console::console_adapter::ConsoleAdapter;
use crate::engine::console::console_registry::other_console_warning;
use crate::engine::cover::cover_store::{remove_cover_file, save_cover, CoverSave};
use crate::util::app_logger;

const MAX_COVER_MIB: usize = 15;
/// How long the deletion of a game waits for its files in the cloud. A large one can take minutes
const CLOUD_FILES_WAIT: Duration = Duration::from_secs(3);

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
    /// Repository URL of a candidate in `game.candidates` to select as the active project.
    pub selected_candidate_url: Option<String>,
    /// Moves the game to another console, and clears its projects and what is known about them. Its
    /// builds stay, but they are for the other console and may not work. It does not start a search.
    /// Not together with `selected_candidate_url`.
    pub console_id: Option<ConsoleId>,
}

#[derive(Debug, Deserialize, Default, ToSchema)]
pub struct RecompileRequest {
    /// Build during quiet hours too.
    pub force: Option<bool>,
    /// Build only these platforms, which must be enabled in Settings. By default, every enabled one.
    pub targets: Option<Vec<TargetOs>>,
    /// Without `targets`: build only the enabled platforms that the game does not have yet.
    pub only_missing: Option<bool>,
    /// Target GPU vendor for hardware-specific compilation optimizations.
    pub gpu_vendor: Option<GpuVendor>,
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
    responses(
        (status = 200, description = "List games in library", body = [Game]),
        (status = 400, description = "Unknown console filter")
    )
)]
pub async fn list_games(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Query(query): Query<ListGamesQuery>,
) -> Result<Json<Vec<Game>>, ApiError> {
    let console = match query.console.as_deref() {
        None | Some("") => None,
        Some(raw) => match ConsoleId::from_storage_value(raw) {
            Some(c) => Some(c),
            None => {
                let allowed = ConsoleId::ALL.map(|c| c.as_str()).join(", ");
                return Err(ApiError::invalid_request(format!(
                    "Unknown console '{}'. Allowed values: {}",
                    raw, allowed
                )));
            }
        },
    };

    let mut games = state
        .active_games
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
    let game = state.active_games.require(&id).await?;

    let out = if user.role == UserRole::Admin {
        game
    } else {
        game.redact_for_user()
    };

    Ok(Json(out))
}

/// Before `chosen` becomes the main project, gives an assignment to the platforms that only follow
/// the main project and cannot build `chosen`: the current project, if they can build that one.
fn keep_main_project_where_infeasible(
    game: &mut Game,
    chosen: &ProjectCandidate,
    enabled: &TargetOsFlags,
) {
    for target_os in enabled.enabled_targets() {
        let follows_main = game.assignment_for_target(target_os).is_none();
        if !follows_main || !chosen.feasible || chosen.verdict_for(target_os).feasible {
            continue;
        }
        let mut assignment = PlatformRepoAssignment::without_project(target_os);
        let current = game.repo.clone().filter(|repo| {
            let known = game.candidates.iter().find(|c| c.matches_url(&repo.url));
            known.is_none_or(|c| c.verdict_for(target_os).feasible)
        });
        if let Some(repo) = current {
            assignment.status = PlatformRepoStatus::Found;
            assignment.repo = Some(repo);
            assignment.strategy = game.strategy.clone();
        }
        game.platform_repos.push(assignment);
    }
}

fn move_to_console(
    state: &AppState,
    game: &mut Game,
    adapter: &dyn ConsoleAdapter,
    enabled: &TargetOsFlags,
) {
    let file_name = game.rom_file_name.clone().unwrap_or_default();
    let previous = state.console_registry.get(game.console_id);
    // A made-up ID looks like one of the old console
    if previous.and_then(|p| p.made_up_title_id(&file_name)).as_ref() == Some(&game.title_id) {
        if let Some(title_id) = adapter.made_up_title_id(&file_name) {
            game.title_id = title_id;
        }
    }
    let mut lines = vec![JobLog::now(
        "info",
        format!(
            "[Admin] Console changed from {} to {}. The projects of the game were cleared.",
            game.console_id.display_name(),
            adapter.name()
        ),
    )];
    game.change_console(adapter.id(), enabled);
    if let Some(warning) = other_console_warning(adapter.id(), &game.title_id, &[&file_name]) {
        lines.push(JobLog::now("warn", format!("[Admin] WARNING: {}", warning)));
    }
    JobLog::append_capped(&mut game.logs, lines);
}

pub async fn perform_update_game(
    state: &AppState,
    id: &str,
    title: Option<&str>,
    clear_cover: bool,
    selected_candidate_url: Option<&str>,
    console_id: Option<ConsoleId>,
) -> Result<Game, ApiError> {
    let title = title.map(str::trim);
    if title == Some("") {
        return Err(ApiError::new(
            ErrorCode::GameTitleEmpty,
            "title cannot be empty",
        ));
    }
    let selected_candidate_url = selected_candidate_url.map(str::trim);
    if selected_candidate_url == Some("") {
        return Err(ApiError::invalid_request(
            "selected_candidate_url cannot be empty",
        ));
    }
    let new_console = console_id.map(|id| state.console_registry.enabled(id)).transpose()?;
    if new_console.is_some() && selected_candidate_url.is_some() {
        return Err(ApiError::invalid_request(
            "console_id and selected_candidate_url cannot be changed together",
        ));
    }
    let entry = state.storage_gate.enter().await;
    state.active_games.require(id).await?;
    let enabled_targets = if selected_candidate_url.is_some() || new_console.is_some() {
        Some(state.settings_repo.get_settings().await?.target_os)
    } else {
        None
    };

    let mut title_changed = false;
    let mut removed_cover = None;
    let mut candidate_missing = false;
    let mut is_busy = false;
    let updated = state
        .game_repo
        .update(id, &mut |game| {
            if let Some(adapter) = new_console.as_ref().filter(|c| c.id() != game.console_id) {
                is_busy = game.status.is_working();
                if is_busy {
                    return false;
                }
                let enabled = enabled_targets.clone().unwrap_or_default();
                move_to_console(state, game, adapter.as_ref(), &enabled);
            }
            if let Some(target_url) = selected_candidate_url {
                let Some(idx) = game
                    .candidates
                    .iter()
                    .position(|c| c.matches_url(target_url))
                else {
                    candidate_missing = true;
                    return false;
                };
                game.candidates[idx].clear_discards();
                let chosen = game.candidates[idx].clone();
                if let Some(enabled) = &enabled_targets {
                    keep_main_project_where_infeasible(game, &chosen, enabled);
                }
                game.repo = Some(chosen.repo.clone());
                game.strategy = chosen.strategy.clone();
                for assignment in &mut game.platform_repos {
                    let verdict = chosen.verdict_for(assignment.target_os);
                    // A project that no platform can build is an explicit choice of the admin.
                    // Otherwise, the platforms that cannot build it keep what they have.
                    if chosen.feasible && !verdict.feasible {
                        continue;
                    }
                    assignment.repo = Some(chosen.repo.clone());
                    assignment.strategy = verdict.strategy;
                    assignment.status = PlatformRepoStatus::Found;
                    assignment.upstream = None;
                    assignment.search_pending = false;
                }
                game.error_diagnosis = None;
                if game.status == GameStatus::Failed {
                    if let Some(enabled) = &enabled_targets {
                        game.settle_status(enabled);
                    }
                }
                JobLog::append_capped(
                    &mut game.logs,
                    [JobLog::now(
                        "info",
                        format!(
                            "[Admin] Selected project candidate {} ({}).",
                            chosen.repo.name, chosen.repo.url
                        ),
                    )],
                );
            }
            if let Some(title) = title {
                title_changed = title != game.title;
                game.title = title.to_string();
                game.initials = Game::compute_initials(title);
            }
            if clear_cover {
                removed_cover = game.cover_path.take();
            }
            true
        })
        .await?
        .ok_or_else(|| ApiError::new(ErrorCode::GameNotFound, format!("game '{}' not found", id)))?;
    if is_busy {
        return Err(ApiError::new(
            ErrorCode::GameBusy,
            "the game is being searched or built: wait for it, or cancel it, before changing its console",
        ));
    }
    if candidate_missing {
        return Err(ApiError::invalid_request(format!(
            "selected candidate '{}' was not found in this game's candidates",
            selected_candidate_url.unwrap_or_default()
        )));
    }
    remove_cover_file(removed_cover.as_deref());
    let _ = state
        .sse_tx
        .send(SseEvent::GameUpdated(Box::new(updated.clone())));
    drop(entry);
    if title_changed && updated.cover_path.is_none() && !clear_cover {
        state
            .cover_fetcher
            .spawn_fetch_if_missing(updated.id.clone());
    }
    Ok(updated)
}

#[utoipa::path(
    patch,
    path = "/api/v1/games/{id}",
    tag = "Games",
    params(("id" = String, Path, description = "Game ID")),
    request_body = UpdateGameRequest,
    responses(
        (status = 200, description = "Updated game", body = Game),
        (status = 409, description = "The console cannot change while the game is being searched or built (`game_busy`)")
    )
)]
pub async fn update_game(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Path(id): Path<String>,
    Json(req): Json<UpdateGameRequest>,
) -> Result<Json<Game>, ApiError> {
    let updated = perform_update_game(
        &state,
        &id,
        req.title.as_deref(),
        req.clear_cover == Some(true),
        req.selected_candidate_url.as_deref(),
        req.console_id,
    )
    .await?;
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
    let mut image_payload: Option<(String, Option<String>, Vec<u8>)> = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::from_multipart("invalid multipart form", e))?
    {
        let fname = field
            .file_name()
            .map(String::from)
            .unwrap_or_else(|| "cover.jpg".to_string());
        let content_type = field.content_type().map(String::from);
        let data = field
            .bytes()
            .await
            .map_err(|e| ApiError::from_multipart("failed reading image bytes", e))?;
        if !data.is_empty() {
            image_payload = Some((fname, content_type, data.to_vec()));
            break;
        }
    }

    let (fname, content_type, data) =
        image_payload.ok_or_else(|| ApiError::new(ErrorCode::CoverMissing, "no cover image file provided"))?;

    if data.len() > MAX_COVER_MIB * 1024 * 1024 {
        return Err(ApiError::new(
            ErrorCode::CoverTooLarge,
            format!("cover image exceeds {} MiB limit", MAX_COVER_MIB),
        )
        .with("max_mib", MAX_COVER_MIB));
    }

    let ext = detect_image_extension(&fname, content_type.as_deref(), &data)
        .ok_or_else(|| {
            ApiError::new(
                ErrorCode::CoverFormatUnsupported,
                "unsupported image format (use jpg, png, or webp)",
            )
        })?;

    // Only now, so that a slow client does not delay a change of storage mode
    let _entry = state.storage_gate.enter().await;
    state.active_games.require(&id).await?;
    let result = save_cover(
        state.game_repo.as_ref(),
        &state.config.covers_dir(),
        &id,
        ext,
        &data,
        true,
    )
    .await?;
    let updated = match result {
        CoverSave::Saved(game) | CoverSave::Kept(game) => game,
        CoverSave::NoGame => {
            return Err(ApiError::new(ErrorCode::GameNotFound, format!("game '{}' not found", id)));
        }
    };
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
    let _work = state.storage_gate.enter().await.start_work();
    match state.cover_fetcher.fetch_and_save_cover(&id, true).await {
        Ok(Some(updated)) => Ok(Json(updated)),
        Ok(None) => Err(ApiError::new(
            ErrorCode::CoverNotFoundOnline,
            "No online cover art was found for this title.",
        )),
        Err(err) => Err(err.into()),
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
    let game = state.active_games.require(&id).await?;

    let cover_path = game
        .cover_path
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| ApiError::new(ErrorCode::CoverNotFound, "game has no cover image"))?;

    let bytes = tokio::fs::read(cover_path)
        .await
        .map_err(|_| ApiError::new(ErrorCode::CoverNotFound, "cover image file missing"))?;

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

/// Deletes a game with its files. The ones of the cloud can still be there when this returns: then the
/// server goes on with them, and tries again later if it fails.
pub async fn perform_delete_game(state: &AppState, id: &str) -> Result<Game, ApiError> {
    let (state, id) = (state.clone(), id.to_string());
    // To the end, also if the client leaves
    let (game, cloud_files) = tokio::spawn(async move { delete_game_and_start_files(&state, &id).await })
        .await
        .map_err(|e| ApiError::internal(format!("the deletion of the game failed: {e}")))??;
    let _ = timeout(CLOUD_FILES_WAIT, cloud_files).await;
    Ok(game)
}

/// The task deletes the files of the game in the cloud.
async fn delete_game_and_start_files(
    state: &AppState,
    id: &str,
) -> Result<(Game, JoinHandle<()>), ApiError> {
    let work = state.storage_gate.enter().await.start_work();
    let game = state.active_games.require(id).await?;

    let settings = state.settings_repo.get_settings().await?;
    let library = state.cloud_packages.hold_library().await;
    let builds = state.artifact_repo.list_by_game(id).await?;
    let files = builds.into_iter().map(|build| build.file_path).chain(game.rom_path.clone());
    let (cloud_files, local_files): (Vec<_>, Vec<_>) = files.partition(|path| is_cloud_uri(path));
    let deletion = state.cloud_deletions.start_files(cloud_files).await?;

    library.discard_game(id).await?;
    state.artifact_repo.delete_by_game(id).await?;
    for path in local_files {
        let _ = std::fs::remove_file(path);
    }
    let game_builds_dir = state.config.builds_dir.join(id);
    if game_builds_dir.exists() {
        let _ = std::fs::remove_dir_all(game_builds_dir);
    }

    // The cover may have changed since the game was read
    let deleted = state.game_repo.delete(id).await?;
    drop(library);
    let cloud_files = tokio::spawn(async move {
        deletion.run(&settings.cloud).await;
        // Until here, the provider stays connected
        drop(work);
    });
    remove_cover_file(deleted.and_then(|g| g.cover_path).as_deref());
    // A job that is still running removes what it writes later
    state.config.build_logs().delete_game(id);
    state.scheduler.remove_work_folder(id.to_string()).await;
    let _ = state.sse_tx.send(SseEvent::GameDeleted(Box::new(game.clone())));
    state.scheduler.broadcast_server_status().await;

    app_logger::info("games_handler::perform_delete_game", &format!("deleted game id={}", id));
    Ok((game, cloud_files))
}

#[utoipa::path(
    delete,
    path = "/api/v1/games/{id}",
    tag = "Games",
    params(("id" = String, Path, description = "Game ID")),
    responses(
        (status = 200, description = "Game deleted. The server goes on with its files in the cloud if they take more than a few seconds, and tries again later if one fails", body = GameDeletedResponse)
    )
)]
pub async fn delete_game(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Path(id): Path<String>,
) -> Result<Json<GameDeletedResponse>, ApiError> {
    perform_delete_game(&state, &id).await?;
    Ok(Json(GameDeletedResponse { deleted: true }))
}

#[utoipa::path(
    post,
    path = "/api/v1/games/{id}/search",
    tag = "Games",
    params(("id" = String, Path, description = "Game ID")),
    responses(
        (status = 200, description = "Discovery started", body = Game),
        (status = 400, description = "Requesting user has no valid personal AI configuration in per_user mode"),
        (status = 403, description = "Admin role required when ai_config_mode is global")
    )
)]
pub async fn search_game_projects(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Game>, ApiError> {
    let settings = state.settings_repo.get_settings().await?;
    if settings.ai_config_mode == AiConfigMode::Global && user.role != UserRole::Admin {
        return Err(ApiError::new(
            ErrorCode::AdminRequired,
            "administrator privileges required",
        ));
    }
    AiRuntimeConfig::resolve_for_job(
        &settings,
        &state.config,
        state.user_ai_repo.as_ref(),
        Some(&user.id),
    )
    .await?;

    let updated = state
        .scheduler
        .trigger_discovery_for_user(id, false, Some(user.id.clone()))
        .await?;
    Ok(Json(if user.role == UserRole::Admin {
        updated
    } else {
        updated.redact_for_user()
    }))
}

#[utoipa::path(
    post,
    path = "/api/v1/games/{id}/projects/refresh",
    tag = "Games",
    params(("id" = String, Path, description = "Game ID")),
    responses(
        (status = 200, description = "Upstream project metadata refreshed", body = Game),
        (status = 404, description = "Game not found")
    )
)]
pub async fn refresh_game_projects(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Path(id): Path<String>,
) -> Result<Json<Game>, ApiError> {
    let _work = state.storage_gate.enter().await.start_work();
    state.active_games.require(&id).await?;
    let updated = state
        .discovery_service
        .refresh_project_metadata(&id)
        .await?;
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
        (status = 400, description = "Invalid body, platform not enabled, or requesting user has no valid personal AI config in per_user mode"),
        (status = 403, description = "Admin role required when ai_config_mode is global"),
        (status = 404, description = "Game not found"),
        (status = 409, description = "`only_missing`, but every enabled platform is already built")
    )
)]
pub async fn recompile_game(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
    body: Result<OptionalJson<RecompileRequest>, ApiError>,
) -> Result<Json<Game>, ApiError> {
    let settings = state.settings_repo.get_settings().await?;
    if settings.ai_config_mode == AiConfigMode::Global && user.role != UserRole::Admin {
        return Err(ApiError::new(
            ErrorCode::AdminRequired,
            "administrator privileges required",
        ));
    }

    let OptionalJson(req) = body?;

    AiRuntimeConfig::resolve_for_job(
        &settings,
        &state.config,
        state.user_ai_repo.as_ref(),
        Some(&user.id),
    )
    .await?;

    let force = req.force.unwrap_or(false);
    let gpu_vendor = req.gpu_vendor;
    let targets = requested_targets(&state, &id, &req).await?;
    let updated = match targets {
        Some(targets) => {
            state
                .scheduler
                .enqueue_targets_for_user(id, force, targets, gpu_vendor, Some(user.id.clone()))
                .await
        }
        None => {
            state
                .scheduler
                .enqueue_recompile_for_user(id, force, gpu_vendor, Some(user.id.clone()))
                .await
        }
    }?;

    Ok(Json(if user.role == UserRole::Admin {
        updated
    } else {
        updated.redact_for_user()
    }))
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
            return Err(ApiError::new(
                ErrorCode::TargetsEmpty,
                "targets must name at least one platform",
            ));
        }
        if let Some(disabled) = requested.iter().find(|os| !enabled.get_os(**os)) {
            return Err(ApiError::new(
                ErrorCode::TargetNotEnabled,
                format!("{} is not enabled in Settings", disabled.display_name()),
            )
            .with("target", disabled.display_name()));
        }
        targets.retain(|os| requested.contains(os));
    } else {
        let game = state.active_games.require(game_id).await?;
        targets.retain(|os| !game.os_ready.get_os(*os));
        if targets.is_empty() {
            return Err(ApiError::new(
                ErrorCode::TargetsAlreadyBuilt,
                "every enabled platform is already built",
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
        .await?
        .ok_or_else(|| {
            ApiError::new(ErrorCode::NoActiveBuild, "the game has no queued or running build")
        })?;
    Ok(Json(cancelled))
}

#[utoipa::path(
    post,
    path = "/api/v1/games/{id}/pending-uploads/retry",
    tag = "Games",
    params(("id" = String, Path, description = "Game ID")),
    responses(
        (status = 200, description = "The uploads of the finished builds of the game start now. Their result comes in the events of the game", body = Game),
        (status = 404, description = "Game not found, or it has no build that waits for its upload")
    )
)]
pub async fn retry_pending_uploads(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Path(id): Path<String>,
) -> Result<Json<Game>, ApiError> {
    state.scheduler.retry_uploads(&id).await?.map(Json).ok_or_else(no_pending_upload)
}

#[utoipa::path(
    delete,
    path = "/api/v1/games/{id}/pending-uploads/{upload_id}",
    tag = "Games",
    params(
        ("id" = String, Path, description = "Game ID"),
        ("upload_id" = String, Path, description = "ID of the pending upload")
    ),
    responses(
        (status = 200, description = "The finished build was deleted, and its disk space is free", body = Game),
        (status = 404, description = "Game not found, or that build does not wait for its upload, also if it ended just before")
    )
)]
pub async fn discard_pending_upload(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Path((id, upload_id)): Path<(String, String)>,
) -> Result<Json<Game>, ApiError> {
    state.scheduler.discard_upload(&id, &upload_id).await?.map(Json).ok_or_else(no_pending_upload)
}

#[utoipa::path(
    delete,
    path = "/api/v1/games/{id}/builds/{build_id}",
    tag = "Games",
    params(
        ("id" = String, Path, description = "Game ID"),
        ("build_id" = String, Path, description = "ID of the build")
    ),
    responses(
        (status = 200, description = "The build was deleted. The game, its ROM and its other builds stay, and the newest one that is left for that platform is now the current one. The server goes on with its file in the cloud if it takes more than a few seconds, and tries again later if it fails", body = Game),
        (status = 403, description = "Only for administrators"),
        (status = 404, description = "Game not found, or it has no such build (`build_not_found`)"),
        (status = 409, description = "The game is being searched or built, or waits for that (`game_busy`), or the build is being exported (`build_in_use`)")
    )
)]
pub async fn delete_build(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Path((id, build_id)): Path<(String, String)>,
) -> Result<Json<Game>, ApiError> {
    Ok(Json(state.scheduler.delete_build(&id, &build_id).await?))
}

fn no_pending_upload() -> ApiError {
    ApiError::new(ErrorCode::PendingUploadNotFound, "no finished build waits for its upload")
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
