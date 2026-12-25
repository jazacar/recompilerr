use std::path::PathBuf;

use crate::config::ServerConfig;
use crate::data::model::ai_config::AiConfig;
use crate::data::model::ai_config_mode::AiConfigMode;
use crate::data::model::ai_provider_id::AiProviderId;
use crate::data::model::ai_transport_mode::AiTransportMode;
use crate::data::model::app_settings::AppSettings;
use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;
use crate::data::repo::user_ai_settings_repository::UserAiSettingsRepository;
use crate::engine::ai::opencode_fallback::effective_fallback_setting;

#[derive(Debug, Clone)]
pub struct AiRuntimeConfig {
    pub provider: AiProviderId,
    pub transport: AiTransportMode,
    pub model: String,
    pub opencode_fallback_model: String,
    pub api_key: Option<String>,
    pub agent_home_dir: PathBuf,
    pub simulate_mode: bool,
}

fn sanitize_user_dir_segment(user_id: &str) -> String {
    let cleaned: String = user_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "user".to_string()
    } else {
        cleaned
    }
}

/// Root directory holding a single user's isolated CLI/agent home directories (OpenCode sessions,
/// local usage stats, XDG state). Deleted when the user account or personal AI config is cleared.
pub fn user_agent_home_root(config: &ServerConfig, user_id: &str) -> PathBuf {
    config
        .work_dir
        .join(".users")
        .join(sanitize_user_dir_segment(user_id))
}

/// Provider-specific isolated CLI/agent home directory for a single user.
pub fn user_agent_home_dir(
    config: &ServerConfig,
    user_id: &str,
    provider: AiProviderId,
) -> PathBuf {
    let root = user_agent_home_root(config, user_id);
    if provider == AiProviderId::Opencode {
        root.join(".opencode")
    } else {
        root.join(".agents").join(provider.as_str())
    }
}

impl AiRuntimeConfig {
    pub fn from_settings(settings: &AppSettings, config: &ServerConfig) -> Self {
        let provider = settings.ai.provider;
        let transport = settings.ai.transport;
        let model = if !settings.ai.model.trim().is_empty() {
            settings.ai.model.clone()
        } else if provider == AiProviderId::Opencode && !settings.opencode_model.trim().is_empty() {
            settings.opencode_model.clone()
        } else if provider == AiProviderId::Opencode && !config.opencode_model.trim().is_empty() {
            config.opencode_model.clone()
        } else {
            provider.default_model().to_string()
        };
        let api_key = settings
            .ai
            .key_for(provider)
            .map(String::from)
            .or_else(|| {
                if provider == AiProviderId::Opencode {
                    settings.opencode_token_raw.clone()
                } else {
                    None
                }
            });
        let opencode_fallback_model = effective_fallback_setting(
            &settings.opencode_fallback_model,
            &config.opencode_fallback_model,
        )
        .to_string();
        let agent_home_dir = if provider == AiProviderId::Opencode {
            config.opencode_home_dir()
        } else {
            config.work_dir.join(".agents").join(provider.as_str())
        };
        Self {
            provider,
            transport,
            model,
            opencode_fallback_model,
            api_key,
            agent_home_dir,
            simulate_mode: config.simulate_pipeline,
        }
    }

    pub fn from_user_ai(user_id: &str, ai: &AiConfig, config: &ServerConfig) -> Self {
        let provider = ai.provider;
        let transport = ai.transport;
        let model = if !ai.model.trim().is_empty() {
            ai.model.clone()
        } else {
            provider.default_model().to_string()
        };
        let api_key = ai.key_for(provider).map(String::from);
        let opencode_fallback_model =
            effective_fallback_setting("", &config.opencode_fallback_model).to_string();
        let agent_home_dir = user_agent_home_dir(config, user_id, provider);
        Self {
            provider,
            transport,
            model,
            opencode_fallback_model,
            api_key,
            agent_home_dir,
            simulate_mode: config.simulate_pipeline,
        }
    }

    /// Central resolver for every discovery, build and error-diagnosis job.
    ///
    /// - In `global` mode, or when `requested_by_user_id` is `None` (scheduled checks and automatic
    ///   recompilation), returns the administrator's global configuration.
    /// - In `per_user` mode for a user-requested job, loads that user's personal configuration and
    ///   **never falls back silently to the global API key**.
    pub async fn resolve_for_job(
        settings: &AppSettings,
        config: &ServerConfig,
        user_ai_repo: &dyn UserAiSettingsRepository,
        requested_by_user_id: Option<&str>,
    ) -> Result<Self, CodedError> {
        if settings.ai_config_mode == AiConfigMode::Global {
            return Ok(Self::from_settings(settings, config));
        }

        let Some(uid) = requested_by_user_id.map(str::trim).filter(|s| !s.is_empty()) else {
            // Scheduled checks and system jobs always use the server's global configuration.
            return Ok(Self::from_settings(settings, config));
        };

        let user_ai = user_ai_repo
            .get(uid)
            .await
            .map_err(|e| CodedError::new(ErrorCode::InternalError, e.to_string()))?;

        let Some(ai) = user_ai else {
            return Err(CodedError::new(
                ErrorCode::UserAiNotConfigured,
                "Your personal AI agent is not configured. Open Settings -> AI to save your own API key and model.",
            ));
        };

        validate_api_key_safety(ai.provider, ai.transport, ai.key_for(ai.provider))?;

        if !ai.is_configured_for_jobs() {
            return Err(CodedError::new(
                ErrorCode::UserAiNotConfigured,
                "Your personal AI agent configuration is incomplete. Open Settings -> AI to save a valid API key for your selected provider.",
            ));
        }

        let mut resolved = Self::from_user_ai(uid, &ai, config);
        resolved.opencode_fallback_model = effective_fallback_setting(
            &settings.opencode_fallback_model,
            &config.opencode_fallback_model,
        )
        .to_string();
        Ok(resolved)
    }
}

/// Proactively rejects known consumer subscription OAuth token formats pasted into API key inputs
/// so users are protected from provider Terms of Service violations and account bans.
pub fn validate_api_key_safety(
    provider: AiProviderId,
    transport: AiTransportMode,
    raw_key: Option<&str>,
) -> Result<(), CodedError> {
    let Some(key) = raw_key.map(str::trim).filter(|k| !k.is_empty()) else {
        return Ok(());
    };
    let lower = key.to_ascii_lowercase();

    // Anthropic consumer OAuth tokens (`sk-ant-oat01-...` from `claude setup-token` / CLI login)
    if lower.starts_with("sk-ant-oat") {
        return Err(CodedError::new(
            ErrorCode::AiConsumerOauthTokenProhibited,
            "Anthropic consumer OAuth tokens (sk-ant-oat*) are prohibited in Recompilerr. Using extracted subscription tokens in API mode or third-party harnesses violates Anthropic's Terms of Service and can result in immediate account suspension or permanent ban. Use an official pay-as-you-go Anthropic Console API key (sk-ant-api*).",
        ));
    }

    // Also guard against pasting Claude OAuth JSON credential files directly
    if provider == AiProviderId::Claude
        && transport == AiTransportMode::Api
        && (lower.contains("claudeaioauth") || lower.contains("refresh_token"))
    {
        return Err(CodedError::new(
            ErrorCode::AiConsumerOauthTokenProhibited,
            "Consumer CLI OAuth credential blobs are prohibited in API mode. Use an official pay-as-you-go Anthropic Console API key (sk-ant-api*).",
        ));
    }

    Ok(())
}
