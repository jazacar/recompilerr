use axum::extract::{Query, State};
use axum::Json;
use serde::Deserialize;
use utoipa::{IntoParams, ToSchema};

use crate::api::auth_middleware::{AdminUser, AuthUser};
use crate::api::error::ApiError;
use crate::api::typed_secret::typed_secret;
use crate::data::model::ai_config_mode::AiConfigMode;
use crate::data::model::ai_models_response::AiModelsResponse;
use crate::data::model::ai_provider_id::AiProviderId;
use crate::data::model::ai_provider_info::AiProviderInfo;
use crate::data::model::ai_transport_mode::AiTransportMode;
use crate::data::model::ai_usage_response::AiUsageResponse;
use crate::data::model::app_settings::AppSettings;
use crate::data::model::blackout_window::BlackoutWindow;
use crate::data::model::build_cache_mode::BuildCacheMode;
use crate::data::model::check_frequency::CheckFrequency;
use crate::data::model::cloud_provider_id::CloudProviderId;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::opencode_models_response::OpenCodeModelsResponse;
use crate::data::model::opencode_usage_response::OpenCodeUsageResponse;
use crate::data::model::server_status::ServerStatus;
use crate::data::model::storage_backend_mode::StorageBackendMode;
use crate::data::model::target_os_flags::TargetOsFlags;
use crate::data::model::user_role::UserRole;
use crate::di::app_state::AppState;
use crate::engine::ai::ai_provider::AiConnectionTest;
use crate::engine::ai::ai_runtime_config::{validate_api_key_safety, AiRuntimeConfig};
use crate::engine::ai::opencode_fallback::{
    is_valid_opencode_model_id, normalize_fallback_setting,
};
use crate::engine::cloud::cloud_storage_registry::CloudStorageRegistry;

#[derive(Deserialize, ToSchema)]
pub struct UpdateSettingsRequest {
    #[serde(default, deserialize_with = "typed_secret")]
    pub opencode_token: Option<String>,
    pub opencode_model: Option<String>,
    /// Fallback model setting: `"auto"` (or `""`), `"none"` (disabled), or a `provider/model` identifier.
    pub opencode_fallback_model: Option<String>,
    pub ai_provider: Option<AiProviderId>,
    pub ai_transport: Option<AiTransportMode>,
    pub ai_model: Option<String>,
    #[serde(default, deserialize_with = "typed_secret")]
    pub ai_api_key: Option<String>,
    pub ai_config_mode: Option<AiConfigMode>,
    #[serde(default, deserialize_with = "typed_secret")]
    pub github_token: Option<String>,
    pub cpu_assigned: Option<u32>,
    pub concurrency: Option<u32>,
    pub check_frequency: Option<String>,
    pub auto_recompile: Option<bool>,
    pub retention: Option<String>,
    /// `minimal` also deletes the caches of every game that is not being built now. Their next
    /// builds start from zero and can take hours: ask for confirmation first, and show
    /// `storage.build_cache_bytes` of the server status.
    pub build_cache_mode: Option<BuildCacheMode>,
    pub quiet_enabled: Option<bool>,
    pub quiet_rules: Option<Vec<BlackoutWindow>>,
    pub target_os: Option<TargetOsFlags>,
    pub cloud_storage_backend: Option<StorageBackendMode>,
    /// The connection of the previous provider stays saved. In cloud mode, the new one must be
    /// connected, and the games that are shown are the ones that it stores.
    pub cloud_active_provider: Option<CloudProviderId>,
    pub cloud_client_id: Option<String>,
    #[serde(default, deserialize_with = "typed_secret")]
    pub cloud_client_secret: Option<String>,
    /// It cannot change while WebDAV has files with the current one (`zip_password_in_use`)
    #[serde(default, deserialize_with = "typed_secret")]
    pub cloud_zip_password: Option<String>,
    /// Stores new files in WebDAV with the ZIP password. The ones that are there do not change
    pub cloud_encrypt_files: Option<bool>,
    pub cloud_roms_folder_name: Option<String>,
    pub cloud_builds_folder_name: Option<String>,
    pub cloud_exports_folder_name: Option<String>,
    pub api_auth_required: Option<bool>,
}

