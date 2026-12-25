use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::ai_transport_mode::AiTransportMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum AiProviderId {
    #[default]
    Opencode,
    Claude,
    Openai,
    Antigravity,
    Openrouter,
}

impl AiProviderId {
    pub const ALL: [AiProviderId; 5] = [
        AiProviderId::Opencode,
        AiProviderId::Claude,
        AiProviderId::Openai,
        AiProviderId::Antigravity,
        AiProviderId::Openrouter,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            AiProviderId::Opencode => "opencode",
            AiProviderId::Claude => "claude",
            AiProviderId::Openai => "openai",
            AiProviderId::Antigravity => "antigravity",
            AiProviderId::Openrouter => "openrouter",
        }
    }

    pub fn from_storage_value(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "opencode" => Some(AiProviderId::Opencode),
            "claude" | "anthropic" => Some(AiProviderId::Claude),
            "openai" | "codex" => Some(AiProviderId::Openai),
            "antigravity" | "google" | "gemini" => Some(AiProviderId::Antigravity),
            "openrouter" => Some(AiProviderId::Openrouter),
            _ => None,
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            AiProviderId::Opencode => "OpenCode",
            AiProviderId::Claude => "Claude (Anthropic)",
            AiProviderId::Openai => "OpenAI (Codex / API)",
            AiProviderId::Antigravity => "Antigravity (Google / Gemini)",
            AiProviderId::Openrouter => "OpenRouter",
        }
    }

    pub fn cli_binary(&self) -> Option<&'static str> {
        match self {
            AiProviderId::Opencode => Some("opencode"),
            AiProviderId::Claude => Some("claude"),
            AiProviderId::Openai => Some("codex"),
            AiProviderId::Antigravity => Some("agy"),
            AiProviderId::Openrouter => Some("opencode"),
        }
    }

    pub fn default_transport(&self) -> AiTransportMode {
        match self {
            AiProviderId::Opencode => AiTransportMode::Cli,
            AiProviderId::Openrouter => AiTransportMode::Api,
            AiProviderId::Claude | AiProviderId::Openai | AiProviderId::Antigravity => {
                AiTransportMode::Api
            }
        }
    }

    pub fn default_model(&self) -> &'static str {
        match self {
            AiProviderId::Opencode => "opencode/big-pickle",
            AiProviderId::Claude => "claude-sonnet-4-5",
            AiProviderId::Openai => "gpt-5.2-codex",
            AiProviderId::Antigravity => "gemini-2.5-pro",
            AiProviderId::Openrouter => "anthropic/claude-sonnet-4.5",
        }
    }

    pub fn has_subscription_tos_warning(&self) -> bool {
        matches!(
            self,
            AiProviderId::Claude | AiProviderId::Openai | AiProviderId::Antigravity
        )
    }

    pub fn supports_usage_quota(&self) -> bool {
        matches!(self, AiProviderId::Opencode | AiProviderId::Openrouter)
    }

    pub fn secret_storage_key(&self) -> &'static str {
        match self {
            AiProviderId::Opencode => "opencode_token",
            AiProviderId::Claude => "ai_key_claude",
            AiProviderId::Openai => "ai_key_openai",
            AiProviderId::Antigravity => "ai_key_antigravity",
            AiProviderId::Openrouter => "ai_key_openrouter",
        }
    }
}
