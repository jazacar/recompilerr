use std::path::PathBuf;
use std::time::Instant;

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use tokio::fs::OpenOptions;
use tokio::io::{AsyncSeekExt, AsyncWriteExt, SeekFrom};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::api::auth_middleware::AdminUser;
use crate::api::error::ApiError;
use crate::api::handlers::cloud_handler::cloud_provider_unavailable;
use crate::data::model::console_id::ConsoleId;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::game::Game;
use crate::data::model::game_status::GameStatus;
use crate::data::model::job_log::JobLog;
use crate::data::model::sse_event::SseEvent;
use crate::data::model::target_os_flags::TargetOsFlags;
use crate::data::model::upload_session::UploadSession;
use crate::di::app_state::AppState;
use crate::engine::cloud::cloud_path::format_cloud_uri;
use crate::engine::cloud::cloud_storage_registry::CloudStorageRegistry;
use crate::engine::storage::cloud_folder::CloudFolder;
use crate::engine::storage::storage_scope::StorageScope;
use crate::util::app_logger;
use crate::util::file_storage::sha256_file;
use crate::util::zip_crypto::encrypt_zip_aes256_streaming;

pub const DEFAULT_CHUNK_SIZE: u64 = 16 * 1024 * 1024;
pub const MAX_CHUNK_SIZE: usize = 64 * 1024 * 1024;

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateUploadRequest {
    pub file_name: String,
    pub total_bytes: u64,
    pub console_id: ConsoleId,
    pub game_name: Option<String>,
    pub auto_recompile: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CancelUploadResponse {
    pub canceled: bool,
}

#[utoipa::path(
    post,
    path = "/api/v1/uploads",
    tag = "Uploads",
    request_body = CreateUploadRequest,
    responses((status = 201, description = "Upload session created", body = UploadSession))
)]
pub async fn create_upload(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Json(req): Json<CreateUploadRequest>,
) -> Result<(StatusCode, Json<UploadSession>), ApiError> {
    let adapter = state
        .console_registry
        .get(req.console_id)
        .ok_or_else(|| unsupported_console(req.console_id))?;

    if !adapter.enabled() {
        return Err(ApiError::new(
            ErrorCode::ConsoleNotEnabled,
            format!("{} is not enabled yet", adapter.name()),
        )
        .with("console", adapter.name()));
    }

    let file_name = req.file_name.trim().to_string();
    if file_name.is_empty() || !file_name.to_ascii_lowercase().ends_with(".zip") {
        return Err(ApiError::new(
            ErrorCode::FileNotZip,
            "uploaded game dump must be a .zip archive",
        ));
    }

    let id = format!("up-{}", Uuid::new_v4().simple());
    let uploads_dir = state.config.uploads_dir();
    std::fs::create_dir_all(&uploads_dir)
        .map_err(|e| ApiError::internal(format!("failed to create uploads dir: {}", e)))?;

    let temp_path = uploads_dir.join(format!("{}.part", id));
    tokio::fs::File::create(&temp_path)
        .await
        .map_err(|e| ApiError::internal(format!("failed to create temp upload file: {}", e)))?;

    // Until the session is stored, or the storage mode could change without seeing it
    let _entry = state.storage_gate.enter().await;
    let storage_scope = state.active_games.scope().await?;
    let session = UploadSession {
        id: id.clone(),
        file_name,
        game_name: req
            .game_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from),
        console_id: req.console_id,
        uploaded_bytes: 0,
        total_bytes: req.total_bytes,
        chunk_size: DEFAULT_CHUNK_SIZE,
        auto_recompile: req.auto_recompile,
        temp_path: temp_path.to_string_lossy().to_string(),
        created_at: Utc::now().to_rfc3339(),
        storage_scope,
        last_activity: Instant::now(),
    };

    state
        .upload_sessions
        .write()
        .await
        .insert(id.clone(), session.clone());

    app_logger::info(
        "upload_handler::create_upload",
        &format!(
            "started upload id={} file={} total_bytes={}",
            session.id, session.file_name, session.total_bytes
        ),
    );

    Ok((StatusCode::CREATED, Json(session)))
}

