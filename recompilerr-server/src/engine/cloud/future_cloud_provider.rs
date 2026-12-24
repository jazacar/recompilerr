use std::path::Path;

use async_trait::async_trait;

use crate::data::model::cloud_file_entry::CloudFileEntry;
use crate::data::model::cloud_provider_id::CloudProviderId;
use crate::engine::cloud::cloud_storage_provider::{
    CloudAccountInfo, CloudCredentials, CloudDownloadStream, CloudStorageProvider,
    CloudUploadedFile, OAuthTokens,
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

    fn not_available(&self) -> String {
        format!(
            "{} todavía no está habilitado (próximamente disponible en el mismo formato modular).",
            self.name
        )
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

    fn build_oauth_url(&self, _cid: &str, _ruri: &str, _state: &str) -> Result<String, String> {
        Err(self.not_available())
    }

    async fn exchange_auth_code(
        &self,
        _cid: &str,
        _secret: &str,
        _code: &str,
        _ruri: &str,
    ) -> Result<OAuthTokens, String> {
        Err(self.not_available())
    }

    async fn test_connection(&self, _creds: &CloudCredentials) -> Result<CloudAccountInfo, String> {
        Err(self.not_available())
    }

    async fn list_files(
        &self,
        _creds: &CloudCredentials,
        _folder_id: Option<&str>,
        _query: Option<&str>,
    ) -> Result<Vec<CloudFileEntry>, String> {
        Err(self.not_available())
    }

    async fn ensure_folder_path(
        &self,
        _creds: &CloudCredentials,
        _folder_path: &str,
    ) -> Result<String, String> {
        Err(self.not_available())
    }

    async fn upload_file_streaming(
        &self,
        _creds: &CloudCredentials,
        _local_path: &Path,
        _file_name: &str,
        _folder_id: &str,
    ) -> Result<CloudUploadedFile, String> {
        Err(self.not_available())
    }

    async fn download_file_to_path(
        &self,
        _creds: &CloudCredentials,
        _file_id: &str,
        _dest_path: &Path,
    ) -> Result<u64, String> {
        Err(self.not_available())
    }

    async fn open_download_stream(
        &self,
        _creds: &CloudCredentials,
        _file_id: &str,
    ) -> Result<CloudDownloadStream, String> {
        Err(self.not_available())
    }

    async fn copy_file(
        &self,
        _creds: &CloudCredentials,
        _source_file_id: &str,
        _new_name: &str,
        _dest_folder_id: &str,
    ) -> Result<CloudUploadedFile, String> {
        Err(self.not_available())
    }

    async fn delete_file(&self, _creds: &CloudCredentials, _file_id: &str) -> Result<(), String> {
        Err(self.not_available())
    }
}
