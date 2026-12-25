use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::ai_provider_id::AiProviderId;
use super::ai_transport_mode::AiTransportMode;
use super::opencode_local_stats::OpenCodeLocalStats;
use super::opencode_quota_window::OpenCodeQuotaWindow;
use super::opencode_usage_response::OpenCodeUsageResponse;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AiUsageResponse {
    pub provider: AiProviderId,
    pub transport: AiTransportMode,
    pub quota_available: bool,
    pub quota_source: String,
    pub quota_message: Option<String>,
    pub rolling_5h: Option<OpenCodeQuotaWindow>,
    pub weekly: Option<OpenCodeQuotaWindow>,
    pub monthly: Option<OpenCodeQuotaWindow>,
    pub key_usage_usd: Option<f64>,
    pub key_limit_usd: Option<f64>,
    pub key_remaining_usd: Option<f64>,
    pub local_stats: Option<OpenCodeLocalStats>,
    pub fetched_at: String,
}

impl AiUsageResponse {
    pub fn from_opencode(usage: OpenCodeUsageResponse, transport: AiTransportMode) -> Self {
        Self {
            provider: AiProviderId::Opencode,
            transport,
            quota_available: usage.quota_available,
            quota_source: usage.quota_source,
            quota_message: usage.quota_message,
            rolling_5h: usage.rolling_5h,
            weekly: usage.weekly,
            monthly: usage.monthly,
            key_usage_usd: None,
            key_limit_usd: None,
            key_remaining_usd: None,
            local_stats: usage.local_stats,
            fetched_at: usage.fetched_at,
        }
    }
}
