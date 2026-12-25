use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::ai_provider_id::AiProviderId;
use super::ai_transport_mode::AiTransportMode;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AiProviderInfo {
    pub id: AiProviderId,
    pub name: String,
    pub supported_transports: Vec<AiTransportMode>,
    pub default_transport: AiTransportMode,
    pub default_model: String,
    pub cli_binary: Option<String>,
    pub cli_detected: bool,
    pub requires_api_key_in_api_mode: bool,
    pub supports_usage_quota: bool,
    pub has_subscription_tos_warning: bool,
}
