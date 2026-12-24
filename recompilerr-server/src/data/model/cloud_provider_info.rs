use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::cloud_provider_id::CloudProviderId;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CloudProviderInfo {
    pub id: CloudProviderId,
    pub name: String,
    pub short_name: String,
    pub enabled: bool,
    pub future: bool,
    pub connected: bool,
    pub account_email: Option<String>,
    pub supports_primary_storage: bool,
    pub supports_direct_transfer: bool,
}
