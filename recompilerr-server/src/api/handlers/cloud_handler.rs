use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::api::auth_middleware::{AdminUser, AuthUser};
use crate::api::error::ApiError;
use crate::api::handlers::new_game::{self, NewGameResponse};
use crate::api::handlers::webdav_export::export_to_webdav;
use crate::api::handlers::webdav_handler::{is_last_storage, missing_id_of};
use crate::api::handlers::webdav_import::import_from_webdav;
use crate::api::optional_json::OptionalJson;
use crate::api::typed_secret::typed_secret;
use crate::data::model::app_settings::AppSettings;
use crate::data::model::cloud_config::CloudConfig;
use crate::data::model::cloud_export::CloudExport;
use crate::data::model::cloud_export_result::CloudExportResult;
use crate::data::model::cloud_file_entry::CloudFileEntry;
use crate::data::model::cloud_import::CloudImport;
use crate::data::model::cloud_oauth_mode::CloudOAuthMode;
use crate::data::model::cloud_picker_session::CloudPickerSession;
use crate::data::model::cloud_provider_id::CloudProviderId;
use crate::data::model::cloud_provider_info::CloudProviderInfo;
use crate::data::model::coded_error::CodedError;
use crate::data::model::console_choice::ConsoleChoice;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::error_param::ErrorParam;
use crate::data::model::game::Game;
use crate::data::model::gpu_vendor::GpuVendor;
use crate::data::model::job_log::JobLog;
use crate::data::model::storage_backend_mode::StorageBackendMode;
use crate::data::model::target_os::TargetOs;
use crate::data::model::user_role::UserRole;
use crate::data::model::webdav_info::WebdavInfo;
use crate::di::app_state::{AppState, PendingCloudOAuthState};
use crate::engine::cloud::cloud_oauth_provider::CloudOAuthProvider;
use crate::engine::cloud::cloud_path::{format_cloud_uri, parse_cloud_uri};
use crate::engine::cloud::cloud_storage_provider::{CloudCredentials, CloudStorageProvider};
use crate::engine::console::rom_intake::RomIntake;
use crate::engine::space::space_holder::SpaceHolder;
use crate::engine::space::upload_space::{UploadSpace, UploadTarget};
use crate::engine::storage::cloud_folder::CloudFolder;
use crate::engine::storage::storage_gate::StorageWork;
use crate::engine::storage::storage_scope::StorageScope;
use crate::util::app_logger;
use crate::util::zip_crypto::{encrypt_zip_aes256_streaming, inspect_zip_archive};

const OAUTH_STATE_TTL: Duration = Duration::from_secs(15 * 60);
const MAX_PENDING_OAUTH_STATES: usize = 128;

#[derive(Debug, Serialize, ToSchema)]
pub struct CloudStatusResponse {
    pub storage_backend: StorageBackendMode,
    pub active_provider: CloudProviderId,
    pub oauth_mode: CloudOAuthMode,
    pub oauth_broker_available: bool,
    pub picker_available: bool,
    pub connected: bool,
    pub zip_password_set: bool,
    pub account_email: Option<String>,
    pub roms_folder_name: String,
    pub builds_folder_name: String,
    pub exports_folder_name: String,
    pub providers: Vec<CloudProviderInfo>,
    /// The saved WebDAV storage, also while another provider is active. Only for administrators
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(required = false)]
    pub webdav: Option<WebdavInfo>,
}

