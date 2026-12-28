use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use async_trait::async_trait;
use bytes::Bytes;
use futures::stream;
use recompilerr_server::data::model::cloud_file_entry::CloudFileEntry;
use recompilerr_server::data::model::cloud_provider_id::CloudProviderId;
use recompilerr_server::data::model::coded_error::CodedError;
use recompilerr_server::data::model::error_code::ErrorCode;
use recompilerr_server::data::model::trash_use::TrashUse;
use recompilerr_server::engine::cloud::cloud_oauth_provider::{
    BrokerOAuthTokens, BrokerPickerConfig, CloudOAuthProvider, OAuthTokens,
};
use recompilerr_server::engine::cloud::cloud_storage_provider::{
    CloudAccountInfo, CloudCredentials, CloudDownloadStream, CloudFilePart,
    CloudStorageProvider, CloudUploadedFile,
};
use recompilerr_server::util::secret::Secret;
use tokio::sync::Semaphore;

#[allow(dead_code)]
#[derive(Clone)]
pub struct StoredFakeFile {
    pub id: String,
    pub name: String,
    pub folder_id: String,
    pub bytes: Vec<u8>,
}

pub struct FakeCloudStorageProvider {
    pub files: Mutex<HashMap<String, StoredFakeFile>>,
    pub next_id: Mutex<u64>,
    uploads_fail: AtomicBool,
    /// Each deletion waits for one permit.
    pub deletes: Semaphore,
    deletes_fail: AtomicBool,
    delete_requests: Mutex<Vec<String>>,
    /// Downloads do not end while a test holds this.
    pub downloading: tokio::sync::Mutex<()>,
    without_oauth: bool,
}

#[allow(dead_code)]
impl FakeCloudStorageProvider {
    pub fn new() -> Self {
        Self {
            files: Mutex::new(HashMap::new()),
            next_id: Mutex::new(1),
            uploads_fail: AtomicBool::new(false),
            deletes: Semaphore::new(Semaphore::MAX_PERMITS),
            deletes_fail: AtomicBool::new(false),
            delete_requests: Mutex::default(),
            downloading: Default::default(),
            without_oauth: false,
        }
    }

    /// A provider that signs in with a user and a password, for example.
    pub fn without_oauth() -> Self {
        Self { without_oauth: true, ..Self::new() }
    }

    pub fn fail_uploads(&self, fail: bool) {
        self.uploads_fail.store(fail, Ordering::SeqCst);
    }

    pub fn fail_deletes(&self, fail: bool) {
        self.deletes_fail.store(fail, Ordering::SeqCst);
    }

    /// The files of the deletions since the last call, also of those that failed.
    pub fn take_delete_requests(&self) -> Vec<String> {
        std::mem::take(&mut self.delete_requests.lock().unwrap())
    }

    pub fn seed_file(&self, id: &str, name: &str, folder_id: &str, bytes: Vec<u8>) {
        self.files.lock().unwrap().insert(
            id.to_string(),
            StoredFakeFile {
                id: id.to_string(),
                name: name.to_string(),
                folder_id: folder_id.to_string(),
                bytes,
            },
        );
    }

    /// Files that the server uploaded, without the seeded ones.
    pub fn uploaded_count(&self) -> usize {
        self.files.lock().unwrap().keys().filter(|id| id.starts_with("gd-")).count()
    }

    pub fn get_bytes(&self, id: &str) -> Option<Vec<u8>> {
        self.files.lock().unwrap().get(id).map(|f| f.bytes.clone())
    }
}

#[async_trait]
impl CloudOAuthProvider for FakeCloudStorageProvider {
    fn build_oauth_url(
        &self,
        client_id: &str,
        redirect_uri: &str,
        state: &str,
    ) -> Result<String, String> {
        Ok(format!(
            "https://accounts.google.com/o/oauth2/v2/auth?client_id={}&redirect_uri={}&state={}",
            client_id, redirect_uri, state
        ))
    }

