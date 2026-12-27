use std::path::Path;

use async_trait::async_trait;
use bytes::Bytes;
use futures::Stream;

use crate::data::model::cloud_file_entry::CloudFileEntry;
use crate::data::model::cloud_provider_id::CloudProviderId;
use crate::engine::cloud::cloud_oauth_provider::CloudOAuthProvider;
use crate::engine::cloud::google_drive_credentials::GoogleDriveCredentials;

/// What a provider needs to sign in, with one variant for each provider that can be connected.
/// `CloudStorageRegistry::credentials_for` creates them from the settings.
#[derive(Debug, Clone)]
pub enum CloudCredentials {
    GoogleDrive(GoogleDriveCredentials),
}

#[derive(Debug, Clone)]
pub struct CloudAccountInfo {
    pub email: String,
    pub display_name: Option<String>,
    pub storage_used_bytes: Option<u64>,
    pub storage_limit_bytes: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct CloudUploadedFile {
    /// How the provider finds the file again: an ID or a path. It is the end of its `cloud://` URI.
    pub file_id: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub web_view_link: Option<String>,
}

pub type CloudByteStream =
    Box<dyn Stream<Item = Result<Bytes, std::io::Error>> + Send + Unpin + 'static>;

pub struct CloudDownloadStream {
    pub stream: CloudByteStream,
    pub content_length: Option<u64>,
}

/// Files of a storage provider. It says nothing about how the user signs in: see `oauth`.
#[async_trait]
pub trait CloudStorageProvider: Send + Sync {
    fn id(&self) -> CloudProviderId;
    fn name(&self) -> &'static str;
    fn short_name(&self) -> &'static str;
    fn enabled(&self) -> bool;
    fn future(&self) -> bool;

    /// `None` if the provider does not sign in with OAuth.
    fn oauth(&self) -> Option<&dyn CloudOAuthProvider> {
        None
    }

    async fn test_connection(&self, creds: &CloudCredentials) -> Result<CloudAccountInfo, String>;

    async fn list_files(
        &self,
        creds: &CloudCredentials,
        folder_id: Option<&str>,
        query: Option<&str>,
    ) -> Result<Vec<CloudFileEntry>, String>;

    /// Creates the folders of a path that do not exist. Returns how the provider finds the last one:
    /// an ID or the path itself.
    async fn ensure_folder_path(
        &self,
        creds: &CloudCredentials,
        folder_path: &str,
    ) -> Result<String, String>;

    /// Publishes a local file as `file_name` in a folder of `ensure_folder_path`. An upload that fails
    /// must not leave a partial file with that name. See `CloudFolder::publish`.
    async fn upload_file_streaming(
        &self,
        creds: &CloudCredentials,
        local_path: &Path,
        file_name: &str,
        folder_id: &str,
    ) -> Result<CloudUploadedFile, String>;

    async fn download_file_to_path(
        &self,
        creds: &CloudCredentials,
        file_id: &str,
        dest_path: &Path,
    ) -> Result<u64, String>;

    async fn open_download_stream(
        &self,
        creds: &CloudCredentials,
        file_id: &str,
    ) -> Result<CloudDownloadStream, String>;

    async fn copy_file(
        &self,
        creds: &CloudCredentials,
        source_file_id: &str,
        new_name: &str,
        dest_folder_id: &str,
    ) -> Result<CloudUploadedFile, String>;

    async fn delete_file(&self, creds: &CloudCredentials, file_id: &str) -> Result<(), String>;
}