#[derive(Deserialize, ToSchema)]
pub struct CloudOAuthStartRequest {
    pub provider_id: Option<CloudProviderId>,
    pub mode: Option<CloudOAuthMode>,
    pub client_id: Option<String>,
    #[serde(default, deserialize_with = "typed_secret")]
    pub client_secret: Option<String>,
    pub redirect_uri: Option<String>,
    pub return_url: Option<String>,
    pub handoff_mode: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CloudOAuthStartResponse {
    pub auth_url: String,
    pub redirect_uri: String,
    pub state: String,
    pub mode: CloudOAuthMode,
    pub broker_origin: Option<String>,
}

#[derive(Deserialize, ToSchema)]
pub struct CloudOAuthExchangeRequest {
    pub provider_id: Option<CloudProviderId>,
    pub mode: Option<CloudOAuthMode>,
    #[serde(default)]
    pub code: String,
    pub handoff_token: Option<String>,
    pub state: Option<String>,
    pub redirect_uri: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CloudTestResponse {
    pub ok: bool,
    pub email: Option<String>,
    pub display_name: Option<String>,
    pub storage_used_bytes: Option<u64>,
    pub storage_limit_bytes: Option<u64>,
    /// Text in English
    pub message: String,
    /// Why it failed, with the values of its translated message. As in the body of an error
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(required = false)]
    pub code: Option<ErrorCode>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    #[schema(required = false)]
    pub params: BTreeMap<String, ErrorParam>,
}

impl CloudTestResponse {
    fn failed(error: CodedError) -> Self {
        Self {
            ok: false,
            email: None,
            display_name: None,
            storage_used_bytes: None,
            storage_limit_bytes: None,
            message: error.message,
            code: Some(error.code),
            params: error.params,
        }
    }
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct CloudFilesQuery {
    /// `id` of a folder of a previous answer, or the whole account without it. In WebDAV it is a path
    pub folder_id: Option<String>,
    /// Part of a name. Google Drive looks for it in the whole account, and WebDAV only in the folder
    pub q: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CloudImportRomRequest {
    pub file_id: String,
    pub file_name: String,
    /// The ID of a console, or `auto` to deduce it from the names in the archive
    #[schema(value_type = String, example = "auto")]
    pub console_id: ConsoleChoice,
    pub game_name: Option<String>,
    pub auto_recompile: Option<bool>,
    /// Only for WebDAV. Answers 202 at once, and `GET /api/v1/cloud/imports` tells the rest
    pub background: Option<bool>,
}

#[derive(Debug, Deserialize, Default, ToSchema)]
pub struct CloudExportBuildRequest {
    pub os: Option<String>,
    pub gpu: Option<String>,
    pub artifact_id: Option<String>,
    /// Only for WebDAV. Answers 202 at once, and `GET /api/v1/cloud/exports` tells the rest
    pub background: Option<bool>,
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
        settings.cloud.webdav = None;
    }
    let providers = state.cloud_registry.list_info(&settings.cloud);
    let oauth_broker_available = state.cloud_registry.oauth_broker_url().is_some();
    let picker_available = user.role == UserRole::Admin
        && settings.cloud.connected
        && settings.cloud.active_provider == CloudProviderId::GoogleDrive
        && ((settings.cloud.oauth_mode == CloudOAuthMode::Broker && oauth_broker_available)
            || state.config.gdrive_picker_api_key.is_some());
    Ok(Json(CloudStatusResponse {
        storage_backend: settings.cloud.storage_backend,
        active_provider: settings.cloud.active_provider,
        oauth_mode: settings.cloud.oauth_mode,
        oauth_broker_available,
        picker_available,
        connected: settings.cloud.connected,
        zip_password_set: settings.cloud.zip_password_set,
        account_email: settings.cloud.account_email,
        roms_folder_name: settings.cloud.roms_folder_name,
        builds_folder_name: settings.cloud.builds_folder_name,
        exports_folder_name: settings.cloud.exports_folder_name,
        providers,
        webdav: settings.cloud.webdav.as_ref().map(WebdavInfo::from),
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
    let provider_id = sign_in_provider(req.provider_id, &settings.cloud);
    let provider = enabled_provider(&state, provider_id)?;
    let oauth = oauth_of(provider.as_ref())?;

    let has_custom_inputs = req
        .client_id
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty())
        || req
            .client_secret
            .as_deref()
            .map(str::trim)
            .is_some_and(|s| !s.is_empty());

    let mode = req.mode.unwrap_or_else(|| {
        if has_custom_inputs {
            CloudOAuthMode::Custom
        } else if state.cloud_registry.oauth_broker_url().is_some() {
            CloudOAuthMode::Broker
        } else {
            CloudOAuthMode::Custom
        }
    });

    if mode == CloudOAuthMode::Broker {
        let broker_url = state
            .cloud_registry
            .oauth_broker_url()
            .ok_or_else(|| {
                ApiError::new(
                    ErrorCode::CloudOauthBrokerUnavailable,
                    "The managed Google Drive OAuth broker is not configured on this server.",
                )
            })?
            .to_string();

        let return_url = validate_optional_http_url(req.return_url.as_deref())?;
        let handoff_mode = match req
            .handoff_mode
            .as_deref()
            .map(|s| s.trim().to_ascii_lowercase())
            .as_deref()
        {
            Some("popup") => "popup",
            Some("redirect") => "redirect",
            Some("manual") => "manual",
            Some(other) => {
                return Err(ApiError::invalid_request(format!(
                    "unsupported handoff_mode '{}': expected popup, redirect, or manual",
                    other
                )));
            }
            None => {
                if return_url.is_some() {
                    "popup"
                } else {
                    "manual"
                }
            }
        };

        let state_token = format!("rc-{}", Uuid::new_v4().simple());
        let auth_url = oauth
            .build_broker_oauth_url(&broker_url, &state_token, return_url.as_deref(), handoff_mode)
            .map_err(ApiError::cloud_provider)?;

        store_pending_oauth_state(
            &state,
            state_token.clone(),
            PendingCloudOAuthState {
                provider_id,
                mode: CloudOAuthMode::Broker,
                created_at: Instant::now(),
            },
        )
        .await;

        let broker_origin = url_origin(&broker_url);
        return Ok(Json(CloudOAuthStartResponse {
            auth_url,
            redirect_uri: return_url.unwrap_or_default(),
            state: state_token,
            mode: CloudOAuthMode::Broker,
            broker_origin,
        }));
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
            // The active provider only changes at the end of the sign-in, which can be abandoned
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
    let auth_url = oauth
        .build_oauth_url(client_id, &redirect_uri, &state_token)
        .map_err(ApiError::cloud_provider)?;

    Ok(Json(CloudOAuthStartResponse {
        auth_url,
        redirect_uri,
        state: state_token,
        mode: CloudOAuthMode::Custom,
        broker_origin: None,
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
    let provider_id = sign_in_provider(req.provider_id, &settings.cloud);
    let provider = enabled_provider(&state, provider_id)?;
    let oauth = oauth_of(provider.as_ref())?;

    let handoff_token_provided = req
        .handoff_token
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());
    let mode = if req.mode == Some(CloudOAuthMode::Broker) || handoff_token_provided {
        CloudOAuthMode::Broker
    } else {
        CloudOAuthMode::Custom
    };

    let mut cloud = settings.cloud;
    cloud.activate(provider_id);
    let refresh_token = match mode {
        CloudOAuthMode::Broker => {
            let broker_url = state
                .cloud_registry
                .oauth_broker_url()
                .ok_or_else(|| {
                    ApiError::new(
                        ErrorCode::CloudOauthBrokerUnavailable,
                        "The managed Google Drive OAuth broker is not configured on this server.",
                    )
                })?
                .to_string();

            let raw_handoff = req
                .handoff_token
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| req.code.trim());

            let redeemed = oauth
                .redeem_broker_handoff(&broker_url, raw_handoff)
                .await
                .map_err(ApiError::cloud_provider)?;

            if let Some(expected_state) = req.state.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                if expected_state != redeemed.state {
                    return Err(ApiError::new(
                        ErrorCode::CloudOauthStateInvalid,
                        "OAuth authorization state mismatch. Start the Google Drive sign-in again.",
                    ));
                }
            }

            consume_pending_oauth_state(&state, &redeemed.state, provider_id, CloudOAuthMode::Broker)
                .await?;

            cloud.oauth_mode = CloudOAuthMode::Broker;
            redeemed.refresh_token.expose().to_string()
        }
        CloudOAuthMode::Custom => {
            let client_id = cloud
                .client_id
                .clone()
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| {
                    ApiError::new(
                        ErrorCode::CloudClientIdMissing,
                        "No saved OAuth Client ID was found.",
                    )
                })?;
            let client_secret = cloud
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

            let tokens = oauth
                .exchange_auth_code(&client_id, &client_secret, &req.code, redirect_uri)
                .await
                .map_err(ApiError::cloud_provider)?;

            cloud.oauth_mode = CloudOAuthMode::Custom;
            tokens
                .refresh_token
                .map(|token| token.expose().to_string())
                .or_else(|| cloud.refresh_token_raw.clone())
                .ok_or_else(|| {
                    ApiError::new(
                        ErrorCode::CloudRefreshTokenMissing,
                        "The cloud provider did not return a refresh token. Revoke the previous access of this app in your account, then authorize it again.",
                    )
                })?
        }
    };

    cloud.refresh_token_raw = Some(refresh_token);

    let creds = state.cloud_registry.credentials_for(&cloud)?;
    let account = provider.test_connection(&creds).await?;

    // Ensure default Recompilerr folders exist in the provider
    let roms = provider.ensure_folder_path(&creds, &cloud.roms_folder_name).await;
    let builds = provider.ensure_folder_path(&creds, &cloud.builds_folder_name).await;
    let exports = provider.ensure_folder_path(&creds, &cloud.exports_folder_name).await;

    let saved = state
        .storage_switch
        .update_settings(|settings| {
            // The IDs are of the folders with these names, unless they were renamed meanwhile
            let id_if = |is_same: bool, id: Result<String, CodedError>| id.ok().filter(|_| is_same);
            let stored = &mut settings.cloud;
            stored.roms_folder_id = id_if(stored.roms_folder_name == cloud.roms_folder_name, roms);
            stored.builds_folder_id =
                id_if(stored.builds_folder_name == cloud.builds_folder_name, builds);
            stored.exports_folder_id =
                id_if(stored.exports_folder_name == cloud.exports_folder_name, exports);
            if stored.active_provider != provider_id && stored.zip_password_raw.is_none() {
                // WebDAV did not need the password, and without it Google Drive stores nothing
                stored.storage_backend = StorageBackendMode::Local;
            }
            stored.activate(provider_id);
            stored.oauth_mode = mode;
            stored.refresh_token_raw = cloud.refresh_token_raw;
            stored.connected = true;
            stored.account_email = Some(account.email.clone());
            Ok::<_, ApiError>(())
        })
        .await?;

    app_logger::info(
        "cloud_handler::exchange_cloud_oauth",
        &format!(
            "connected provider={} mode={} account={}",
            provider_id,
            mode.as_str(),
            account.email
        ),
    );

    Ok(Json(saved))
}

#[utoipa::path(
    post,
    path = "/api/v1/cloud/picker-session",
    tag = "Cloud",
    responses(
        (status = 200, description = "Short-lived access token and public Google Picker metadata for authenticated admins", body = CloudPickerSession),
        (status = 400, description = "Cloud provider is not connected or Google Picker is not configured")
    )
)]
pub async fn create_cloud_picker_session(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
) -> Result<Json<CloudPickerSession>, ApiError> {
    let settings = state.settings_repo.get_settings().await?;
    if !settings.cloud.connected {
        return Err(ApiError::new(
            ErrorCode::CloudNotConnected,
            "Connect Google Drive in Settings → Storage before opening Google Picker.",
        ));
    }
    let provider = state
        .cloud_registry
        .get(settings.cloud.active_provider)
        .ok_or_else(cloud_provider_unavailable)?;
    let oauth = provider.oauth().ok_or_else(|| {
        ApiError::new(
            ErrorCode::CloudPickerUnavailable,
            format!("{} does not have an interactive file picker.", provider.name()),
        )
    })?;

    let creds = state.cloud_registry.credentials_for(&settings.cloud)?;

    let mut client_id = settings.cloud.client_id.clone().filter(|s| !s.trim().is_empty());
    let mut app_id = state.config.gdrive_picker_app_id.clone();
    let mut api_key = state.config.gdrive_picker_api_key.clone();

    if settings.cloud.oauth_mode == CloudOAuthMode::Broker
        && (api_key.is_none() || app_id.is_none() || client_id.is_none())
    {
        if let Some(broker_url) = state.cloud_registry.oauth_broker_url() {
            let broker_cfg = oauth
                .fetch_broker_picker_config(broker_url)
                .await
                .map_err(ApiError::cloud_provider)?;
            if client_id.is_none() {
                client_id = broker_cfg.client_id;
            }
            if app_id.is_none() {
                app_id = broker_cfg.app_id;
            }
            if api_key.is_none() {
                api_key = broker_cfg.api_key;
            }
        }
    }

    let api_key = api_key.filter(|s| !s.trim().is_empty()).ok_or_else(|| {
        ApiError::new(
            ErrorCode::CloudPickerUnavailable,
            "Google Picker API key is not configured for the active cloud connection.",
        )
    })?;

    let token = oauth
        .get_picker_access_token(&creds)
        .await
        .map_err(ApiError::cloud_provider)?;

    Ok(Json(CloudPickerSession {
        access_token: token.access_token.expose().to_string(),
        expires_in_secs: token.expires_in_secs,
        client_id,
        app_id,
        api_key,
    }))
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

    let creds = match state.cloud_registry.credentials_for(&settings.cloud) {
        Ok(c) => c,
        Err(err) => return Ok(Json(CloudTestResponse::failed(err))),
    };

    match provider.test_connection(&creds).await {
        Ok(info) => {
            let _ = state
                .storage_switch
                .update_settings(|stored| {
                    // Not if it was disconnected during the test
                    if stored.cloud.is_same_connection(&settings.cloud) {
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
                code: None,
                params: BTreeMap::new(),
            }))
        }
        Err(err) => Ok(Json(CloudTestResponse::failed(with_restorable_id(&state, &creds, err).await))),
    }
}

/// Whether the ID that a WebDAV storage lost can be restored, for the same question as when it is
/// connected.
async fn with_restorable_id(
    state: &AppState,
    creds: &CloudCredentials,
    error: CodedError,
) -> CodedError {
    if error.code != ErrorCode::CloudStorageIdMissing {
        return error;
    }
    let provider = state.cloud_registry.get(CloudProviderId::Webdav);
    let Some(Ok(storage)) = provider.as_ref().and_then(|p| p.webdav()).map(|p| p.storage(creds)) else {
        return error;
    };
    match is_last_storage(state, &storage).await {
        Ok(is_same) => missing_id_of(error, is_same.then_some(storage.id())),
        Err(e) => e,
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/cloud/disconnect",
    tag = "Cloud",
    responses(
        (status = 200, description = "Disconnected active cloud provider. The storage mode is now local; the games in the cloud stay there. After WebDAV, the active provider is Google Drive again, with the connection that it had", body = AppSettings),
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
            let cloud = &mut settings.cloud;
            if cloud.active_provider == CloudProviderId::Webdav {
                if let Some(webdav) = &mut cloud.webdav {
                    webdav.password = None;
                }
                // Its connection, if there was one, is still there
                cloud.activate(CloudProviderId::GoogleDrive);
            } else {
                cloud.connected = false;
                cloud.oauth_mode = CloudOAuthMode::Custom;
                cloud.account_email = None;
                cloud.refresh_token_raw = None;
                cloud.roms_folder_id = None;
                cloud.builds_folder_id = None;
                cloud.exports_folder_id = None;
            }
            cloud.storage_backend = StorageBackendMode::Local;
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

    let creds = state.cloud_registry.credentials_for(&settings.cloud)?;

    let files = provider
        .list_files(&creds, query.folder_id.as_deref(), query.q.as_deref())
        .await?;

    Ok(Json(files))
}

#[utoipa::path(
    post,
    path = "/api/v1/cloud/import-rom",
    tag = "Cloud",
    request_body = CloudImportRomRequest,
    responses(
        (status = 201, description = "Imported ROM from cloud storage and created game", body = NewGameResponse),
        (status = 202, description = "The import goes on, for a request with `background` to WebDAV", body = CloudImport),
        (status = 400, description = "The archive has no game (`zip_without_game`) or, with `auto`, one of a console that is not supported"),
        (status = 409, description = "The names in the archive do not tell the console of an import with `auto` (`console_undetermined`), so send its ID. Or cloud storage is not the active storage mode, or the import takes long and goes on without this request (`cloud_import_running`, only with WebDAV). The same request joins it, and gets the game if it has ended"),
        (status = 507, description = "Not enough disk space: `disk_space_insufficient` if the file cannot fit, `disk_space_reserved` if running work or a build that waits needs that space, or `disk_busy` if it is not known because running work changes what it needs")
    )
)]
pub async fn import_rom_from_cloud(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Json(req): Json<CloudImportRomRequest>,
) -> Result<Response, ApiError> {
    if let ConsoleChoice::Console(id) = req.console_id {
        state.console_registry.enabled(id)?;
    }

    let file_name = req.file_name.trim().to_string();
    if file_name.is_empty() || !file_name.to_ascii_lowercase().ends_with(".zip") {
        return Err(ApiError::new(
            ErrorCode::FileNotZip,
            "the selected cloud file must be a .zip archive",
        ));
    }

    let (settings, work) = start_cloud_work(&state).await?;
    let provider_id = require_cloud_mode(&settings)?;
    if provider_id == CloudProviderId::Webdav {
        return import_from_webdav(state, file_name, req, settings.cloud, work).await;
    }
    let provider = state
        .cloud_registry
        .get(provider_id)
        .ok_or_else(cloud_provider_unavailable)?;
    let creds = state.cloud_registry.credentials_for(&settings.cloud)?;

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

    // Only for its size. If the provider does not tell it, it is reserved after the download
    let download = provider
        .open_download_stream(&creds, &req.file_id, None)
        .await?;
    let expected_bytes = download.content_length.unwrap_or(0);
    drop(download);
    let holder = SpaceHolder::Import { file_name: file_name.clone() };
    let space = UploadSpace::reserve(&state.space, holder, UploadTarget::Cloud, expected_bytes)
        .await
        .map_err(|refusal| refusal.file_error())?;

    let downloaded_bytes = match provider
        .download_file_to_path(&creds, &req.file_id, &temp_path)
        .await
    {
        Ok(n) => n,
        Err(e) => {
            let _ = std::fs::remove_file(&temp_path);
            return Err(e.into());
        }
    };

    space.set_written(downloaded_bytes);
    if let Err(refusal) = space.ensure(downloaded_bytes).await {
        let _ = std::fs::remove_file(&temp_path);
        return Err(refusal.file_error().into());
    }

    let intake = inspect_zip_archive(&temp_path, zip_pw.as_deref())
        .and_then(|zip| RomIntake::new(&state.console_registry, req.console_id, &file_name, &zip));
    let RomIntake { adapter, inspection, mut logs } = match intake {
        Ok(intake) => intake,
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

    let game_id = new_game::free_id(state.game_repo.as_ref(), &title).await?;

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
    let uploaded = CloudFolder::Roms
        .publish(
            provider.as_ref(),
            &creds,
            &settings.cloud,
            state.settings_repo.as_ref(),
            &enc_tmp,
            &cloud_file_name,
        )
        .await;
    let _ = std::fs::remove_file(&enc_tmp);
    drop(space);
    let uploaded = uploaded?;

    let stored_rom_path = format_cloud_uri(provider_id, &uploaded.file_id);
    let storage_log = format!(
        "[Cloud] AES-256 encrypted ROM stored in {} ({}) — 0 bytes kept on local disk.",
        provider.name(),
        settings.cloud.roms_folder_name
    );

    logs.push(JobLog::now("info", storage_log));
    let mut game = Game {
        title_id: inspection.title_id,
        rom_path: Some(stored_rom_path),
        rom_file_name: Some(file_name),
        rom_size_bytes: downloaded_bytes,
        rom_encrypted: true,
        improvements: vec![new_game::CLOUD_HINT.to_string()],
        logs,
        ..Game::new(game_id, adapter.id(), title)
    };

    let created = new_game::save(state.game_repo.as_ref(), &mut game).await?;
    let created = new_game::announce(&state, created, req.auto_recompile.unwrap_or(false)).await;

    app_logger::info(
        "cloud_handler::import_rom_from_cloud",
        &format!(
            "imported from cloud provider={} file_id={} -> game={} title_id={}",
            provider_id, req.file_id, created.id, created.title_id
        ),
    );

    Ok((StatusCode::CREATED, Json(NewGameResponse::from(created))).into_response())
}

#[utoipa::path(
    post,
    path = "/api/v1/games/{id}/export-cloud",
    tag = "Cloud",
    params(("id" = String, Path, description = "Game ID")),
    request_body(content = Option<CloudExportBuildRequest>, description = "Optional OS or artifact_id"),
    responses(
        (status = 200, description = "Build exported to cloud storage. In Google Drive it is always a .zip with the ZIP password (AES-256); in WebDAV, if `encrypt_files` is on or the build already has it", body = CloudExportResult),
        (status = 202, description = "The export goes on, for a request with `background` to WebDAV", body = CloudExport),
        (status = 404, description = "Game or build not found"),
        (status = 409, description = "Cloud storage is not the active storage mode, or the export takes long and goes on without this request (`cloud_export_running`, only with WebDAV). The same request joins it, and gets the result if it has ended"),
        (status = 507, description = "Only with WebDAV, if the build has to be downloaded or encrypted: not enough disk space (`disk_space_insufficient`, `disk_space_reserved`, `disk_busy`)")
    )
)]
pub async fn export_build_to_cloud(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
    OptionalJson(req): OptionalJson<CloudExportBuildRequest>,
) -> Result<Response, ApiError> {
    let (settings, work) = start_cloud_work(&state).await?;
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
        let gpu_vendor = match req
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
                .find_current_for_game_os_gpu(&id, target_os, gpu_vendor)
                .await?
        } else {
            state
                .artifact_repo
                .find_current_for_game_os(&id, target_os)
                .await?
        };
        found.ok_or_else(|| {
            ApiError::new(
                ErrorCode::BuildNotFound,
                format!("there is no compiled build for {} in '{}'", target_os.as_str(), id),
            )
        })?
    };

    // An administrator cannot delete it until the export ends, and can have done it just now
    let using = state.scheduler.build_uses.read(&artifact.id);
    let using = match state.artifact_repo.find_by_id(&artifact.id).await? {
        Some(_) => using,
        None => None,
    };
    let using = using.ok_or_else(|| ApiError::new(ErrorCode::BuildNotFound, "the build was deleted"))?;

    if !settings.cloud.connected {
        return Err(ApiError::new(
            ErrorCode::CloudNotConnected,
            "The cloud provider is not connected. Ask the administrator to connect it in Settings → Storage.",
        ));
    }
    if provider_id == CloudProviderId::Webdav {
        let is_background = req.background.unwrap_or(false);
        return export_to_webdav(state, artifact, using, is_background, settings.cloud, work, user).await;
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
    let creds = state.cloud_registry.credentials_for(&settings.cloud)?;

    // If artifact already lives in the same cloud provider (already AES-256 encrypted!), copy server-side!
    let uploaded = if let Some((art_provider, art_file_id)) = parse_cloud_uri(&artifact.file_path) {
        if art_provider == provider_id {
            let exports_folder_id = CloudFolder::Exports
                .ensure(
                    provider.as_ref(),
                    &creds,
                    &settings.cloud,
                    state.settings_repo.as_ref(),
                )
                .await?;
            provider
                .copy_file(&creds, &art_file_id, &artifact.file_name, &exports_folder_id)
                .await?
        } else {
            return Err(build_in_other_cloud());
        }
    } else {
        let local_src = std::path::PathBuf::from(&artifact.file_path);
        if !local_src.exists() {
            return Err(build_file_missing());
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

        let res = CloudFolder::Exports
            .publish(
                provider.as_ref(),
                &creds,
                &settings.cloud,
                state.settings_repo.as_ref(),
                &enc_tmp,
                &artifact.file_name,
            )
            .await;
        let _ = std::fs::remove_file(&enc_tmp);
        res?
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
    })
    .into_response())
}

