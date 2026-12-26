use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::api::auth_middleware::{AdminUser, AuthUser};
use crate::api::error::ApiError;
use crate::api::handlers::upload_handler::unsupported_console;
use crate::data::model::app_settings::AppSettings;
use crate::data::model::cloud_export_result::CloudExportResult;
use crate::data::model::cloud_file_entry::CloudFileEntry;
use crate::data::model::cloud_provider_id::CloudProviderId;
use crate::data::model::cloud_provider_info::CloudProviderInfo;
use crate::data::model::console_id::ConsoleId;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::game::Game;
use crate::data::model::game_status::GameStatus;
use crate::data::model::job_log::JobLog;
use crate::data::model::sse_event::SseEvent;
use crate::data::model::storage_backend_mode::StorageBackendMode;
use crate::data::model::target_os::TargetOs;
use crate::data::model::target_os_flags::TargetOsFlags;
use crate::data::model::user_role::UserRole;
use crate::di::app_state::AppState;
use crate::engine::cloud::cloud_path::{format_cloud_uri, parse_cloud_uri};
use crate::engine::cloud::cloud_storage_registry::CloudStorageRegistry;
use crate::engine::storage::cloud_folder::CloudFolder;
use crate::engine::storage::storage_gate::StorageWork;
use crate::engine::storage::storage_scope::StorageScope;
use crate::util::app_logger;
use crate::util::zip_crypto::encrypt_zip_aes256_streaming;

#[derive(Debug, Serialize, ToSchema)]
pub struct CloudStatusResponse {
    pub storage_backend: StorageBackendMode,
    pub active_provider: CloudProviderId,
    pub connected: bool,
    pub zip_password_set: bool,
    pub account_email: Option<String>,
    pub roms_folder_name: String,
    pub builds_folder_name: String,
    pub exports_folder_name: String,
    pub providers: Vec<CloudProviderInfo>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CloudOAuthStartRequest {
    pub provider_id: Option<CloudProviderId>,
    pub client_id: Option<String>,
    pub client_secret: Option<String>,
    pub redirect_uri: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CloudOAuthStartResponse {
    pub auth_url: String,
    pub redirect_uri: String,
    pub state: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CloudOAuthExchangeRequest {
    pub provider_id: Option<CloudProviderId>,
    pub code: String,
    pub redirect_uri: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CloudTestResponse {
    pub ok: bool,
    pub email: Option<String>,
    pub display_name: Option<String>,
    pub storage_used_bytes: Option<u64>,
    pub storage_limit_bytes: Option<u64>,
    pub message: String,
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct CloudFilesQuery {
    pub folder_id: Option<String>,
    pub q: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CloudImportRomRequest {
    pub file_id: String,
    pub file_name: String,
    pub console_id: ConsoleId,
    pub game_name: Option<String>,
    pub auto_recompile: Option<bool>,
}

#[derive(Debug, Deserialize, Default, ToSchema)]
pub struct CloudExportBuildRequest {
    pub os: Option<String>,
    pub artifact_id: Option<String>,
}

#[utoipa::path(
    get,
    path = "/api/v1/cloud/providers",
    tag = "Cloud",
    responses((status = 200, description = "Available cloud storage providers and active status", body = CloudStatusResponse))
)]
pub async fn list_cloud_providers(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
) -> Result<Json<CloudStatusResponse>, ApiError> {
    let mut settings = state.settings_repo.get_settings().await?;
    if user.role != UserRole::Admin {
        settings.cloud.account_email = None; // of the administrator who connected it
    }
    let providers = state.cloud_registry.list_info(&settings.cloud);
    Ok(Json(CloudStatusResponse {
        storage_backend: settings.cloud.storage_backend,
        active_provider: settings.cloud.active_provider,
        connected: settings.cloud.connected,
        zip_password_set: settings.cloud.zip_password_set,
        account_email: settings.cloud.account_email,
        roms_folder_name: settings.cloud.roms_folder_name,
        builds_folder_name: settings.cloud.builds_folder_name,
        exports_folder_name: settings.cloud.exports_folder_name,
        providers,
    }))
}

#[utoipa::path(
    post,
    path = "/api/v1/cloud/oauth/start",
    tag = "Cloud",
    request_body = CloudOAuthStartRequest,
    responses((status = 200, description = "Generated OAuth2 authorization URL", body = CloudOAuthStartResponse))
)]
pub async fn start_cloud_oauth(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Json(req): Json<CloudOAuthStartRequest>,
) -> Result<Json<CloudOAuthStartResponse>, ApiError> {
    let settings = state.settings_repo.get_settings().await?;
    let provider_id = req.provider_id.unwrap_or(settings.cloud.active_provider);
    let provider = state
        .cloud_registry
        .get(provider_id)
        .ok_or_else(|| {
            ApiError::new(
                ErrorCode::CloudProviderUnavailable,
                format!("cloud provider '{}' is not supported", provider_id),
            )
        })?;

    if !provider.enabled() {
        return Err(ApiError::new(
            ErrorCode::CloudProviderNotEnabled,
            format!("{} is not enabled yet", provider.name()),
        )
        .with("provider", provider.name()));
    }

    let saved = state
        .storage_switch
        .update_settings(|settings| {
            if let Some(cid) = req.client_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                settings.cloud.client_id = Some(cid.to_string());
            }
            if let Some(sec) = req
                .client_secret
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                settings.cloud.client_secret_raw = Some(sec.to_string());
            }
            settings.cloud.active_provider = provider_id;
            Ok::<_, ApiError>(())
        })
        .await?;