#[derive(Debug, Deserialize, Default, ToSchema)]
pub struct TestOpenCodeRequest {
    #[serde(default, deserialize_with = "typed_secret")]
    pub token: Option<String>,
    pub model: Option<String>,
}

#[derive(Debug, Deserialize, Default, IntoParams)]
pub struct AiScopeQuery {
    pub provider: Option<String>,
    pub transport: Option<String>,
}

impl AiScopeQuery {
    /// Parses optional `provider` and `transport` query parameters.
    /// Treats `None` or `""` as absent and rejects non-empty unknown values with 400.
    pub fn resolve(&self) -> Result<(Option<AiProviderId>, Option<AiTransportMode>), ApiError> {
        let provider = match self.provider.as_deref() {
            None | Some("") => None,
            Some(raw) => match AiProviderId::from_storage_value(raw) {
                Some(p) => Some(p),
                None => {
                    let allowed = AiProviderId::ALL.map(|p| p.as_str()).join(", ");
                    return Err(ApiError::invalid_request(format!(
                        "Unknown provider '{}'. Allowed values: {}",
                        raw, allowed
                    )));
                }
            },
        };
        let transport = match self.transport.as_deref() {
            None | Some("") => None,
            Some(raw) => match AiTransportMode::from_storage_value(raw) {
                Some(t) => Some(t),
                None => {
                    return Err(ApiError::invalid_request(format!(
                        "Unknown transport '{}'. Allowed values: cli, api",
                        raw
                    )));
                }
            },
        };
        Ok((provider, transport))
    }
}

#[derive(Debug, Deserialize, Default, ToSchema)]
pub struct TestAiRequest {
    pub provider: Option<AiProviderId>,
    pub transport: Option<AiTransportMode>,
    #[serde(default, deserialize_with = "typed_secret")]
    pub api_key: Option<String>,
    pub model: Option<String>,
    /// When true (default false), persists verified credentials and provider/model selection.
    pub persist: Option<bool>,
}

#[utoipa::path(
    get,
    path = "/api/v1/server/status",
    tag = "System",
    responses((status = 200, description = "Current server runtime and storage status", body = ServerStatus))
)]
pub async fn get_server_status(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
) -> Result<Json<ServerStatus>, ApiError> {
    let status = state.scheduler.server_status().await?;
    Ok(Json(if user.role == UserRole::Admin {
        status
    } else {
        status.redact_for_user()
    }))
}

pub async fn enrich_api_access_settings(state: &AppState, settings: &mut AppSettings) {
    settings.api_auth_forced_by_env = state.config.force_auth;
    if state.config.force_auth {
        settings.api_auth_required = true;
        settings.api_unauthenticated_admin_user_id = None;
        settings.api_unauthenticated_admin_username = None;
        return;
    }
    if settings.api_auth_required {
        settings.api_unauthenticated_admin_username = None;
        return;
    }
    settings.api_unauthenticated_admin_username = match settings
        .api_unauthenticated_admin_user_id
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        Some(uid) => state
            .user_repo
            .find_by_id(uid)
            .await
            .ok()
            .flatten()
            .filter(|u| u.active && u.role == UserRole::Admin)
            .map(|u| u.username),
        None => None,
    };
}

#[utoipa::path(
    get,
    path = "/api/v1/settings",
    tag = "Settings",
    responses((status = 200, description = "Server settings", body = AppSettings))
)]
pub async fn get_settings(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
) -> Result<Json<AppSettings>, ApiError> {
    let mut settings = state.scheduler.reconcile_cpu_cores().await?;
    if settings.opencode_model.trim().is_empty() {
        settings.opencode_model = state.config.opencode_model.clone();
    }
    if settings.opencode_fallback_model.trim().is_empty() {
        settings.opencode_fallback_model = state.config.opencode_fallback_model.clone();
    }
    enrich_api_access_settings(&state, &mut settings).await;
    Ok(Json(settings))
}

