use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

use super::webdav_config::WebdavConfig;

/// The WebDAV storage of the settings, for administrators.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct WebdavInfo {
    pub url: String,
    pub username: String,
    pub root_folder: String,
    #[schema(value_type = String)]
    pub storage_id: Uuid,
    /// False after it is disconnected. The rest stays, to connect it again with only the password
    pub connected: bool,
    pub has_ca_certificate: bool,
    /// The address has no encryption: show a warning, because the password can be read in the network
    pub insecure_http: bool,
    /// Whether new files are stored with the ZIP password. `cloud_encrypt_files` of the settings
    /// changes it
    pub encrypt_files: bool,
}

impl From<&WebdavConfig> for WebdavInfo {
    fn from(config: &WebdavConfig) -> Self {
        Self {
            url: config.url.clone(),
            username: config.username.clone(),
            root_folder: config.root_folder.clone(),
            storage_id: config.storage_id,
            connected: config.password.is_some(),
            has_ca_certificate: config.ca_certificate.is_some(),
            insecure_http: config.is_insecure_http(),
            encrypt_files: config.encrypt_files,
        }
    }
}
