use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::ai_config::AiConfig;
use super::ai_config_mode::AiConfigMode;

/// Response returned to a user inspecting or updating their own AI agent configuration.
/// In `global` mode, `ai` is always `None` so global credentials and settings are never exposed.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UserAiSettingsResponse {
    pub mode: AiConfigMode,
    pub can_edit: bool,
    pub configured: bool,
    pub ai: Option<AiConfig>,
}
