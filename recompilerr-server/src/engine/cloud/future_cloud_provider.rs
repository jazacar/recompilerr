use std::path::Path;

use async_trait::async_trait;

use crate::data::model::cloud_file_entry::CloudFileEntry;
use crate::data::model::cloud_provider_id::CloudProviderId;
use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::trash_use::TrashUse;
use crate::engine::cloud::cloud_storage_provider::{
    CloudAccountInfo, CloudCredentials, CloudDownloadStream, CloudFilePart,
    CloudStorageProvider, CloudUploadedFile,
};

pub struct FutureCloudProvider {
    id: CloudProviderId,
    name: &'static str,
    short_name: &'static str,
}

impl FutureCloudProvider {
    pub fn dropbox() -> Self {
        Self {
            id: CloudProviderId::Dropbox,
            name: "Dropbox",
            short_name: "Dropbox",
        }
    }

    pub fn onedrive() -> Self {
        Self {
            id: CloudProviderId::Onedrive,
            name: "OneDrive",
            short_name: "OneDrive",
        }
    }

    pub fn webdav() -> Self {
        Self {
            id: CloudProviderId::Webdav,
            name: "WebDAV",
            short_name: "WebDAV",
        }
    }

    fn not_available(&self) -> CodedError {
        CodedError::new(
            ErrorCode::CloudProviderNotEnabled,
            format!(
                "{} is not enabled yet (coming soon as another modular provider).",
                self.name
            ),
        )
        .with("provider", self.name)
    }
}

#[async_trait]
impl CloudStorageProvider for FutureCloudProvider {
    fn id(&self) -> CloudProviderId {
        self.id
    }

    fn name(&self) -> &'static str {
        self.name
    }

    fn short_name(&self) -> &'static str {
        self.short_name
    }

    fn enabled(&self) -> bool {
        false
    }

    fn future(&self) -> bool {
        true
    }

    async fn test_connection(&self, _creds: &CloudCredentials) -> Result<CloudAccountInfo, CodedError> {
        Err(self.not_available())
    }

    async fn list_files(
        &self,
        _creds: &CloudCredentials,
        _folder_id: Option<&str>,
        _query: Option<&str>,
    ) -> Result<Vec<CloudFileEntry>, CodedError> {
        Err(self.not_available())
    }

    async fn ensure_folder_path(
        &self,
        _creds: &CloudCredentials,
        _folder_path: &str,
    ) -> Result<String, CodedError> {
        Err(self.not_available())
    }

    async fn upload_file_streaming(
        &self,
        _creds: &CloudCredentials,
        _local_path: &Path,
        _file_name: &str,
        _folder_id: &str,
    ) -> Result<CloudUploadedFile, CodedError> {
        Err(self.not_available())
    }

    async fn download_file_to_path(
        &self,
        _creds: &CloudCredentials,
        _file_id: &str,
        _dest_path: &Path,
    ) -> Result<u64, CodedError> {
        Err(self.not_available())
    }

    async fn open_download_stream(
        &self,
        _creds: &CloudCredentials,
        _file_id: &str,
        _part: Option<&CloudFilePart>,
    ) -> Result<CloudDownloadStream, CodedError> {
        Err(self.not_available())
    }

    async fn copy_file(
        &self,
        _creds: &CloudCredentials,
        _source_file_id: &str,
        _new_name: &str,
        _dest_folder_id: &str,
    ) -> Result<CloudUploadedFile, CodedError> {
        Err(self.not_available())
    }

    async fn delete_file(
        &self,
        _creds: &CloudCredentials,
        _file_id: &str,
        _trash: TrashUse,
    ) -> Result<(), CodedError> {
        Err(self.not_available())
    }
}
