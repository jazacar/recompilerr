use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::ai_provider_id::AiProviderId;
use super::ai_transport_mode::AiTransportMode;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AiModelsResponse {
    pub provider: AiProviderId,
    pub transport: AiTransportMode,
    pub models: Vec<String>,
    pub current_model: String,
    pub source: String,
}
