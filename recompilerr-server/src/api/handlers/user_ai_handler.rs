use axum::extract::{Query, State};
use axum::Json;
use serde::Deserialize;
use utoipa::ToSchema;

use crate::api::auth_middleware::AuthUser;
use crate::api::error::ApiError;
use crate::api::handlers::settings_handler::{AiScopeQuery, TestAiRequest};
use crate::api::typed_secret::typed_secret;
use crate::data::model::ai_config::AiConfig;
use crate::data::model::ai_config_mode::AiConfigMode;
use crate::data::model::ai_models_response::AiModelsResponse;
use crate::data::model::ai_provider_id::AiProviderId;
use crate::data::model::ai_provider_info::AiProviderInfo;
use crate::data::model::ai_transport_mode::AiTransportMode;
use crate::data::model::ai_usage_response::AiUsageResponse;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::user_ai_settings_response::UserAiSettingsResponse;
use crate::di::app_state::AppState;
use crate::engine::ai::ai_provider::AiConnectionTest;
use crate::engine::ai::ai_runtime_config::{
    user_agent_home_dir, user_agent_home_root, validate_api_key_safety, AiRuntimeConfig,
};
use crate::engine::ai::opencode_fallback::is_valid_opencode_model_id;

#[derive(Debug, Deserialize, Default, ToSchema)]
pub struct UpdateUserAiRequest {
    pub provider: Option<AiProviderId>,
    pub transport: Option<AiTransportMode>,
    pub model: Option<String>,
    #[serde(default, deserialize_with = "typed_secret")]
    pub api_key: Option<String>,
}

async fn require_per_user_mode(state: &AppState) -> Result<(), ApiError> {
    let settings = state.settings_repo.get_settings().await?;
    if settings.ai_config_mode != AiConfigMode::PerUser {
        return Err(ApiError::new(
            ErrorCode::AiPerUserDisabled,
            "Per-user AI agent configuration is disabled while the server enforces global mode.",
        ));
    }
    Ok(())
}

fn validate_model_name(provider: AiProviderId, model: &str) -> Result<String, ApiError> {
    let trimmed = model.trim().to_string();
    if provider == AiProviderId::Opencode {
        if !is_valid_opencode_model_id(&trimmed) {
            return Err(ApiError::new(
                ErrorCode::OpencodeModelInvalid,
                "model must be a valid provider/model identifier without spaces for OpenCode",
            ));
        }
        return Ok(trimmed);
    }
    if trimmed.is_empty()
        || trimmed.len() > 120
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(ApiError::new(
            ErrorCode::OpencodeModelInvalid,
            "model must be a valid model identifier without spaces",
        ));
    }
    Ok(trimmed)
}

#[utoipa::path(
    get,
    path = "/api/v1/me/ai",
    tag = "User AI",
    responses((status = 200, description = "Current user's AI configuration and active server policy mode", body = UserAiSettingsResponse))
)]
pub async fn get_my_ai_settings(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
) -> Result<Json<UserAiSettingsResponse>, ApiError> {
    let settings = state.settings_repo.get_settings().await?;
    if settings.ai_config_mode == AiConfigMode::Global {
        return Ok(Json(UserAiSettingsResponse {
            mode: AiConfigMode::Global,
            can_edit: false,
            configured: false,
            ai: None,
        }));
    }

    let stored = state.user_ai_repo.get(&user.id).await?;
    let configured = stored
        .as_ref()
        .is_some_and(AiConfig::is_configured_for_jobs);
    let ai = stored.unwrap_or_default();
    Ok(Json(UserAiSettingsResponse {
        mode: AiConfigMode::PerUser,
        can_edit: true,
        configured,
        ai: Some(ai),
    }))
}