pub(super) fn build_in_other_cloud() -> ApiError {
    ApiError::new(
        ErrorCode::BuildInOtherCloud,
        "the artifact belongs to a cloud provider other than the active one",
    )
}

pub(super) fn build_file_missing() -> ApiError {
    ApiError::new(ErrorCode::BuildFileMissing, "the local build file no longer exists on the server")
}

pub(super) fn enabled_provider(
    state: &AppState,
    id: CloudProviderId,
) -> Result<Arc<dyn CloudStorageProvider>, ApiError> {
    let provider = state.cloud_registry.get(id).ok_or_else(|| {
        ApiError::new(
            ErrorCode::CloudProviderUnavailable,
            format!("cloud provider '{}' is not supported", id),
        )
    })?;
    if !provider.enabled() {
        return Err(ApiError::new(
            ErrorCode::CloudProviderNotEnabled,
            format!("{} is not enabled yet", provider.name()),
        )
        .with("provider", provider.name()));
    }
    Ok(provider)
}

/// The provider of a sign-in. A client that does not say it means the active one, or Google Drive if
/// WebDAV is active, because it has no sign-in.
fn sign_in_provider(requested: Option<CloudProviderId>, cloud: &CloudConfig) -> CloudProviderId {
    requested.unwrap_or(match cloud.active_provider {
        CloudProviderId::Webdav => CloudProviderId::GoogleDrive,
        active => active,
    })
}