#[utoipa::path(
    put,
    path = "/api/v1/settings",
    tag = "Settings",
    request_body = UpdateSettingsRequest,
    responses(
        (status = 200, description = "Updated server settings", body = AppSettings),
        (status = 400, description = "Invalid value, or cloud storage without a connected provider or, unless it is WebDAV without encryption, a ZIP password"),
        (status = 409, description = "The storage mode cannot change while builds, uploads, searches, imports or exports are in progress, the ZIP password cannot change while WebDAV has files with it (`zip_password_in_use`), or API auth is locked by RECOMPILERR_FORCE_AUTH")
    )
)]
pub async fn update_settings(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Json(req): Json<UpdateSettingsRequest>,
) -> Result<Json<AppSettings>, ApiError> {
    let force_auth = state.config.force_auth;
    let admin_id = admin.id.clone();
    let admin_username = admin.username.clone();
    let mode_changed = req.ai_config_mode.is_some();
    let cache_mode = req.build_cache_mode;
    let cpu_total = state.scheduler.available_cpus();
    let mut saved = state
        .storage_switch
        .update_settings(|settings| {
            apply_update(
                settings,
                req,
                &state.cloud_registry,
                force_auth,
                &admin_id,
                &admin_username,
                cpu_total,
            )
        })
        .await?;
    enrich_api_access_settings(&state, &mut saved).await;
    if mode_changed {
        state.scheduler.broadcast_status_with(&saved).await;
    }
    if let Some(mode) = cache_mode {
        state.scheduler.apply_cache_mode(mode);
    }
    Ok(Json(saved))
}

const MIN_ZIP_PASSWORD_LEN: usize = 4;
const RETENTION_VALUES: [&str; 4] = ["last1", "last2", "last3", "all"];

