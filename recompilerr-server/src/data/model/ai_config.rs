use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::ai_provider_id::AiProviderId;
use super::ai_transport_mode::AiTransportMode;
use super::app_settings::DEFAULT_OPENCODE_MODEL;
use crate::util::crypto::mask_key;

fn default_ai_model() -> String {
    DEFAULT_OPENCODE_MODEL.to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AiConfig {
    #[serde(default)]
    pub provider: AiProviderId,
    #[serde(default)]
    pub transport: AiTransportMode,
    #[serde(default = "default_ai_model")]
    pub model: String,
    #[serde(default)]
    pub connected: bool,
    /// Text to show for the saved key: dots, and the end of a long one
    #[serde(default)]
    pub api_key_masked: Option<String>,
    #[serde(default)]
    pub api_key_set: bool,
    /// Per-provider indicator of whether an API key is already saved in the server secret store.
    #[serde(default)]
    pub provider_keys_set: HashMap<String, bool>,
    /// Per-provider remembered model selection so switching providers preserves each configuration.
    #[serde(default)]
    pub provider_models: HashMap<String, String>,
    #[serde(skip_serializing, skip_deserializing, default)]
    #[schema(ignore)]
    pub api_key_raw: Option<String>,
    #[serde(skip_serializing, skip_deserializing, default)]
    #[schema(ignore)]
    pub provider_keys_raw: HashMap<AiProviderId, String>,
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            provider: AiProviderId::Opencode,
            transport: AiTransportMode::Cli,
            model: DEFAULT_OPENCODE_MODEL.to_string(),
            connected: false,
            api_key_masked: None,
            api_key_set: false,
            provider_keys_set: HashMap::new(),
            provider_models: HashMap::new(),
            api_key_raw: None,
            provider_keys_raw: HashMap::new(),
        }
    }
}

impl AiConfig {
    pub fn key_for(&self, provider: AiProviderId) -> Option<&str> {
        if provider == self.provider {
            if let Some(raw) = self
                .api_key_raw
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                return Some(raw);
            }
        }
        self.provider_keys_raw
            .get(&provider)
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    pub fn set_key_for(&mut self, provider: AiProviderId, value: Option<String>) {
        let cleaned = value.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        match cleaned {
            Some(ref v) => {
                self.provider_keys_raw.insert(provider, v.clone());
            }
            None => {
                self.provider_keys_raw.remove(&provider);
            }
        }
        if provider == self.provider {
            self.api_key_raw = cleaned;
        }
        self.refresh_masked_keys();
    }

    pub fn refresh_masked_keys(&mut self) {
        let active_key = self
            .provider_keys_raw
            .get(&self.provider)
            .cloned()
            .or_else(|| self.api_key_raw.clone())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if let Some(ref key) = active_key {
            self.provider_keys_raw.insert(self.provider, key.clone());
        }
        self.api_key_raw = active_key;
        self.api_key_set = self.api_key_raw.is_some();
        self.api_key_masked = mask_key(self.api_key_raw.as_deref());

        let mut set_map = HashMap::new();
        for pid in AiProviderId::ALL {
            let has_key = self
                .provider_keys_raw
                .get(&pid)
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false);
            set_map.insert(pid.as_str().to_string(), has_key);
        }
        self.provider_keys_set = set_map;
    }

    /// Returns true when this configuration has enough credentials/settings to execute AI jobs.
    /// OpenCode, OpenRouter, and all Direct API transports require a non-empty API key.
    pub fn is_configured_for_jobs(&self) -> bool {
        let has_active_key = self.key_for(self.provider).is_some();
        match (self.provider, self.transport) {
            (_, AiTransportMode::Api) => has_active_key,
            (AiProviderId::Opencode | AiProviderId::Openrouter, AiTransportMode::Cli) => {
                has_active_key
            }
            (_, AiTransportMode::Cli) => has_active_key || self.connected,
        }
    }
}