    async fn exchange_auth_code(
        &self,
        _client_id: &str,
        _client_secret: &str,
        code: &str,
        _redirect_uri: &str,
    ) -> Result<OAuthTokens, String> {
        if code.trim().is_empty() {
            return Err("empty auth code".to_string());
        }
        Ok(OAuthTokens {
            access_token: Secret::new("fake-access-token"),
            refresh_token: Some(Secret::new("fake-refresh-token-123")),
            expires_in_secs: 3600,
        })
    }

    fn build_broker_oauth_url(
        &self,
        broker_url: &str,
        state: &str,
        return_url: Option<&str>,
        handoff_mode: &str,
    ) -> Result<String, String> {
        let mut url = format!(
            "{}/google/start?state={}&mode={}",
            broker_url.trim_end_matches('/'),
            state,
            handoff_mode
        );
        if let Some(ru) = return_url {
            url.push_str(&format!("&return_url={}", ru));
        }
        Ok(url)
    }

    async fn redeem_broker_handoff(
        &self,
        _broker_url: &str,
        handoff_token: &str,
    ) -> Result<BrokerOAuthTokens, String> {
        let trimmed = handoff_token.trim();
        let state = trimmed
            .strip_prefix("rcb1.fake.")
            .ok_or_else(|| "invalid fake handoff token".to_string())?;
        Ok(BrokerOAuthTokens {
            access_token: Secret::new("fake-broker-access-token"),
            refresh_token: Secret::new("fake-broker-refresh-token"),
            expires_in_secs: 3600,
            state: state.to_string(),
        })
    }

    async fn get_picker_access_token(&self, _creds: &CloudCredentials) -> Result<OAuthTokens, String> {
        Ok(OAuthTokens {
            access_token: Secret::new("fake-picker-access-token"),
            refresh_token: None,
            expires_in_secs: 3500,
        })
    }

    async fn fetch_broker_picker_config(
        &self,
        _broker_url: &str,
    ) -> Result<BrokerPickerConfig, String> {
        Ok(BrokerPickerConfig {
            client_id: Some("fake-broker-client.apps.googleusercontent.com".to_string()),
            app_id: Some("123456789012".to_string()),
            api_key: Some("AIzaFakeBrokerPickerKey".to_string()),
        })
    }
}

fn fake_error(message: impl Into<String>) -> CodedError {
    CodedError::new(ErrorCode::CloudProviderError, message)
}

#[async_trait]
impl CloudStorageProvider for FakeCloudStorageProvider {
    fn id(&self) -> CloudProviderId {
        CloudProviderId::GoogleDrive
    }

