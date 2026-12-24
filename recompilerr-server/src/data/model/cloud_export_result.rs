use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::cloud_provider_id::CloudProviderId;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CloudExportResult {
    pub provider_id: CloudProviderId,
    pub file_id: String,
    pub file_name: String,
    pub web_view_link: Option<String>,
    pub size_bytes: u64,
    pub encrypted_aes256: bool,
}