#[utoipa::path(
    put,
    path = "/api/v1/me/ai",
    tag = "User AI",
    request_body = UpdateUserAiRequest,
    responses(
        (status = 200, description = "Updated personal AI configuration", body = UserAiSettingsResponse),
        (status = 400, description = "Invalid model name or prohibited consumer OAuth token"),
        (status = 403, description = "Per-user AI configuration is disabled by administrator policy")
    )
)]
pub async fn update_my_ai_settings(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Json(req): Json<UpdateUserAiRequest>,
) -> Result<Json<UserAiSettingsResponse>, ApiError> {
    require_per_user_mode(&state).await?;

    let mut ai = state.user_ai_repo.get(&user.id).await?.unwrap_or_default();

    if let Some(provider) = req.provider {
        let prev_provider = ai.provider;
        let prev_model = ai.model.trim().to_string();
        if !prev_model.is_empty() {
            ai.provider_models
                .insert(prev_provider.as_str().to_string(), prev_model);
        }
        ai.provider = provider;
        if req.transport.is_none() {
            ai.transport = provider.default_transport();
        }
        if req.model.is_none() {
            ai.model = ai
                .provider_models
                .get(provider.as_str())
                .cloned()
                .unwrap_or_else(|| provider.default_model().to_string());
        }
        ai.connected = ai.key_for(provider).is_some();
    }

    if let Some(transport) = req.transport {
        ai.transport = transport;
    }

    if let Some(model) = req.model {
        let valid = validate_model_name(ai.provider, &model)?;
        ai.model = valid.clone();
        ai.provider_models
            .insert(ai.provider.as_str().to_string(), valid);
    }

    if let Some(raw_key) = req.api_key {
        let trimmed = raw_key.trim().to_string();
        if trimmed.is_empty() {
            ai.set_key_for(ai.provider, None);
            ai.connected = false;
        } else {
            validate_api_key_safety(ai.provider, ai.transport, Some(&trimmed))?;
            ai.set_key_for(ai.provider, Some(trimmed));
            ai.connected = true;
        }
    }

    let saved = state.user_ai_repo.save(&user.id, &ai).await?;
    let configured = saved.is_configured_for_jobs();
    Ok(Json(UserAiSettingsResponse {
        mode: AiConfigMode::PerUser,
        can_edit: true,
        configured,
        ai: Some(saved),
    }))
}

#[utoipa::path(
    delete,
    path = "/api/v1/me/ai",
    tag = "User AI",
    responses(
        (status = 200, description = "Cleared personal AI configuration and isolated agent home directory", body = UserAiSettingsResponse),
        (status = 403, description = "Per-user AI configuration is disabled by administrator policy")
    )
)]
pub async fn clear_my_ai_settings(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
) -> Result<Json<UserAiSettingsResponse>, ApiError> {
    require_per_user_mode(&state).await?;
    let _ = state.user_ai_repo.delete(&user.id).await?;
    let home = user_agent_home_root(&state.config, &user.id);
    if home.exists() {
        let _ = std::fs::remove_dir_all(&home);
    }
    Ok(Json(UserAiSettingsResponse {
        mode: AiConfigMode::PerUser,
        can_edit: true,
        configured: false,
        ai: Some(AiConfig::default()),
    }))
}

#[utoipa::path(
    get,
    path = "/api/v1/me/ai/providers",
    tag = "User AI",
    responses(
        (status = 200, description = "List supported AI providers and detected CLI binaries", body = [AiProviderInfo]),
        (status = 403, description = "Per-user AI configuration is disabled by administrator policy")
    )
)]
pub async fn list_my_ai_providers(
    State(state): State<AppState>,
    AuthUser(_user): AuthUser,
) -> Result<Json<Vec<AiProviderInfo>>, ApiError> {
    require_per_user_mode(&state).await?;
    let providers = state.ai_registry.list_providers_info().await;
    Ok(Json(providers))
}

#[utoipa::path(
    get,
    path = "/api/v1/me/ai/models",
    tag = "User AI",
    params(AiScopeQuery),
    responses(
        (status = 200, description = "Available AI models for the current user's personal configuration", body = AiModelsResponse),
        (status = 400, description = "Unknown provider or transport query parameter"),
        (status = 403, description = "Per-user AI configuration is disabled by administrator policy")
    )
)]
pub async fn list_my_ai_models(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Query(query): Query<AiScopeQuery>,
) -> Result<Json<AiModelsResponse>, ApiError> {
    require_per_user_mode(&state).await?;
    let (provider_override, transport_override) = query.resolve()?;
    let ai = state.user_ai_repo.get(&user.id).await?.unwrap_or_default();
    let mut cfg = AiRuntimeConfig::from_user_ai(&user.id, &ai, &state.config);
    if let Some(p) = provider_override {
        cfg.provider = p;
        cfg.api_key = ai.key_for(p).map(String::from);
        cfg.agent_home_dir = user_agent_home_dir(&state.config, &user.id, p);
        cfg.model = ai
            .provider_models
            .get(p.as_str())
            .cloned()
            .unwrap_or_else(|| p.default_model().to_string());
    }
    if let Some(t) = transport_override {
        cfg.transport = t;
    }

    let (models, source) = state.ai_registry.list_models(&cfg).await;
    Ok(Json(AiModelsResponse {
        provider: cfg.provider,
        transport: cfg.transport,
        models,
        source,
        current_model: cfg.model,
    }))
}