    let client_id = saved
        .cloud
        .client_id
        .as_deref()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::new(ErrorCode::CloudClientIdMissing, "Enter the OAuth Client ID first."))?;

    let redirect_uri = req
        .redirect_uri
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("http://localhost")
        .to_string();

    let state_token = format!("rc-{}", Uuid::new_v4().simple());
    let auth_url = provider
        .build_oauth_url(client_id, &redirect_uri, &state_token)
        .map_err(ApiError::cloud_provider)?;

    Ok(Json(CloudOAuthStartResponse {
        auth_url,
        redirect_uri,
        state: state_token,
    }))
}

#[utoipa::path(
    post,
    path = "/api/v1/cloud/oauth/exchange",
    tag = "Cloud",
    request_body = CloudOAuthExchangeRequest,
    responses((status = 200, description = "Completed OAuth2 connection", body = AppSettings))
)]
pub async fn exchange_cloud_oauth(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Json(req): Json<CloudOAuthExchangeRequest>,
) -> Result<Json<AppSettings>, ApiError> {
    let settings = state.settings_repo.get_settings().await?;
    let provider_id = req.provider_id.unwrap_or(settings.cloud.active_provider);
    let provider = state
        .cloud_registry
        .get(provider_id)
        .ok_or_else(|| {
            ApiError::new(
                ErrorCode::CloudProviderUnavailable,
                format!("cloud provider '{}' is not supported", provider_id),
            )
        })?;

    let client_id = settings
        .cloud
        .client_id
        .clone()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            ApiError::new(ErrorCode::CloudClientIdMissing, "No saved OAuth Client ID was found.")
        })?;
    let client_secret = settings
        .cloud
        .client_secret_raw
        .clone()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            ApiError::new(
                ErrorCode::CloudClientSecretMissing,
                "No saved OAuth Client Secret was found.",
            )
        })?;

    let redirect_uri = req
        .redirect_uri
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("http://localhost");

    let tokens = provider
        .exchange_auth_code(&client_id, &client_secret, &req.code, redirect_uri)
        .await
        .map_err(ApiError::cloud_provider)?;

    let refresh_token = tokens
        .refresh_token
        .or_else(|| settings.cloud.refresh_token_raw.clone())
        .ok_or_else(|| {
            ApiError::new(
                ErrorCode::CloudRefreshTokenMissing,
                "The cloud provider did not return a refresh token. Revoke the previous access of this app in your account, then authorize it again.",
            )
        })?;

    let mut cloud = settings.cloud;
    cloud.refresh_token_raw = Some(refresh_token);

    let creds = CloudStorageRegistry::credentials_from_config(&cloud)?;
    let account = provider
        .test_connection(&creds)
        .await
        .map_err(ApiError::cloud_provider)?;

    // Ensure default Recompilerr folders exist in the provider
    let roms = provider.ensure_folder_path(&creds, &cloud.roms_folder_name).await;
    let builds = provider.ensure_folder_path(&creds, &cloud.builds_folder_name).await;
    let exports = provider.ensure_folder_path(&creds, &cloud.exports_folder_name).await;

    let saved = state
        .storage_switch
        .update_settings(|settings| {
            // The IDs are of the folders with these names, unless they were renamed meanwhile
            let id_if = |is_same: bool, id: Result<String, String>| id.ok().filter(|_| is_same);
            let stored = &mut settings.cloud;
            stored.roms_folder_id = id_if(stored.roms_folder_name == cloud.roms_folder_name, roms);
            stored.builds_folder_id =
                id_if(stored.builds_folder_name == cloud.builds_folder_name, builds);
            stored.exports_folder_id =
                id_if(stored.exports_folder_name == cloud.exports_folder_name, exports);
            stored.active_provider = provider_id;
            stored.refresh_token_raw = cloud.refresh_token_raw;
            stored.connected = true;
            stored.account_email = Some(account.email.clone());
            Ok::<_, ApiError>(())
        })
        .await?;

    app_logger::info(
        "cloud_handler::exchange_cloud_oauth",
        &format!("connected provider={} account={}", provider_id, account.email),
    );

    Ok(Json(saved))
}

