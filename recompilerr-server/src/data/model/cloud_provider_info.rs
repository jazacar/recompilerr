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
    /// Whether it is the active provider and it is connected
    pub connected: bool,
    /// Whether the server keeps a connection with it, also while another one is active. Make it the
    /// active one with `cloud_active_provider` in the settings, without another sign-in
    pub has_connection: bool,
    pub account_email: Option<String>,
    pub supports_primary_storage: bool,
    pub supports_direct_transfer: bool,
}
