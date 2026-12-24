use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::opencode_local_stats::OpenCodeLocalStats;
use super::opencode_quota_window::OpenCodeQuotaWindow;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OpenCodeUsageResponse {
    pub quota_available: bool,
    pub quota_source: String,
    pub quota_message: Option<String>,
    pub rolling_5h: Option<OpenCodeQuotaWindow>,
    pub weekly: Option<OpenCodeQuotaWindow>,
    pub monthly: Option<OpenCodeQuotaWindow>,
    pub local_stats: Option<OpenCodeLocalStats>,
    pub fetched_at: String,
}
