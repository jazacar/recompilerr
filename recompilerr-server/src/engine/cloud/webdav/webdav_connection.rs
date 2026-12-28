use uuid::Uuid;

use crate::data::model::cloud_config::CloudConfig;
use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;
use crate::engine::cloud::webdav::account_path::AccountPath;
use crate::engine::cloud::webdav::storage_path::StorageRoot;
use crate::engine::cloud::webdav::webdav_credentials::WebdavCredentials;

/// A connected WebDAV storage.
#[derive(Debug, Clone)]
pub struct WebdavConnection {
    pub credentials: WebdavCredentials,
    pub root: StorageRoot,
    pub storage_id: Uuid,
}

impl WebdavConnection {
    pub fn from_config(cloud: &CloudConfig) -> Result<Self, CodedError> {
        let connected = cloud.webdav.as_ref().and_then(|webdav| Some((webdav, webdav.password.clone()?)));
        let (webdav, password) = connected.ok_or_else(|| {
            CodedError::new(
                ErrorCode::CloudNotConnected,
                "WebDAV is not connected. Connect it with its address, user and password.",
            )
        })?;
        let certificate = webdav.ca_certificate.clone();
        Ok(Self {
            credentials: WebdavCredentials::new(&webdav.url, &webdav.username, password, certificate)?,
            root: StorageRoot::new(AccountPath::parse(&webdav.root_folder)?),
            storage_id: webdav.storage_id,
        })
    }
}