#[utoipa::path(
    patch,
    path = "/api/v1/uploads/{id}",
    tag = "Uploads",
    params(("id" = String, Path, description = "Upload session ID")),
    request_body(content = Vec<u8>, content_type = "application/octet-stream", description = "Raw binary chunk"),
    responses((status = 200, description = "Updated upload progress", body = UploadSession))
)]
pub async fn upload_chunk(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<UploadSession>, ApiError> {
    if body.len() > MAX_CHUNK_SIZE {
        return Err(ApiError::new(
            ErrorCode::ChunkTooLarge,
            format!("chunk exceeds maximum allowed size of {} bytes", MAX_CHUNK_SIZE),
        )
        .with("max_mib", MAX_CHUNK_SIZE / (1024 * 1024)));
    }

    let (temp_path, current_uploaded) = {
        let mut sessions = state.upload_sessions.write().await;
        let session = sessions
            .get_mut(&id)
            .ok_or_else(|| upload_not_found(&id))?;
        session.last_activity = Instant::now();
        (PathBuf::from(&session.temp_path), session.uploaded_bytes)
    };

    let offset: u64 = match headers.get("x-chunk-offset") {
        Some(val) => val
            .to_str()
            .map_err(|_| ApiError::invalid_request("invalid X-Chunk-Offset header"))?
            .trim()
            .parse::<u64>()
            .map_err(|_| ApiError::invalid_request("X-Chunk-Offset must be a non-negative integer"))?,
        None => current_uploaded,
    };

    if offset > current_uploaded {
        return Err(ApiError::new(
            ErrorCode::ChunkOffsetInvalid,
            format!(
                "chunk offset {} exceeds current uploaded_bytes {}",
                offset, current_uploaded
            ),
        )
        .with("offset", offset)
        .with("uploaded_bytes", current_uploaded));
    }

    let mut file = OpenOptions::new()
        .write(true)
        .open(&temp_path)
        .await
        .map_err(|e| ApiError::internal(format!("failed to open temp upload file: {}", e)))?;

    file.seek(SeekFrom::Start(offset))
        .await
        .map_err(|e| ApiError::internal(format!("seek failed: {}", e)))?;
    file.write_all(&body)
        .await
        .map_err(|e| ApiError::internal(format!("write chunk failed: {}", e)))?;
    file.flush()
        .await
        .map_err(|e| ApiError::internal(format!("flush chunk failed: {}", e)))?;

    let new_end = offset.saturating_add(body.len() as u64);

    let updated = {
        let mut sessions = state.upload_sessions.write().await;
        let session = sessions
            .get_mut(&id)
            .ok_or_else(|| upload_not_found(&id))?;
        session.uploaded_bytes = session.uploaded_bytes.max(new_end);
        session.last_activity = Instant::now();
        session.clone()
    };

    Ok(Json(updated))
}

#[utoipa::path(
    post,
    path = "/api/v1/uploads/{id}/complete",
    tag = "Uploads",
    params(("id" = String, Path, description = "Upload session ID")),
    responses(
        (status = 201, description = "Upload completed and game created", body = Game),
        (status = 409, description = "The storage mode changed since the upload started")
    )
)]
pub async fn complete_upload(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<Game>), ApiError> {
    let session = {
        let sessions = state.upload_sessions.read().await;
        sessions
            .get(&id)
            .cloned()
            .ok_or_else(|| upload_not_found(&id))?
    };

    if session.uploaded_bytes == 0 {
        return Err(ApiError::new(
            ErrorCode::UploadEmpty,
            "cannot complete an empty upload",
        ));
    }

    if session.total_bytes > 0 && session.uploaded_bytes < session.total_bytes {
        return Err(ApiError::new(
            ErrorCode::UploadIncomplete,
            format!(
                "upload incomplete: received {} of {} bytes",
                session.uploaded_bytes, session.total_bytes
            ),
        )
        .with("uploaded_bytes", session.uploaded_bytes)
        .with("total_bytes", session.total_bytes));
    }

    let adapter = state
        .console_registry
        .get(session.console_id)
        .ok_or_else(|| ApiError::internal("console adapter missing"))?;

    let entry = state.storage_gate.enter().await;
    let settings = state.settings_repo.get_settings().await?;
    if session.storage_scope != StorageScope::active(&settings.cloud) {
        return Err(ApiError::new(
            ErrorCode::UploadStorageChanged,
            "The storage mode changed since this upload started. Change it back to complete the \
             upload, or cancel it and upload the file again.",
        ));
    }
    let _work = entry.start_work(); // the mode cannot change until the game is stored
    drop(entry);
    let zip_pw = settings
        .cloud
        .zip_password_raw
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);

    let temp_path = PathBuf::from(&session.temp_path);
    let inspection = adapter
        .inspect_rom_archive_with_password(&temp_path, &session.file_name, zip_pw.as_deref())?;

    let title = session
        .game_name
        .clone()
        .or(inspection.inferred_title)
        .unwrap_or_else(|| session.file_name.clone());

    // IDs are unique among the games of every storage mode
    let base_slug = Game::slugify(&title);
    let game_id = if state.game_repo.find_by_id(&base_slug).await?.is_none() {
        base_slug
    } else {
        format!("{}-{}", base_slug, &Uuid::new_v4().simple().to_string()[..6])
    };

    let safe_name: String = session
        .file_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();

    let rom_sha256 = sha256_file(&temp_path).unwrap_or_else(|_| "verified".to_string());

    let (stored_rom_path, storage_log) =
        if let Some(provider_id) = session.storage_scope.cloud_provider() {
            let pw = zip_pw.clone().ok_or_else(|| {
                ApiError::new(
                    ErrorCode::CloudZipPasswordMissing,
                    "Cloud storage is active, but the ZIP password (AES-256) is missing in Settings → Storage.",
                )
            })?;
            let provider = state
                .cloud_registry
                .get(provider_id)
                .ok_or_else(cloud_provider_unavailable)?;
            let creds = CloudStorageRegistry::credentials_from_config(&settings.cloud)?;

            let enc_tmp = state
                .config
                .uploads_dir()
                .join(format!("cloud_upload_enc_{}.zip", Uuid::new_v4().simple()));
            let enc_res = tokio::task::spawn_blocking({
                let src = temp_path.clone();
                let dst = enc_tmp.clone();
                let p = pw.clone();
                move || encrypt_zip_aes256_streaming(&src, &dst, Some(&p), &p)
            })
            .await
            .map_err(|e| ApiError::internal(format!("encrypt task failed: {}", e)))?;
            if let Err(err) = enc_res {
                let _ = std::fs::remove_file(&enc_tmp);
                return Err(err.into());
            }

            let cloud_name = format!("{}_{}", game_id, safe_name);
            let uploaded = async {
                let folder_id = CloudFolder::Roms
                    .ensure(
                        provider.as_ref(),
                        &creds,
                        &settings.cloud,
                        state.settings_repo.as_ref(),
                    )
                    .await?;
                provider
                    .upload_file_streaming(&creds, &enc_tmp, &cloud_name, &folder_id)
                    .await
            }
            .await;
            let _ = std::fs::remove_file(&enc_tmp);
            // If it failed, the received file stays, so that the client can complete the upload again
            let uploaded = uploaded.map_err(ApiError::cloud_provider)?;
            let _ = std::fs::remove_file(&temp_path);

            (
                format_cloud_uri(provider_id, &uploaded.file_id),
                format!(
                    "[Cloud] Uploaded with AES-256 encryption to {} ({}, {} bytes) — no permanent copy on local disk.",
                    provider.name(),
                    settings.cloud.roms_folder_name,
                    uploaded.size_bytes
                ),
            )
        } else {
            let console_roms_dir = state.config.roms_dir.join(session.console_id.as_str());
            std::fs::create_dir_all(&console_roms_dir)
                .map_err(|e| ApiError::internal(format!("failed to create roms dir: {}", e)))?;

            let final_rom_path = console_roms_dir.join(format!("{}_{}", game_id, safe_name));

            if std::fs::rename(&temp_path, &final_rom_path).is_err() {
                std::fs::copy(&temp_path, &final_rom_path)
                    .map_err(|e| ApiError::internal(format!("failed moving uploaded ROM: {}", e)))?;
                let _ = std::fs::remove_file(&temp_path);
            }
            (
                final_rom_path.to_string_lossy().to_string(),
                format!(
                    "[Ingest] Stored {} ({} bytes, SHA-256 {}...).",
                    session.file_name,
                    session.uploaded_bytes,
                    &rom_sha256[..12.min(rom_sha256.len())]
                ),
            )
        };

    let now = Utc::now().to_rfc3339();

    let game = Game {
        id: game_id.clone(),
        console_id: session.console_id,
        title: title.clone(),
        initials: Game::compute_initials(&title),
        title_id: inspection.title_id.clone(),
        cover_url: None,
        cover_path: None,
        rom_path: Some(stored_rom_path),
        rom_file_name: Some(session.file_name.clone()),
        rom_size_bytes: session.uploaded_bytes,
        status: GameStatus::Uncompiled,
        progress: 0,
        progress_label: None,
        phase_index: 0,
        queue_position: None,
        stalled_since: None,
        build_activity: None,
        has_build: false,
        latest_build_size_bytes: 0,
        latest_build_at: None,
        os_ready: TargetOsFlags::empty(),
        repo: None,
        platform_repos: Vec::new(),
        last_search_at: None,
        update_summary: None,
        error_diagnosis: None,
        improvements: vec![
            "Archive verified successfully. Start an OpenCode discovery scan to locate a static recompilation project.".to_string(),
        ],
        strategy: None,
        candidates: Vec::new(),
        builds: Vec::new(),
        logs: vec![
            JobLog::now("ok", format!("[Ingest] {}", inspection.summary)),
            JobLog::now("info", storage_log),
        ],
        created_at: now.clone(),
        updated_at: now,
    };

    let mut created = state.game_repo.upsert(&game).await?;
    state.upload_sessions.write().await.remove(&id);

    let _ = state
        .sse_tx
        .send(SseEvent::GameUpdated(Box::new(created.clone())));
    state.scheduler.broadcast_server_status().await;
    state
        .cover_fetcher
        .spawn_fetch_if_missing(created.id.clone());

    if session.auto_recompile {
        if let Ok(searching_game) = state
            .scheduler
            .trigger_discovery(created.id.clone(), true)
            .await
        {
            created = searching_game;
        }
    }

    app_logger::info(
        "upload_handler::complete_upload",
        &format!(
            "completed upload id={} -> game={} title_id={}",
            id, created.id, created.title_id
        ),
    );

    Ok((StatusCode::CREATED, Json(created)))
}

#[utoipa::path(
    delete,
    path = "/api/v1/uploads/{id}",
    tag = "Uploads",
    params(("id" = String, Path, description = "Upload session ID")),
    responses((status = 200, description = "Upload canceled", body = CancelUploadResponse))
)]
pub async fn cancel_upload(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Path(id): Path<String>,
) -> Result<Json<CancelUploadResponse>, ApiError> {
    let removed = state.upload_sessions.write().await.remove(&id);
    match removed {
        Some(session) => {
            let _ = std::fs::remove_file(&session.temp_path);
            app_logger::info(
                "upload_handler::cancel_upload",
                &format!("canceled upload session id={}", id),
            );
            Ok(Json(CancelUploadResponse { canceled: true }))
        }
        None => Err(upload_not_found(&id)),
    }
}

fn upload_not_found(id: &str) -> ApiError {
    ApiError::new(ErrorCode::UploadNotFound, format!("upload session '{}' not found", id))
}

pub(super) fn unsupported_console(id: ConsoleId) -> ApiError {
    ApiError::new(ErrorCode::ConsoleUnsupported, format!("unsupported console {}", id))
}