fn apply_update(
    settings: &mut AppSettings,
    req: UpdateSettingsRequest,
    cloud_registry: &CloudStorageRegistry,
    force_auth: bool,
    admin_id: &str,
    admin_username: &str,
    cpu_total: u32,
) -> Result<(), ApiError> {
    let cpu_total = cpu_total.max(1);

    if let Some(provider) = req.ai_provider {
        if provider != settings.ai.provider {
            if !settings.ai.model.trim().is_empty() {
                settings
                    .ai
                    .provider_models
                    .insert(settings.ai.provider.as_str().to_string(), settings.ai.model.clone());
            }
            settings.ai.provider = provider;
            settings.ai.model = settings
                .ai
                .provider_models
                .get(provider.as_str())
                .cloned()
                .unwrap_or_else(|| provider.default_model().to_string());
            settings.ai.api_key_raw = settings.ai.provider_keys_raw.get(&provider).cloned();
            settings.ai.connected = settings.ai.api_key_raw.is_some();
        }
    }

    if let Some(transport) = req.ai_transport {
        settings.ai.transport = transport;
    }

    if let Some(tok) = req.opencode_token {
        let trimmed = tok.trim().to_string();
        validate_api_key_safety(AiProviderId::Opencode, settings.ai.transport, Some(&trimmed))?;
        if trimmed.is_empty() {
            settings.opencode_token_raw = None;
            settings.ai.set_key_for(AiProviderId::Opencode, None);
            if settings.ai.provider == AiProviderId::Opencode {
                settings.ai.connected = false;
            }
            settings.opencode_connected = false;
        } else {
            settings.opencode_token_raw = Some(trimmed.clone());
            settings.ai.set_key_for(AiProviderId::Opencode, Some(trimmed));
            if settings.ai.provider == AiProviderId::Opencode {
                settings.ai.connected = true;
            }
            settings.opencode_connected = true;
        }
    }

    if let Some(key) = req.ai_api_key {
        let trimmed = key.trim().to_string();
        validate_api_key_safety(settings.ai.provider, settings.ai.transport, Some(&trimmed))?;
        let active_provider = settings.ai.provider;
        if trimmed.is_empty() {
            settings.ai.set_key_for(active_provider, None);
            if active_provider == AiProviderId::Opencode {
                settings.opencode_token_raw = None;
                settings.opencode_connected = false;
            }
            settings.ai.connected = false;
        } else {
            settings.ai.set_key_for(active_provider, Some(trimmed.clone()));
            if active_provider == AiProviderId::Opencode {
                settings.opencode_token_raw = Some(trimmed);
                settings.opencode_connected = true;
            }
            settings.ai.connected = true;
        }
    }

    if let Some(model) = req.opencode_model {
        let trimmed = model.trim().to_string();
        if !is_valid_opencode_model_id(&trimmed) {
            return Err(ApiError::new(
                ErrorCode::OpencodeModelInvalid,
                "opencode_model must be a valid provider/model identifier without spaces",
            ));
        }
        settings.opencode_model = trimmed.clone();
        settings
            .ai
            .provider_models
            .insert(AiProviderId::Opencode.as_str().to_string(), trimmed.clone());
        if settings.ai.provider == AiProviderId::Opencode {
            settings.ai.model = trimmed;
        }
    }

    if let Some(model) = req.ai_model {
        let trimmed = model.trim().to_string();
        if settings.ai.provider == AiProviderId::Opencode {
            if !is_valid_opencode_model_id(&trimmed) {
                return Err(ApiError::new(
                    ErrorCode::OpencodeModelInvalid,
                    "ai_model must be a valid provider/model identifier without spaces for OpenCode",
                ));
            }
        } else if trimmed.is_empty()
            || trimmed.len() > 120
            || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(ApiError::new(
                ErrorCode::OpencodeModelInvalid,
                "ai_model must be a valid model identifier without spaces",
            ));
        }
        settings.ai.model = trimmed.clone();
        settings
            .ai
            .provider_models
            .insert(settings.ai.provider.as_str().to_string(), trimmed.clone());
        if settings.ai.provider == AiProviderId::Opencode {
            settings.opencode_model = trimmed;
        }
    }

    if let Some(mode) = req.ai_config_mode {
        settings.ai_config_mode = mode;
    }

    if let Some(fallback_model) = req.opencode_fallback_model {
        let normalized = normalize_fallback_setting(&fallback_model).map_err(|msg| {
            ApiError::new(ErrorCode::OpencodeModelInvalid, msg)
        })?;
        settings.opencode_fallback_model = normalized;
    }

    if let Some(tok) = req.github_token {
        let trimmed = tok.trim().to_string();
        settings.github_token_raw = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        };
    }

    if let Some(cpus) = req.cpu_assigned {
        settings.cpu_assigned = cpus;
    }
    settings.cpu_assigned = settings.cpu_assigned.clamp(1, cpu_total);
    if let Some(conc) = req.concurrency {
        settings.concurrency = conc.clamp(1, 4);
    }
    if let Some(freq) = req.check_frequency {
        let Some(parsed) = CheckFrequency::from_value(&freq) else {
            let allowed = CheckFrequency::ALL.map(|f| f.as_str()).join(", ");
            return Err(ApiError::new(
                ErrorCode::CheckFrequencyInvalid,
                format!("check_frequency must be one of: {}", allowed),
            )
            .with("allowed", allowed.as_str()));
        };
        settings.check_frequency = parsed.as_str().to_string();
    }
    if let Some(auto) = req.auto_recompile {
        settings.auto_recompile = auto;
    }
    if let Some(ret) = req.retention {
        let low = ret.trim().to_lowercase();
        if !RETENTION_VALUES.contains(&low.as_str()) {
            let allowed = RETENTION_VALUES.join(", ");
            return Err(ApiError::new(
                ErrorCode::RetentionInvalid,
                format!("retention must be one of: {}", allowed),
            )
            .with("allowed", allowed.as_str()));
        }
        settings.retention = low;
    }
    if let Some(mode) = req.build_cache_mode {
        settings.build_cache_mode = mode;
    }
    if let Some(quiet) = req.quiet_enabled {
        settings.quiet_enabled = quiet;
    }
    if let Some(rules) = req.quiet_rules {
        settings.quiet_rules = rules;
    }
    if let Some(os) = req.target_os {
        if !os.any_enabled() {
            return Err(ApiError::new(
                ErrorCode::TargetOsRequired,
                "Enable at least one target operating system.",
            ));
        }
        settings.target_os = os;
    }

    let previous_provider = settings.cloud.active_provider;
    if let Some(provider_id) = req.cloud_active_provider {
        if let Some(prov) = cloud_registry.get(provider_id) {
            if !prov.enabled() {
                return Err(ApiError::new(
                    ErrorCode::CloudProviderNotEnabled,
                    format!("{} is not enabled yet", prov.name()),
                )
                .with("provider", prov.name()));
            }
            settings.cloud.activate(provider_id);
        }
    }
    if let Some(cid) = req.cloud_client_id {
        let trimmed = cid.trim().to_string();
        settings.cloud.client_id = if trimmed.is_empty() { None } else { Some(trimmed) };
    }
    if let Some(sec) = req.cloud_client_secret {
        let trimmed = sec.trim().to_string();
        settings.cloud.client_secret_raw = if trimmed.is_empty() { None } else { Some(trimmed) };
    }
    let is_encryption_changed = req.cloud_zip_password.is_some() || req.cloud_encrypt_files.is_some();
    if let Some(encrypt_files) = req.cloud_encrypt_files {
        let webdav = settings.cloud.webdav.as_mut().ok_or_else(|| {
            ApiError::invalid_request("Only a WebDAV storage can have files without encryption. Connect one first.")
        })?;
        webdav.encrypt_files = encrypt_files;
    }
    if let Some(pw) = req.cloud_zip_password {
        let trimmed = pw.trim().to_string();
        if !trimmed.is_empty() && trimmed.len() < MIN_ZIP_PASSWORD_LEN {
            return Err(ApiError::new(
                ErrorCode::ZipPasswordTooShort,
                format!(
                    "The ZIP password must be at least {} characters long.",
                    MIN_ZIP_PASSWORD_LEN
                ),
            )
            .with("min", MIN_ZIP_PASSWORD_LEN));
        }
        settings.cloud.zip_password_raw = if trimmed.is_empty() { None } else { Some(trimmed) };
    }
    if let Some(folder) = req.cloud_roms_folder_name {
        let trimmed = folder.trim().trim_matches('/').to_string();
        if !trimmed.is_empty() && trimmed != settings.cloud.roms_folder_name {
            settings.cloud.roms_folder_name = trimmed;
            settings.cloud.roms_folder_id = None;
        }
    }
    if let Some(folder) = req.cloud_builds_folder_name {
        let trimmed = folder.trim().trim_matches('/').to_string();
        if !trimmed.is_empty() && trimmed != settings.cloud.builds_folder_name {
            settings.cloud.builds_folder_name = trimmed;
            settings.cloud.builds_folder_id = None;
        }
    }
    if let Some(required) = req.api_auth_required {
        if !required && force_auth {
            return Err(ApiError::new(
                ErrorCode::ApiAuthLockedByConfig,
                "API authentication cannot be disabled because RECOMPILERR_FORCE_AUTH is enabled",
            ));
        }
        if !required {
            if settings.api_auth_required
                || settings.api_unauthenticated_admin_user_id.as_deref() != Some(admin_id)
            {
                crate::util::app_logger::warn(
                    "settings_handler::update_settings",
                    &format!(
                        "admin={} disabled API/MCP authentication; tokenless requests now execute as @{}",
                        admin_username, admin_username
                    ),
                );
            }
            settings.api_auth_required = false;
            settings.api_unauthenticated_admin_user_id = Some(admin_id.to_string());
        } else {
            settings.api_auth_required = true;
            settings.api_unauthenticated_admin_user_id = None;
        }
    }
    if let Some(folder) = req.cloud_exports_folder_name {
        let trimmed = folder.trim().trim_matches('/').to_string();
        if !trimmed.is_empty() && trimmed != settings.cloud.exports_folder_name {
            settings.cloud.exports_folder_name = trimmed;
            settings.cloud.exports_folder_id = None;
        }
    }
    settings.refresh_masked_tokens();
    let is_provider_changed = settings.cloud.active_provider != previous_provider;
    if req.cloud_storage_backend.is_some() || is_provider_changed {
        let mode = req.cloud_storage_backend.unwrap_or(settings.cloud.storage_backend);
        if mode == StorageBackendMode::Cloud && !settings.cloud.connected {
            return Err(ApiError::new(
                ErrorCode::CloudNotConnected,
                "Connect a cloud provider before enabling cloud storage.",
            ));
        }
        settings.cloud.storage_backend = mode;
        settings.cloud.require_zip_password()?;
    } else if is_encryption_changed && settings.cloud.active_provider == CloudProviderId::Webdav {
        settings.cloud.require_zip_password()?;
    }

    Ok(())
}

