use std::path::PathBuf;

use crate::config::ServerConfig;
use crate::data::model::ai_provider_id::AiProviderId;
use crate::data::model::ai_transport_mode::AiTransportMode;
use crate::data::model::app_settings::AppSettings;
use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;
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