#[utoipa::path(
    get,
    path = "/api/v1/me/ai/usage",
    tag = "User AI",
    params(AiScopeQuery),
    responses(
        (status = 200, description = "Usage and quota metrics strictly for the current user's personal configuration", body = AiUsageResponse),
        (status = 400, description = "Unknown provider or transport query parameter"),
        (status = 403, description = "Per-user AI configuration is disabled by administrator policy")
    )
)]
pub async fn get_my_ai_usage(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Query(query): Query<AiScopeQuery>,
) -> Result<Json<AiUsageResponse>, ApiError> {
    require_per_user_mode(&state).await?;
    let (provider_override, transport_override) = query.resolve()?;
    let ai = state.user_ai_repo.get(&user.id).await?.unwrap_or_default();
    let mut cfg = AiRuntimeConfig::from_user_ai(&user.id, &ai, &state.config);
    if let Some(p) = provider_override {
        cfg.provider = p;
        cfg.api_key = ai.key_for(p).map(String::from);
        cfg.agent_home_dir = user_agent_home_dir(&state.config, &user.id, p);
    }
    if let Some(t) = transport_override {
        cfg.transport = t;
    }

    let usage = state.ai_registry.get_usage(&cfg).await;
    Ok(Json(usage))
}

#[utoipa::path(
    post,
    path = "/api/v1/me/ai/test",
    tag = "User AI",
    request_body = TestAiRequest,
    responses(
        (status = 200, description = "Connectivity test result for the current user's personal AI configuration", body = AiConnectionTest),
        (status = 400, description = "Invalid model name or prohibited consumer OAuth token"),
        (status = 403, description = "Per-user AI configuration is disabled by administrator policy")
    )
)]
pub async fn test_my_ai_connection(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Json(req): Json<TestAiRequest>,
) -> Result<Json<AiConnectionTest>, ApiError> {
    require_per_user_mode(&state).await?;
    let mut ai = state.user_ai_repo.get(&user.id).await?.unwrap_or_default();
    let mut cfg = AiRuntimeConfig::from_user_ai(&user.id, &ai, &state.config);

    let provider = req.provider.unwrap_or(cfg.provider);
    let transport = req.transport.unwrap_or(cfg.transport);
    let provided_key = req
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let provided_model = match req
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(m) => Some(validate_model_name(provider, m)?),
        None => None,
    };

    validate_api_key_safety(provider, transport, provided_key.as_deref())?;

    cfg.provider = provider;
    cfg.transport = transport;
    cfg.agent_home_dir = user_agent_home_dir(&state.config, &user.id, provider);
    cfg.api_key = provided_key
        .clone()
        .or_else(|| ai.key_for(provider).map(String::from));
    cfg.model = provided_model
        .clone()
        .or_else(|| ai.provider_models.get(provider.as_str()).cloned())
        .unwrap_or_else(|| provider.default_model().to_string());

    let result = state.ai_registry.test_connection(&cfg).await;

    if result.ok && req.persist.unwrap_or(false) {
        let prev_provider = ai.provider;
        let prev_model = ai.model.trim().to_string();
        if !prev_model.is_empty() {
            ai.provider_models
                .insert(prev_provider.as_str().to_string(), prev_model);
        }
        ai.provider = provider;
        ai.transport = transport;
        ai.model = cfg.model.clone();
        ai.provider_models
            .insert(provider.as_str().to_string(), cfg.model.clone());
        if provided_key.is_some() {
            ai.set_key_for(provider, provided_key);
        }
        ai.connected = true;
        state.user_ai_repo.save(&user.id, &ai).await?;
    }

    Ok(Json(result))
}
