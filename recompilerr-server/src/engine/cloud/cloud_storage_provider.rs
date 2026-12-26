use std::path::Path;

use async_trait::async_trait;
use bytes::Bytes;
use futures::Stream;

use crate::data::model::cloud_file_entry::CloudFileEntry;
use crate::data::model::cloud_oauth_mode::CloudOAuthMode;
use crate::data::model::cloud_provider_id::CloudProviderId;

#[derive(Debug, Clone)]
pub struct CloudCredentials {
    pub oauth_mode: CloudOAuthMode,
    pub client_id: String,
    pub client_secret: String,
    pub broker_url: Option<String>,
    pub refresh_token: String,
}

#[derive(Debug, Clone)]
pub struct OAuthTokens {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_in_secs: u64,
}

#[derive(Debug, Clone)]
pub struct BrokerOAuthTokens {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in_secs: u64,
    pub state: String,
}

#[derive(Debug, Clone, Default)]
pub struct BrokerPickerConfig {
    pub client_id: Option<String>,
    pub app_id: Option<String>,
    pub api_key: Option<String>,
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

#[async_trait]
pub trait CloudStorageProvider: Send + Sync {
    fn id(&self) -> CloudProviderId;
    fn name(&self) -> &'static str;
    fn short_name(&self) -> &'static str;
    fn enabled(&self) -> bool;
    fn future(&self) -> bool;

    fn build_oauth_url(
        &self,
        client_id: &str,
        redirect_uri: &str,
        state: &str,
    ) -> Result<String, String>;

    async fn exchange_auth_code(
        &self,
        client_id: &str,
        client_secret: &str,
        code: &str,
        redirect_uri: &str,
    ) -> Result<OAuthTokens, String>;

    fn build_broker_oauth_url(
        &self,
        _broker_url: &str,
        _state: &str,
        _return_url: Option<&str>,
        _handoff_mode: &str,
    ) -> Result<String, String> {
        Err(format!("{} does not support one-click broker OAuth.", self.name()))
    }

    async fn redeem_broker_handoff(
        &self,
        _broker_url: &str,
        _handoff_token: &str,
    ) -> Result<BrokerOAuthTokens, String> {
        Err(format!("{} does not support one-click broker OAuth.", self.name()))
    }

    async fn get_picker_access_token(&self, _creds: &CloudCredentials) -> Result<OAuthTokens, String> {
        Err(format!("{} does not support interactive cloud file picker.", self.name()))
    }

    async fn fetch_broker_picker_config(
        &self,
        _broker_url: &str,
    ) -> Result<BrokerPickerConfig, String> {
        Err(format!("{} does not expose broker picker configuration.", self.name()))
    }

    async fn test_connection(&self, creds: &CloudCredentials) -> Result<CloudAccountInfo, String>;

    async fn list_files(
        &self,
        creds: &CloudCredentials,
        folder_id: Option<&str>,
        query: Option<&str>,
    ) -> Result<Vec<CloudFileEntry>, String>;

    async fn ensure_folder_path(
        &self,
        creds: &CloudCredentials,
        folder_path: &str,
    ) -> Result<String, String>;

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
