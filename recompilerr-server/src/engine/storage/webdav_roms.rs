use std::path::Path;
use std::sync::Arc;

use crate::data::model::cloud_config::CloudConfig;
use crate::data::model::cloud_provider_id::CloudProviderId;
use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::trash_use::TrashUse;
use crate::engine::cloud::cloud_path::format_cloud_uri;
use crate::engine::cloud::cloud_storage_registry::CloudStorageRegistry;
use crate::engine::cloud::webdav::webdav_storage::WebdavStorage;
use crate::engine::storage::cloud_deletions::CloudDeletions;

/// Stores the ROMs of new games in the connected WebDAV storage. Each file is in `CloudDeletions`
/// before it exists, and until `CloudDeletions::keep_rom` it is one to delete: so a failure or a
/// restart never leave a file without a game.
pub struct WebdavRoms {
    storage: WebdavStorage,
    deletions: Arc<CloudDeletions>,
    cloud: CloudConfig,
}

impl WebdavRoms {
    /// It makes no request. It is an error if new files need a ZIP password that is not there.
    pub fn new(
        registry: &CloudStorageRegistry,
        deletions: &Arc<CloudDeletions>,
        cloud: &CloudConfig,
    ) -> Result<Self, CodedError> {
        if cloud.encrypts_files() && cloud.zip_password().is_none() {
            return Err(CodedError::new(
                ErrorCode::CloudZipPasswordMissing,
                "The files of WebDAV are encrypted, but the ZIP password (AES-256) is missing in Settings → Storage.",
            ));
        }
        Ok(Self {
            storage: registry.webdav_storage(cloud)?,
            deletions: Arc::clone(deletions),
            cloud: cloud.clone(),
        })
    }

    pub fn storage(&self) -> &WebdavStorage {
        &self.storage
    }

    /// Uploads a local ZIP as it is, and returns its ID in the provider.
    pub async fn upload(&self, zip: &Path, game_id: &str, file_name: &str) -> Result<String, CodedError> {
        let target = self.storage.root().new_rom(game_id, file_name);
        let file_id = self.storage.reference(&target);
        let uri = format_cloud_uri(CloudProviderId::Webdav, &file_id);
        self.deletions.expect(&uri).await?;
        if let Err(error) = self.storage.publish(zip, &target).await {
            self.deletions.delete(&uri, TrashUse::Skip, &self.cloud).await;
            return Err(error);
        }
        Ok(file_id)
    }
}
