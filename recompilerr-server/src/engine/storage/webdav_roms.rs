use std::path::Path;
use std::sync::Arc;

use crate::data::model::cloud_config::CloudConfig;
use crate::data::model::cloud_provider_id::CloudProviderId;
use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::trash_use::TrashUse;
use crate::engine::cloud::cloud_path::format_cloud_uri;
use crate::engine::cloud::cloud_storage_registry::CloudStorageRegistry;
use crate::engine::cloud::webdav::remote_entry::RemoteEntry;
use crate::engine::cloud::webdav::storage_path::StoragePath;
use crate::engine::cloud::webdav::webdav_storage::{CopyResult, WebdavStorage};
use crate::engine::storage::cloud_deletions::CloudDeletions;

/// Stores the ROMs of new games in the connected WebDAV storage. Each file is in `CloudDeletions`
/// before it exists, and until `CloudDeletions::keep_rom` it is one to delete: so a failure or a
/// restart never leave a file without a game.
pub struct WebdavRoms {
    storage: WebdavStorage,
    deletions: Arc<CloudDeletions>,
    cloud: CloudConfig,
}

/// The file that a ROM will have in the storage.
#[derive(Debug, Clone)]
pub struct NewRom {
    target: StoragePath,
    /// Its ID in the provider
    pub file_id: String,
    pub uri: String,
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

    /// A file that does not exist yet. Its name is only for people.
    pub fn new_rom(&self, game_id: &str, file_name: &str) -> NewRom {
        let target = self.storage.root().new_rom(game_id, file_name);
        let file_id = self.storage.reference(&target);
        let uri = format_cloud_uri(CloudProviderId::Webdav, &file_id);
        NewRom { target, file_id, uri }
    }

    /// Uploads a local ZIP as it is.
    pub async fn upload(&self, zip: &Path, rom: &NewRom) -> Result<(), CodedError> {
        self.deletions.expect(&rom.uri).await?;
        if let Err(error) = self.storage.publish(zip, &rom.target).await {
            self.delete(rom).await;
            return Err(error);
        }
        Ok(())
    }

    /// Copies a ZIP of the account as it is, without downloading it. See `WebdavStorage::publish_copy`.
    pub async fn copy(&self, source: &RemoteEntry, rom: &NewRom) -> Result<CopyResult, CodedError> {
        self.deletions.expect(&rom.uri).await?;
        let result = self.storage.publish_copy(source, &rom.target).await;
        match &result {
            Ok(CopyResult::Stored(_)) => {}
            // The server can go on with the copy, and says until its end that the file does not exist
            Err(error) if error.code == ErrorCode::CloudUnreachable => {
                self.deletions.delete_unfinished(&rom.uri, &self.cloud).await;
            }
            _ => self.delete(rom).await,
        }
        result
    }

    /// Deletes a file that has no game, or what there is of it.
    pub async fn delete(&self, rom: &NewRom) {
        self.deletions.delete(&rom.uri, TrashUse::Skip, &self.cloud).await;
    }
}
