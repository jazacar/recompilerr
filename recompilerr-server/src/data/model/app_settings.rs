use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::ai_config::AiConfig;
use super::ai_config_mode::AiConfigMode;
use super::ai_provider_id::AiProviderId;
use super::blackout_window::BlackoutWindow;
use super::build_cache_mode::BuildCacheMode;
use super::cloud_config::CloudConfig;
use super::target_os_flags::TargetOsFlags;
use crate::util::crypto::mask_key;
use crate::util::system_cpu_count::detect_available_cpus;

pub const DEFAULT_OPENCODE_MODEL: &str = "opencode/big-pickle";
pub const DEFAULT_OPENCODE_FALLBACK_MODEL: &str = "auto";

fn default_opencode_fallback_model() -> String {
    DEFAULT_OPENCODE_FALLBACK_MODEL.to_string()
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AppSettings {
    pub opencode_connected: bool,
    pub opencode_model: String,
    /// Fallback model setting: `"auto"` (automatic default), `"none"` (disabled), or a specific `provider/model` identifier.
    #[serde(default = "default_opencode_fallback_model")]
    pub opencode_fallback_model: String,
    /// Text to show for the saved key: dots, and the end of a long one
    pub opencode_token_masked: Option<String>,
    pub opencode_token_set: bool,
    /// Text to show for the saved key: dots, and the end of a long one
    pub github_token_masked: Option<String>,
    pub github_token_set: bool,
    pub cpu_assigned: u32,
    pub concurrency: u32,
    pub check_frequency: String,
    pub auto_recompile: bool,
    pub retention: String,
    #[serde(default)]
    pub build_cache_mode: BuildCacheMode,
    pub quiet_enabled: bool,
    pub quiet_rules: Vec<BlackoutWindow>,
    pub target_os: TargetOsFlags,
    #[serde(default)]
    pub ai: AiConfig,
    /// Policy controlling whether every user shares the admin's global AI config (`global`)
    /// or each user manages their own personal AI config (`per_user`).
    #[serde(default)]
    pub ai_config_mode: AiConfigMode,
    #[serde(default)]
    pub cloud: CloudConfig,
    /// When true (default), every REST and MCP request requires a valid JWT or API token.
    #[serde(default = "default_true")]
    pub api_auth_required: bool,
    /// Admin user ID on whose behalf tokenless API/MCP requests execute when `api_auth_required == false`.
    #[serde(default)]
    pub api_unauthenticated_admin_user_id: Option<String>,
    /// Read-only display username of the bound unauthenticated admin account.
    #[serde(default)]
    pub api_unauthenticated_admin_username: Option<String>,
    /// True when `RECOMPILERR_FORCE_AUTH=true` locks `api_auth_required` to `true`.
    #[serde(default)]
    pub api_auth_forced_by_env: bool,
    #[serde(skip_serializing, skip_deserializing, default)]
    #[schema(ignore)]
    pub opencode_token_raw: Option<String>,
    #[serde(skip_serializing, skip_deserializing, default)]
    #[schema(ignore)]
    pub github_token_raw: Option<String>,
}

impl Default for AppSettings {
    fn default() -> Self {
        let total_cpus = detect_available_cpus();
        let default_cpus = (total_cpus / 2).max(1);
        Self {
            opencode_connected: false,
            opencode_model: DEFAULT_OPENCODE_MODEL.to_string(),
            opencode_fallback_model: DEFAULT_OPENCODE_FALLBACK_MODEL.to_string(),
            opencode_token_masked: None,
            opencode_token_set: false,
            github_token_masked: None,
            github_token_set: false,
            cpu_assigned: default_cpus,
            concurrency: 1,
            check_frequency: "weekly".to_string(),
            auto_recompile: false,
            retention: "last2".to_string(),
            build_cache_mode: BuildCacheMode::default(),
            quiet_enabled: false,
            quiet_rules: Vec::new(),
            target_os: TargetOsFlags::default(),
            ai: AiConfig::default(),
            ai_config_mode: AiConfigMode::Global,
            cloud: CloudConfig::default(),
            api_auth_required: true,
            api_unauthenticated_admin_user_id: None,
            api_unauthenticated_admin_username: None,
            api_auth_forced_by_env: false,
            opencode_token_raw: None,
            github_token_raw: None,
        }
    }
}

impl AppSettings {
    pub fn refresh_masked_tokens(&mut self) {
        // Keep legacy `opencode_*` fields synchronized with `ai` when OpenCode is active.
        if let Some(tok) = self
            .opencode_token_raw
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            self.ai
                .provider_keys_raw
                .insert(AiProviderId::Opencode, tok.to_string());
        } else {
            self.ai.provider_keys_raw.remove(&AiProviderId::Opencode);
        }

        if self.ai.provider == AiProviderId::Opencode {
            self.ai.api_key_raw = self.opencode_token_raw.clone();
            if !self.opencode_model.trim().is_empty() && self.ai.model.trim().is_empty() {
                self.ai.model = self.opencode_model.clone();
            }
        }

        self.ai.refresh_masked_keys();

        if self.ai.provider == AiProviderId::Opencode {
            self.opencode_token_raw = self.ai.api_key_raw.clone();
            if !self.ai.model.trim().is_empty() {
                self.opencode_model = self.ai.model.clone();
            }
            self.opencode_connected = self.ai.connected;
        }

        self.opencode_token_set = self
            .opencode_token_raw
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
        self.opencode_token_masked = mask_key(self.opencode_token_raw.as_deref());

        self.github_token_set = self
            .github_token_raw
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
        self.github_token_masked = mask_key(self.github_token_raw.as_deref());

        self.cloud.refresh_masked_secrets();
    }
}