#[utoipa::path(
    get,
    path = "/api/v1/settings/opencode-models",
    tag = "Settings",
    responses((status = 200, description = "Available OpenCode AI models", body = OpenCodeModelsResponse))
)]
pub async fn list_opencode_models(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
) -> Result<Json<OpenCodeModelsResponse>, ApiError> {
    let settings = state.settings_repo.get_settings().await?;
    let current_model = if settings.opencode_model.trim().is_empty() {
        state.config.opencode_model.clone()
    } else {
        settings.opencode_model.clone()
    };

    let (mut models, source) = state
        .ai_provider
        .list_models(settings.opencode_token_raw.as_deref())
        .await;

    if !models.iter().any(|m| m == &current_model) {
        models.insert(0, current_model.clone());
    }

    Ok(Json(OpenCodeModelsResponse {
        models,
        current_model,
        source,
    }))
}

#[utoipa::path(
    get,
    path = "/api/v1/settings/opencode-usage",
    tag = "Settings",
    responses((status = 200, description = "OpenCode Go remaining quota (5h, weekly, monthly) and local CLI usage stats", body = OpenCodeUsageResponse))
)]
pub async fn get_opencode_usage(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
) -> Result<Json<OpenCodeUsageResponse>, ApiError> {
    let settings = state.settings_repo.get_settings().await?;
    let usage = state
        .ai_provider
        .get_usage(settings.opencode_token_raw.as_deref())
        .await;
    Ok(Json(usage))
}