#[utoipa::path(
    post,
    path = "/api/v1/cloud/test",
    tag = "Cloud",
    responses((status = 200, description = "Cloud connection verification result", body = CloudTestResponse))
)]
pub async fn test_cloud_connection(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
) -> Result<Json<CloudTestResponse>, ApiError> {
    let settings = state.settings_repo.get_settings().await?;
    let provider = state
        .cloud_registry
        .get(settings.cloud.active_provider)
        .ok_or_else(cloud_provider_unavailable)?;

    let creds = match CloudStorageRegistry::credentials_from_config(&settings.cloud) {
        Ok(c) => c,
        Err(err) => {
            return Ok(Json(CloudTestResponse {
                ok: false,
                email: None,
                display_name: None,
                storage_used_bytes: None,
                storage_limit_bytes: None,
                message: err.message,
            }));
        }
    };

    match provider.test_connection(&creds).await {
        Ok(info) => {
            let _ = state
                .storage_switch
                .update_settings(|stored| {
                    // Not if it was disconnected during the test
                    if stored.cloud.refresh_token_raw == settings.cloud.refresh_token_raw {
                        stored.cloud.connected = true;
                        stored.cloud.account_email = Some(info.email.clone());
                    }
                    Ok::<_, ApiError>(())
                })
                .await;
            Ok(Json(CloudTestResponse {
                ok: true,
                email: Some(info.email.clone()),
                display_name: info.display_name,
                storage_used_bytes: info.storage_used_bytes,
                storage_limit_bytes: info.storage_limit_bytes,
                message: format!("{} connected as {}", provider.name(), info.email),
            }))
        }
        Err(err) => Ok(Json(CloudTestResponse {
            ok: false,
            email: None,
            display_name: None,
            storage_used_bytes: None,
            storage_limit_bytes: None,
            message: err,
        })),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/cloud/disconnect",
    tag = "Cloud",
    responses(
        (status = 200, description = "Disconnected active cloud provider. The storage mode is now local; the games in the cloud stay there", body = AppSettings),
        (status = 409, description = "Cloud storage is active and has work in progress")
    )
)]
pub async fn disconnect_cloud(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
) -> Result<Json<AppSettings>, ApiError> {
    let saved = state
        .storage_switch
        .update_settings(|settings| {
            settings.cloud.connected = false;
            settings.cloud.account_email = None;
            settings.cloud.refresh_token_raw = None;
            settings.cloud.roms_folder_id = None;
            settings.cloud.builds_folder_id = None;
            settings.cloud.exports_folder_id = None;
            settings.cloud.storage_backend = StorageBackendMode::Local;
            Ok::<_, ApiError>(())
        })
        .await?;

    app_logger::info("cloud_handler::disconnect_cloud", "disconnected cloud provider");
    Ok(Json(saved))
}