fn oauth_of(provider: &dyn CloudStorageProvider) -> Result<&dyn CloudOAuthProvider, ApiError> {
    provider.oauth().ok_or_else(|| {
        ApiError::cloud_provider(format!("{} does not use OAuth sign-in.", provider.name()))
    })
}

pub fn cloud_provider_unavailable() -> ApiError {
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

fn validate_optional_http_url(raw: Option<&str>) -> Result<Option<String>, ApiError> {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let mut parsed = reqwest::Url::parse(trimmed)
        .map_err(|_| ApiError::invalid_request("return_url must be a valid HTTP(S) URL"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(ApiError::invalid_request(
            "return_url must use http:// or https://",
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(ApiError::invalid_request(
            "return_url must not include embedded credentials",
        ));
    }
    if parsed.host_str().is_none() {
        return Err(ApiError::invalid_request("return_url is missing a host"));
    }
    parsed.set_fragment(None);
    Ok(Some(parsed.to_string()))
}

fn url_origin(raw: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(raw).ok()?;
    let host = parsed.host_str()?;
    match parsed.port() {
        Some(port) => Some(format!("{}://{}:{}", parsed.scheme(), host, port)),
        None => Some(format!("{}://{}", parsed.scheme(), host)),
    }
}

async fn store_pending_oauth_state(
    state: &AppState,
    token: String,
    entry: PendingCloudOAuthState,
) {
    let mut guard = state.cloud_oauth_states.write().await;
    let now = Instant::now();
    guard.retain(|_, v| now.saturating_duration_since(v.created_at) <= OAUTH_STATE_TTL);
    while guard.len() >= MAX_PENDING_OAUTH_STATES {
        if let Some(oldest_key) = guard
            .iter()
            .min_by_key(|(_, v)| v.created_at)
            .map(|(k, _)| k.clone())
        {
            guard.remove(&oldest_key);
        } else {
            break;
        }
    }
    guard.insert(token, entry);
}

async fn consume_pending_oauth_state(
    state: &AppState,
    token: &str,
    expected_provider: CloudProviderId,
    expected_mode: CloudOAuthMode,
) -> Result<(), ApiError> {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return Err(ApiError::new(
            ErrorCode::CloudOauthStateInvalid,
            "OAuth authorization state is missing. Start the Google Drive sign-in again.",
        ));
    }
    let mut guard = state.cloud_oauth_states.write().await;
    let now = Instant::now();
    guard.retain(|_, v| now.saturating_duration_since(v.created_at) <= OAUTH_STATE_TTL);
    let Some(pending) = guard.remove(trimmed) else {
        return Err(ApiError::new(
            ErrorCode::CloudOauthStateInvalid,
            "OAuth authorization state is invalid, expired, or has already been used. Start the Google Drive sign-in again.",
        ));
    };
    if pending.provider_id != expected_provider || pending.mode != expected_mode {
        return Err(ApiError::new(
            ErrorCode::CloudOauthStateInvalid,
            "OAuth authorization state does not match the requested provider or mode.",
        ));
    }
    Ok(())
}