    fn name(&self) -> &'static str {
        "Google Drive"
    }

    fn short_name(&self) -> &'static str {
        "Drive"
    }

    fn enabled(&self) -> bool {
        true
    }

    fn future(&self) -> bool {
        false
    }

    fn oauth(&self) -> Option<&dyn CloudOAuthProvider> {
        (!self.without_oauth).then_some(self as &dyn CloudOAuthProvider)
    }

    async fn test_connection(&self, _creds: &CloudCredentials) -> Result<CloudAccountInfo, CodedError> {
        Ok(CloudAccountInfo {
            email: "gamer@example.com".to_string(),
            display_name: Some("Gamer Drive".to_string()),
            storage_used_bytes: Some(5 * 1024 * 1024 * 1024),
            storage_limit_bytes: Some(100 * 1024 * 1024 * 1024),
        })
    }

    async fn list_files(
        &self,
        _creds: &CloudCredentials,
        _folder_id: Option<&str>,
        query: Option<&str>,
    ) -> Result<Vec<CloudFileEntry>, CodedError> {
        let q = query.unwrap_or("").to_ascii_lowercase();
        let files = self.files.lock().unwrap();
        Ok(files
            .values()
            .filter(|f| q.is_empty() || f.name.to_ascii_lowercase().contains(&q))
            .map(|f| CloudFileEntry {
                id: f.id.clone(),
                name: f.name.clone(),
                is_folder: false,
                size_bytes: f.bytes.len() as u64,
                mime_type: "application/zip".to_string(),
                modified_at: None,
            })
            .collect())
    }

    async fn ensure_folder_path(
        &self,
        _creds: &CloudCredentials,
        folder_path: &str,
    ) -> Result<String, CodedError> {
        Ok(format!("folder:{}", folder_path))
    }

    async fn upload_file_streaming(
        &self,
        _creds: &CloudCredentials,
        local_path: &Path,
        file_name: &str,
        folder_id: &str,
    ) -> Result<CloudUploadedFile, CodedError> {
        if self.uploads_fail.load(Ordering::SeqCst) {
            return Err(fake_error("the fake cloud is not available"));
        }
        let bytes = std::fs::read(local_path).map_err(|e| fake_error(e.to_string()))?;
        let mut next = self.next_id.lock().unwrap();
        let id = format!("gd-file-{}", *next);
        *next += 1;
        let len = bytes.len() as u64;
        self.files.lock().unwrap().insert(
            id.clone(),
            StoredFakeFile {
                id: id.clone(),
                name: file_name.to_string(),
                folder_id: folder_id.to_string(),
                bytes,
            },
        );
        Ok(CloudUploadedFile {
            file_id: id.clone(),
            file_name: file_name.to_string(),
            size_bytes: len,
            web_view_link: Some(format!("https://drive.google.com/file/d/{}/view", id)),
        })
    }

    async fn download_file_to_path(
        &self,
        _creds: &CloudCredentials,
        file_id: &str,
        dest_path: &Path,
    ) -> Result<u64, CodedError> {
        let bytes = self
            .files
            .lock()
            .unwrap()
            .get(file_id)
            .map(|f| f.bytes.clone())
            .ok_or_else(|| fake_error(format!("fake cloud file '{}' not found", file_id)))?;
        if let Some(parent) = dest_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| fake_error(e.to_string()))?;
        }
        std::fs::write(dest_path, &bytes).map_err(|e| fake_error(e.to_string()))?;
        let _turn = self.downloading.lock().await;
        Ok(bytes.len() as u64)
    }

    /// Always the whole file, as a storage that cannot tell which content it has.
    async fn open_download_stream(
        &self,
        _creds: &CloudCredentials,
        file_id: &str,
        _part: Option<&CloudFilePart>,
    ) -> Result<CloudDownloadStream, CodedError> {
        let bytes = self
            .files
            .lock()
            .unwrap()
            .get(file_id)
            .map(|f| f.bytes.clone())
            .ok_or_else(|| fake_error(format!("fake cloud file '{}' not found", file_id)))?;
        let len = bytes.len() as u64;
        let s = stream::once(async move { Ok::<Bytes, std::io::Error>(Bytes::from(bytes)) });
        Ok(CloudDownloadStream {
            stream: Box::new(Box::pin(s)),
            content_length: Some(len),
            is_part: false,
        })
    }

    async fn copy_file(
        &self,
        _creds: &CloudCredentials,
        source_file_id: &str,
        new_name: &str,
        dest_folder_id: &str,
    ) -> Result<CloudUploadedFile, CodedError> {
        let src_bytes = self
            .files
            .lock()
            .unwrap()
            .get(source_file_id)
            .map(|f| f.bytes.clone())
            .ok_or_else(|| fake_error(format!("source cloud file '{}' not found", source_file_id)))?;
        let mut next = self.next_id.lock().unwrap();
        let id = format!("gd-copy-{}", *next);
        *next += 1;
        let len = src_bytes.len() as u64;
        self.files.lock().unwrap().insert(
            id.clone(),
            StoredFakeFile {
                id: id.clone(),
                name: new_name.to_string(),
                folder_id: dest_folder_id.to_string(),
                bytes: src_bytes,
            },
        );
        Ok(CloudUploadedFile {
            file_id: id.clone(),
            file_name: new_name.to_string(),
            size_bytes: len,
            web_view_link: Some(format!("https://drive.google.com/file/d/{}/view", id)),
        })
    }

    async fn delete_file(
        &self,
        _creds: &CloudCredentials,
        file_id: &str,
        _trash: TrashUse,
    ) -> Result<(), CodedError> {
        self.deletes.acquire().await.unwrap().forget();
        self.delete_requests.lock().unwrap().push(file_id.to_string());
        if self.deletes_fail.load(Ordering::SeqCst) {
            return Err(fake_error("the cloud does not answer".to_string()));
        }
        self.files.lock().unwrap().remove(file_id);
        Ok(())
    }
}
