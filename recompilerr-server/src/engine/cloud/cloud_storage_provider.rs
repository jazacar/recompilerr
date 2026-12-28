use std::ops::Range;
use std::path::Path;

use async_trait::async_trait;
use bytes::Bytes;
use futures::Stream;

use crate::data::model::cloud_file_entry::CloudFileEntry;
use crate::data::model::cloud_provider_id::CloudProviderId;
use crate::data::model::coded_error::CodedError;
use crate::data::model::trash_use::TrashUse;
use crate::engine::cloud::cloud_oauth_provider::CloudOAuthProvider;
use crate::engine::cloud::google_drive_credentials::GoogleDriveCredentials;
use crate::engine::cloud::webdav::webdav_connection::WebdavConnection;
use crate::engine::cloud::webdav::webdav_provider::WebdavProvider;

/// What a provider needs to sign in, with one variant for each provider that can be connected.
/// `CloudStorageRegistry::credentials_for` creates them from the settings.
#[derive(Debug, Clone)]
pub enum CloudCredentials {
    GoogleDrive(GoogleDriveCredentials),
    Webdav(WebdavConnection),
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
    /// Of what is sent, which can be only a part
    pub content_length: Option<u64>,
    pub is_part: bool,
}

/// Which content a file has now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudFileVersion {
    pub size_bytes: u64,
    /// Another content of the file always has another one
    pub tag: String,
}

/// Some bytes of a file, which must still have this content.
#[derive(Debug, Clone)]
pub struct CloudFilePart {
    pub bytes: Range<u64>,
    pub version: CloudFileVersion,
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

    /// `None` for every other provider. WebDAV connects with an address, a user and a password.
    fn webdav(&self) -> Option<&WebdavProvider> {
        None
    }

    async fn test_connection(&self, creds: &CloudCredentials) -> Result<CloudAccountInfo, CodedError>;

    async fn list_files(
        &self,
        creds: &CloudCredentials,
        folder_id: Option<&str>,
        query: Option<&str>,
    ) -> Result<Vec<CloudFileEntry>, CodedError>;

    /// Creates the folders of a path that do not exist. Returns how the provider finds the last one:
    /// an ID or the path itself.
    async fn ensure_folder_path(
        &self,
        creds: &CloudCredentials,
        folder_path: &str,
    ) -> Result<String, CodedError>;

    /// Publishes a local file as `file_name` in a folder of `ensure_folder_path`. An upload that fails
    /// must not leave a partial file with that name. See `CloudFolder::publish`.
    async fn upload_file_streaming(
        &self,
        creds: &CloudCredentials,
        local_path: &Path,
        file_name: &str,
        folder_id: &str,
    ) -> Result<CloudUploadedFile, CodedError>;

    async fn download_file_to_path(
        &self,
        creds: &CloudCredentials,
        file_id: &str,
        dest_path: &Path,
    ) -> Result<u64, CodedError>;

    /// Without downloading the file. `None` if the storage cannot tell it for sure: then the file is
    /// only sent whole.
    async fn file_version(
        &self,
        _creds: &CloudCredentials,
        _file_id: &str,
    ) -> Result<Option<CloudFileVersion>, CodedError> {
        Ok(None)
    }

    /// A storage that does not send only `part` gives the whole file, with `is_part` false. It is an
    /// error if the file has another content than the one of `part`.
    async fn open_download_stream(
        &self,
        creds: &CloudCredentials,
        file_id: &str,
        part: Option<&CloudFilePart>,
    ) -> Result<CloudDownloadStream, CodedError>;

    async fn copy_file(
        &self,
        creds: &CloudCredentials,
        source_file_id: &str,
        new_name: &str,
        dest_folder_id: &str,
    ) -> Result<CloudUploadedFile, CodedError>;

    /// Only for `CloudDeletions`, which looks first whether something uses the file. It is not an error
    /// if the file does not exist.
    async fn delete_file(
        &self,
        creds: &CloudCredentials,
        file_id: &str,
        trash: TrashUse,
    ) -> Result<(), CodedError>;
}