#[utoipa::path(
    get,
    path = "/api/v1/cloud/files",
    tag = "Cloud",
    params(CloudFilesQuery),
    responses(
        (status = 200, description = "Folders and .zip files in connected cloud storage", body = [CloudFileEntry]),
        (status = 409, description = "Cloud storage is not the active storage mode")
    )
)]
pub async fn list_cloud_files(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Query(query): Query<CloudFilesQuery>,
) -> Result<Json<Vec<CloudFileEntry>>, ApiError> {
    let settings = state.settings_repo.get_settings().await?;
    let provider_id = require_cloud_mode(&settings)?;
    let provider = state
        .cloud_registry
        .get(provider_id)
        .ok_or_else(cloud_provider_unavailable)?;

    let creds = CloudStorageRegistry::credentials_from_config(&settings.cloud)?;

    let files = provider
        .list_files(&creds, query.folder_id.as_deref(), query.q.as_deref())
        .await
        .map_err(ApiError::cloud_provider)?;

    Ok(Json(files))
}

#[utoipa::path(
    post,
    path = "/api/v1/cloud/import-rom",
    tag = "Cloud",
    request_body = CloudImportRomRequest,
    responses(
        (status = 201, description = "Imported ROM from cloud storage and created game", body = Game),
        (status = 409, description = "Cloud storage is not the active storage mode")
    )
)]
pub async fn import_rom_from_cloud(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Json(req): Json<CloudImportRomRequest>,
) -> Result<(StatusCode, Json<Game>), ApiError> {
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
            "the selected cloud file must be a .zip archive",
        ));
    }

    let (settings, _work) = start_cloud_work(&state).await?;
    let provider_id = require_cloud_mode(&settings)?;
    let provider = state
        .cloud_registry
        .get(provider_id)
        .ok_or_else(cloud_provider_unavailable)?;
    let creds = CloudStorageRegistry::credentials_from_config(&settings.cloud)?;

    let zip_pw = settings
        .cloud
        .zip_password_raw
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);

    if zip_pw.is_none() {
        return Err(ApiError::new(
            ErrorCode::CloudZipPasswordMissing,
            "Set the ZIP password (AES-256) in Settings → Storage before importing from the cloud.",
        ));
    }

    let temp_dir = state.config.uploads_dir();
    std::fs::create_dir_all(&temp_dir)
        .map_err(|e| ApiError::internal(format!("failed to create temp uploads dir: {}", e)))?;
    let temp_path = temp_dir.join(format!("cloud_import_{}.zip", Uuid::new_v4().simple()));

    let downloaded_bytes = match provider
        .download_file_to_path(&creds, &req.file_id, &temp_path)
        .await
    {
        Ok(n) => n,
        Err(e) => {
            let _ = std::fs::remove_file(&temp_path);
            return Err(ApiError::cloud_provider(e));
        }
    };

    let inspection = match adapter.inspect_rom_archive_with_password(
        &temp_path,
        &file_name,
        zip_pw.as_deref(),
    ) {
        Ok(i) => i,
        Err(e) => {
            let _ = std::fs::remove_file(&temp_path);
            return Err(e.into());
        }
    };

    let title = req
        .game_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .or(inspection.inferred_title)
        .unwrap_or_else(|| file_name.clone());

    // IDs are unique among the games of every storage mode
    let base_slug = Game::slugify(&title);
    let game_id = if state.game_repo.find_by_id(&base_slug).await?.is_none() {
        base_slug
    } else {
        format!("{}-{}", base_slug, &Uuid::new_v4().simple().to_string()[..6])
    };

    let safe_name: String = file_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();

    let pw = zip_pw.as_deref().unwrap_or("");
    let enc_tmp = temp_dir.join(format!("cloud_enc_{}.zip", Uuid::new_v4().simple()));
    if let Err(err) = encrypt_zip_aes256_streaming(&temp_path, &enc_tmp, Some(pw), pw) {
        let _ = std::fs::remove_file(&temp_path);
        let _ = std::fs::remove_file(&enc_tmp);
        return Err(err.into());
    }
    let _ = std::fs::remove_file(&temp_path);

    let cloud_file_name = format!("{}_{}", game_id, safe_name);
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
            .upload_file_streaming(&creds, &enc_tmp, &cloud_file_name, &folder_id)
            .await
    }
    .await;
    let _ = std::fs::remove_file(&enc_tmp);
    let uploaded = uploaded.map_err(ApiError::cloud_provider)?;

    let stored_rom_path = format_cloud_uri(provider_id, &uploaded.file_id);
    let storage_log = format!(
        "[Cloud] AES-256 encrypted ROM stored in {} ({}) — 0 bytes kept on local disk.",
        provider.name(),
        settings.cloud.roms_folder_name
    );

    let now = Utc::now().to_rfc3339();
    let game = Game {
        id: game_id.clone(),
        console_id: req.console_id,
        title: title.clone(),
        initials: Game::compute_initials(&title),
        title_id: inspection.title_id.clone(),
        cover_url: None,
        cover_path: None,
        rom_path: Some(stored_rom_path),
        rom_file_name: Some(file_name.clone()),
        rom_size_bytes: downloaded_bytes,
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
            "File verified from the cloud. Start an OpenCode scan to find a recompilation project."
                .to_string(),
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
    let _ = state
        .sse_tx
        .send(SseEvent::GameUpdated(Box::new(created.clone())));
    state.scheduler.broadcast_server_status().await;
    state
        .cover_fetcher
        .spawn_fetch_if_missing(created.id.clone());

    if req.auto_recompile.unwrap_or(false) {
        if let Ok(searching_game) = state
            .scheduler
            .trigger_discovery(created.id.clone(), true)
            .await
        {
            created = searching_game;
        }
    }

    app_logger::info(
        "cloud_handler::import_rom_from_cloud",
        &format!(
            "imported from cloud provider={} file_id={} -> game={} title_id={}",
            provider_id, req.file_id, created.id, created.title_id
        ),
    );

    Ok((StatusCode::CREATED, Json(created)))
}