#[utoipa::path(
    post,
    path = "/api/v1/settings/test-opencode",
    tag = "Settings",
    request_body = TestOpenCodeRequest,
    responses((status = 200, description = "OpenCode connectivity test result", body = AiConnectionTest))
)]
pub async fn test_opencode(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Json(req): Json<TestOpenCodeRequest>,
) -> Result<Json<AiConnectionTest>, ApiError> {
    let settings = state.settings_repo.get_settings().await?;
    let provided_token = req
        .token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let provided_model = req
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);

    let effective_token = provided_token
        .as_deref()
        .or(settings.opencode_token_raw.as_deref());
    let effective_model = provided_model
        .as_deref()
        .or_else(|| {
            let saved = settings.opencode_model.trim();
            if saved.is_empty() {
                None
            } else {
                Some(saved)
            }
        })
        .unwrap_or(state.config.opencode_model.as_str());

    let result = state
        .ai_provider
        .test_connection(effective_token, Some(effective_model))
        .await;

    if result.ok {
        let _ = state
            .settings_repo
            .update_settings(&mut |settings| {
                if provided_token.is_some() {
                    settings.opencode_token_raw = provided_token.clone();
                    settings.ai.set_key_for(AiProviderId::Opencode, provided_token.clone());
                }
                if let Some(model) = &provided_model {
                    settings.opencode_model = model.clone();
                    if settings.ai.provider == AiProviderId::Opencode {
                        settings.ai.model = model.clone();
                    }
                }
                settings.opencode_connected = true;
                if settings.ai.provider == AiProviderId::Opencode {
                    settings.ai.connected = true;
                }
                true
            })
            .await;
    }

    Ok(Json(result))
}

#[utoipa::path(
    get,
    path = "/api/v1/settings/ai/providers",
    tag = "Settings",
    responses((status = 200, description = "Supported AI providers, transport modes, and live CLI binary detection", body = [AiProviderInfo]))
)]
pub async fn list_ai_providers(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
) -> Result<Json<Vec<AiProviderInfo>>, ApiError> {
    let providers = state.ai_registry.list_providers_info().await;
    Ok(Json(providers))
}

