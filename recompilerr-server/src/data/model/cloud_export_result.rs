use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::cloud_provider_id::CloudProviderId;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CloudExportResult {
    pub provider_id: CloudProviderId,
    /// In WebDAV, `<storage-id>/downloads/<export>/<name>`: the file is in the folder of Recompilerr
    pub file_id: String,
    pub file_name: String,
    /// Only in Google Drive
    pub web_view_link: Option<String>,
    pub size_bytes: u64,
    /// Whether the file has the ZIP password. Always in Google Drive
    pub encrypted_aes256: bool,
}