#[utoipa::path(
    post,
    path = "/api/v1/games/{id}/export-cloud",
    tag = "Cloud",
    params(("id" = String, Path, description = "Game ID")),
    request_body(content = Option<CloudExportBuildRequest>, description = "Optional OS or artifact_id"),
    responses(
        (status = 200, description = "Build exported to cloud storage as AES-256 password-protected .zip", body = CloudExportResult),
        (status = 404, description = "Game or build not found"),
        (status = 409, description = "Cloud storage is not the active storage mode")
    )
)]
pub async fn export_build_to_cloud(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
    body: axum::body::Bytes,
) -> Result<Json<CloudExportResult>, ApiError> {
    let req: CloudExportBuildRequest = if body.is_empty() {
        CloudExportBuildRequest::default()
    } else {
        serde_json::from_slice(&body)
            .map_err(|e| ApiError::invalid_request(format!("invalid JSON body: {}", e)))?
    };

    let (settings, _work) = start_cloud_work(&state).await?;
    let provider_id = require_cloud_mode(&settings)?;
    state.active_games.require(&id).await?;
    let artifact = if let Some(art_id) = req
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
        let target_os = req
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
                    format!("there is no compiled build for {} in '{}'", target_os.as_str(), id),
                )
            })?
    };

    if !settings.cloud.connected {
        return Err(ApiError::new(
            ErrorCode::CloudNotConnected,
            "The cloud provider is not connected. Ask the administrator to connect it in Settings → Storage.",
        ));
    }
    let zip_pw = settings
        .cloud
        .zip_password_raw
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .ok_or_else(|| {
            ApiError::new(
                ErrorCode::CloudZipPasswordMissing,
                "No ZIP password is configured in Settings → Storage. It is required to upload encrypted builds to the cloud.",
            )
        })?;

    let provider = state
        .cloud_registry
        .get(provider_id)
        .ok_or_else(cloud_provider_unavailable)?;
    let creds = CloudStorageRegistry::credentials_from_config(&settings.cloud)?;

    let exports_folder_id = CloudFolder::Exports
        .ensure(
            provider.as_ref(),
            &creds,
            &settings.cloud,
            state.settings_repo.as_ref(),
        )
        .await
        .map_err(ApiError::cloud_provider)?;

    // If artifact already lives in the same cloud provider (already AES-256 encrypted!), copy server-side!
    let uploaded = if let Some((art_provider, art_file_id)) = parse_cloud_uri(&artifact.file_path) {
        if art_provider == provider_id {
            provider
                .copy_file(&creds, &art_file_id, &artifact.file_name, &exports_folder_id)
                .await
                .map_err(ApiError::cloud_provider)?
        } else {
            return Err(ApiError::new(
                ErrorCode::BuildInOtherCloud,
                "the artifact belongs to a cloud provider other than the active one",
            ));
        }
    } else {
        let local_src = std::path::PathBuf::from(&artifact.file_path);
        if !local_src.exists() {
            return Err(ApiError::new(
                ErrorCode::BuildFileMissing,
                "the local build file no longer exists on the server",
            ));
        }
        let temp_dir = state.config.uploads_dir();
        std::fs::create_dir_all(&temp_dir)
            .map_err(|e| ApiError::internal(format!("failed creating temp dir: {}", e)))?;
        let enc_tmp = temp_dir.join(format!("cloud_export_{}.zip", Uuid::new_v4().simple()));

        let encrypt_res = tokio::task::spawn_blocking({
            let src = local_src.clone();
            let dst = enc_tmp.clone();
            let pw = zip_pw.clone();
            move || encrypt_zip_aes256_streaming(&src, &dst, Some(&pw), &pw)
        })
        .await
        .map_err(|e| ApiError::internal(format!("zip encryption task failed: {}", e)))?;

        if let Err(err) = encrypt_res {
            let _ = std::fs::remove_file(&enc_tmp);
            return Err(err.into());
        }

        let res = provider
            .upload_file_streaming(&creds, &enc_tmp, &artifact.file_name, &exports_folder_id)
            .await;
        let _ = std::fs::remove_file(&enc_tmp);
        res.map_err(ApiError::cloud_provider)?
    };

    app_logger::info(
        "cloud_handler::export_build_to_cloud",
        &format!(
            "user={} exported game={} artifact={} -> provider={} file_id={}",
            user.username, id, artifact.file_name, provider_id, uploaded.file_id
        ),
    );

    Ok(Json(CloudExportResult {
        provider_id,
        file_id: uploaded.file_id,
        file_name: uploaded.file_name,
        web_view_link: uploaded.web_view_link,
        size_bytes: uploaded.size_bytes.max(artifact.size_bytes),
        encrypted_aes256: true,
    }))
}

pub(super) fn cloud_provider_unavailable() -> ApiError {
    ApiError::new(ErrorCode::CloudProviderUnavailable, "cloud provider is not available")
}

/// The active provider, if the server works in cloud mode.
fn require_cloud_mode(settings: &AppSettings) -> Result<CloudProviderId, ApiError> {
    StorageScope::active(&settings.cloud)
        .cloud_provider()
        .ok_or_else(|| {
            ApiError::new(
                ErrorCode::CloudStorageInactive,
                "Cloud storage is not active. An administrator can activate it in Settings → Storage.",
            )
        })
}

/// Settings for an operation with the cloud. Their storage mode cannot change until it ends.
async fn start_cloud_work(state: &AppState) -> Result<(AppSettings, StorageWork), ApiError> {
    let entry = state.storage_gate.enter().await;
    let settings = state.settings_repo.get_settings().await?;
    Ok((settings, entry.start_work()))
}