#[utoipa::path(
    get,
    path = "/api/v1/settings/ai/models",
    tag = "Settings",
    params(AiScopeQuery),
    responses(
        (status = 200, description = "Available AI models for the selected provider and transport", body = AiModelsResponse),
        (status = 400, description = "Unknown provider or transport query parameter")
    )
)]
pub async fn list_ai_models(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Query(query): Query<AiScopeQuery>,
) -> Result<Json<AiModelsResponse>, ApiError> {
    let (provider_override, transport_override) = query.resolve()?;
    let settings = state.settings_repo.get_settings().await?;
    let mut cfg = AiRuntimeConfig::from_settings(&settings, &state.config);
    if let Some(p) = provider_override {
        cfg.provider = p;
        cfg.api_key = settings.ai.key_for(p).map(String::from);
        cfg.model = settings
            .ai
            .provider_models
            .get(p.as_str())
            .cloned()
            .unwrap_or_else(|| p.default_model().to_string());
    }
    if let Some(t) = transport_override {
        cfg.transport = t;
    }

    let (mut models, source) = state.ai_registry.list_models(&cfg).await;
    if !models.iter().any(|m| m == &cfg.model) {
        models.insert(0, cfg.model.clone());
    }

    Ok(Json(AiModelsResponse {
        provider: cfg.provider,
        transport: cfg.transport,
        models,
        current_model: cfg.model,
        source,
    }))
}

#[utoipa::path(
    get,
    path = "/api/v1/settings/ai/usage",
    tag = "Settings",
    params(AiScopeQuery),
    responses(
        (status = 200, description = "AI provider quota or spend summary", body = AiUsageResponse),
        (status = 400, description = "Unknown provider or transport query parameter")
    )
)]
pub async fn get_ai_usage(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Query(query): Query<AiScopeQuery>,
) -> Result<Json<AiUsageResponse>, ApiError> {
    let (provider_override, transport_override) = query.resolve()?;
    let settings = state.settings_repo.get_settings().await?;
    let mut cfg = AiRuntimeConfig::from_settings(&settings, &state.config);
    if let Some(p) = provider_override {
        cfg.provider = p;
        cfg.api_key = settings.ai.key_for(p).map(String::from);
    }
    if let Some(t) = transport_override {
        cfg.transport = t;
    }

    let usage = state.ai_registry.get_usage(&cfg).await;
    Ok(Json(usage))
}

#[utoipa::path(
    post,
    path = "/api/v1/settings/ai/test",
    tag = "Settings",
    request_body = TestAiRequest,
    responses(
        (status = 200, description = "AI provider connectivity test result", body = AiConnectionTest),
        (status = 400, description = "Prohibited consumer OAuth token format")
    )
)]
pub async fn test_ai_connection(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Json(req): Json<TestAiRequest>,
) -> Result<Json<AiConnectionTest>, ApiError> {
    let settings = state.settings_repo.get_settings().await?;
    let mut cfg = AiRuntimeConfig::from_settings(&settings, &state.config);

    let provider = req.provider.unwrap_or(cfg.provider);
    let transport = req.transport.unwrap_or(cfg.transport);
    let provided_key = req
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let provided_model = req
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);

    validate_api_key_safety(provider, transport, provided_key.as_deref())?;

    cfg.provider = provider;
    cfg.transport = transport;
    cfg.api_key = provided_key
        .clone()
        .or_else(|| settings.ai.key_for(provider).map(String::from));
    cfg.model = provided_model
        .clone()
        .or_else(|| settings.ai.provider_models.get(provider.as_str()).cloned())
        .unwrap_or_else(|| provider.default_model().to_string());

    let result = state.ai_registry.test_connection(&cfg).await;

    if result.ok && req.persist.unwrap_or(false) {
        state
            .settings_repo
            .update_settings(&mut |s| {
                let prev_provider = s.ai.provider;
                let prev_model = s.ai.model.trim().to_string();
                if !prev_model.is_empty() {
                    s.ai.provider_models
                        .insert(prev_provider.as_str().to_string(), prev_model);
                }
                s.ai.provider = provider;
                s.ai.transport = transport;
                s.ai.model = cfg.model.clone();
                s.ai.provider_models
                    .insert(provider.as_str().to_string(), cfg.model.clone());
                if provided_key.is_some() {
                    s.ai.set_key_for(provider, provided_key.clone());
                    if provider == AiProviderId::Opencode {
                        s.opencode_token_raw = provided_key.clone();
                    }
                }
                s.ai.connected = true;
                if provider == AiProviderId::Opencode {
                    s.opencode_model = cfg.model.clone();
                    s.opencode_connected = true;
                }
                true
            })
            .await?;
    }

    Ok(Json(result))
}
