use std::path::Path;
use std::sync::Arc;

use uuid::Uuid;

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

/// Stores new ROMs, builds and exports in the connected WebDAV storage. Each file is in `CloudDeletions`
/// before it exists, and until `CloudDeletions::keep` or `release` it is one to delete: so a failure or
/// a restart never leave a file that nobody uses.
pub struct WebdavFiles {
    storage: WebdavStorage,
    deletions: Arc<CloudDeletions>,
    cloud: CloudConfig,
}

/// The file that a ROM, a build or an export will have in the storage.
#[derive(Debug, Clone)]
pub struct NewFile {
    target: StoragePath,
    /// Its ID in the provider
    pub file_id: String,
    pub uri: String,
}

impl WebdavFiles {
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

    /// The file of a ROM that does not exist yet. Its name is only for people.
    pub fn new_rom(&self, game_id: &str, file_name: &str) -> NewFile {
        self.new_file(self.storage.root().new_rom(game_id, file_name))
    }

    /// The file of a build that does not exist yet. `build_id` must be a new one.
    pub fn new_build(&self, game_id: &str, build_id: &str, file_name: &str) -> NewFile {
        self.new_file(self.storage.root().build(game_id, build_id, file_name))
    }

    /// The file of an export that does not exist yet, in a folder that nobody has used.
    pub fn new_export(&self, file_name: &str) -> NewFile {
        self.new_file(self.storage.root().export(&Uuid::new_v4().to_string(), file_name))
    }

    fn new_file(&self, target: StoragePath) -> NewFile {
        let file_id = self.storage.reference(&target);
        let uri = format_cloud_uri(CloudProviderId::Webdav, &file_id);
        NewFile { target, file_id, uri }
    }

    /// Uploads a local ZIP as it is.
    pub async fn upload(&self, zip: &Path, file: &NewFile) -> Result<(), CodedError> {
        self.deletions.expect(&file.uri).await?;
        if let Err(error) = self.storage.publish(zip, &file.target).await {
            self.delete(file).await;
            return Err(error);
        }
        Ok(())
    }

    /// Copies a ZIP of the account as it is, without downloading it. See `WebdavStorage::publish_copy`.
    pub async fn copy(&self, source: &RemoteEntry, file: &NewFile) -> Result<CopyResult, CodedError> {
        self.deletions.expect(&file.uri).await?;
        let result = self.storage.publish_copy(source, &file.target).await;
        match &result {
            Ok(CopyResult::Stored(_)) => {}
            // The server can go on with the copy, and says until its end that the file does not exist
            Err(error) if error.code == ErrorCode::CloudUnreachable => {
                self.deletions.delete_unfinished(&file.uri, &self.cloud).await;
            }
            _ => self.delete(file).await,
        }
        result
    }

    /// Deletes a file that no game or build has, or what there is of it.
    pub async fn delete(&self, file: &NewFile) {
        self.deletions.delete(&file.uri, TrashUse::Skip, &self.cloud).await;
    }
}
