use std::path::Path;

use async_trait::async_trait;
use uuid::Uuid;

use crate::data::model::cloud_file_entry::CloudFileEntry;
use crate::data::model::cloud_provider_id::CloudProviderId;
use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::trash_use::TrashUse;
use crate::data::model::webdav_test_step::WebdavTestStep;
use crate::engine::cloud::cloud_storage_provider::{
    CloudAccountInfo, CloudCredentials, CloudDownloadStream, CloudFilePart, CloudFileVersion,
    CloudStorageProvider, CloudUploadedFile,
};
use crate::engine::cloud::webdav::account_path::AccountPath;
use crate::engine::cloud::webdav::connection_test::{test_connection, TestSteps};
use crate::engine::cloud::webdav::storage_path::StorageRoot;
use crate::engine::cloud::webdav::webdav_client::{FileVersion, WebdavClient};
use crate::engine::cloud::webdav::webdav_connection::WebdavConnection;
use crate::engine::cloud::webdav::webdav_credentials::WebdavCredentials;
use crate::engine::cloud::webdav::webdav_download::WebdavDownload;
use crate::engine::cloud::webdav::webdav_storage::{
    storage_id_missing, MissingStorageId, WebdavStorage,
};
use crate::engine::cloud::webdav::webdav_timeouts::WebdavTimeouts;

const NAME: &str = "WebDAV";

/// A WebDAV server as a provider. It connects, tests the connection and lists the files of the
/// account. Games are stored with `WebdavStorage`, which knows more than a provider. The server
/// cannot store or read builds yet.
pub struct WebdavProvider {
    timeouts: WebdavTimeouts,
}

/// A storage that the administrator wants to connect.
#[derive(Debug, Clone)]
pub struct WebdavTarget {
    pub credentials: WebdavCredentials,
    pub root: StorageRoot,
    /// Without it, a missing folder is an error: its name can be wrong
    pub can_create_root: bool,
    pub if_missing: MissingStorageId,
}

/// A storage that passed the connection test.
#[derive(Debug, Clone)]
pub struct WebdavReport {
    pub storage_id: Uuid,
    /// Nothing was ever stored in it, or `MissingStorageId::StartNew` created it
    pub is_new_storage: bool,
    pub steps: Vec<WebdavTestStep>,
    pub used_bytes: Option<u64>,
    pub limit_bytes: Option<u64>,
}

impl WebdavProvider {
    pub fn new(timeouts: WebdavTimeouts) -> Self {
        Self { timeouts }
    }

    /// Tests the connection, and then reads the ID of the storage or creates it. It reaches its end
    /// even if the caller goes away, so that the files of the test never stay on the server.
    pub async fn connect(&self, target: WebdavTarget) -> Result<WebdavReport, CodedError> {
        let client = self.client(&target.credentials)?;
        tokio::spawn(connect(client, target))
            .await
            .map_err(|e| CodedError::internal(format!("the WebDAV connection test failed: {e}")))?
    }

    fn client(&self, credentials: &WebdavCredentials) -> Result<WebdavClient, CodedError> {
        WebdavClient::new(credentials.clone(), self.timeouts.clone())
    }

    pub fn storage(&self, creds: &CloudCredentials) -> Result<WebdavStorage, CodedError> {
        let WebdavConnection { credentials, root, storage_id } = webdav_connection(creds)?;
        self.open(credentials, root, *storage_id)
    }

    /// The folder of a storage, without any request.
    pub fn open(
        &self,
        credentials: &WebdavCredentials,
        root: &StorageRoot,
        storage_id: Uuid,
    ) -> Result<WebdavStorage, CodedError> {
        Ok(WebdavStorage::open(self.client(credentials)?, root.clone(), storage_id))
    }
}

async fn connect(client: WebdavClient, target: WebdavTarget) -> Result<WebdavReport, CodedError> {
    let mut steps = TestSteps::default();
    let WebdavTarget { root, can_create_root, if_missing, .. } = target;
    let is_known = matches!(if_missing, MissingStorageId::CreateIfUnused { known: Some(_) });
    test_connection(&client, &root, can_create_root, &mut steps).await.map_err(|e| match e.code {
        // The folder was there, so its name is right
        ErrorCode::CloudRootFolderMissing if is_known => {
            storage_id_missing().with("step", WebdavTestStep::RootFolder.as_str())
        }
        _ => e,
    })?;
    let storage = WebdavStorage::connect(client.clone(), root, if_missing);
    let storage = steps.run(WebdavTestStep::StorageId, storage).await?;
    // Also one that was found: a connection that could not be saved leaves an empty storage
    let is_new_storage = storage.is_new() || !storage.has_content().await.unwrap_or(true);
    // Only information: many servers do not have it. Of the account, because Nextcloud says the size
    // of each folder as its used space
    let quota = client.quota(&AccountPath::default()).await.unwrap_or_default();
    Ok(WebdavReport {
        storage_id: storage.id(),
        is_new_storage,
        steps: steps.0,
        used_bytes: quota.used_bytes,
        limit_bytes: quota.limit_bytes(),
    })
}

#[async_trait]
impl CloudStorageProvider for WebdavProvider {
    fn id(&self) -> CloudProviderId {
        CloudProviderId::Webdav
    }

    fn name(&self) -> &'static str {
        NAME
    }

    fn short_name(&self) -> &'static str {
        NAME
    }

    fn enabled(&self) -> bool {
        true
    }

    fn future(&self) -> bool {
        false
    }

    fn webdav(&self) -> Option<&WebdavProvider> {
        Some(self)
    }

    /// The same test as to connect, but here everything must exist: nothing is created again.
    async fn test_connection(&self, creds: &CloudCredentials) -> Result<CloudAccountInfo, CodedError> {
        let WebdavConnection { credentials, root, storage_id } = webdav_connection(creds)?;
        let target = WebdavTarget {
            credentials: credentials.clone(),
            root: root.clone(),
            can_create_root: false,
            if_missing: MissingStorageId::CreateIfUnused { known: Some(*storage_id) },
        };
        let report = self.connect(target).await?;
        if report.storage_id != *storage_id {
            return Err(CodedError::new(
                ErrorCode::CloudStorageMismatch,
                "The WebDAV folder now has another storage. Connect it again to use that one.",
            )
            .with("step", WebdavTestStep::StorageId.as_str()));
        }
        let host = credentials.url().host_str().unwrap_or_default();
        Ok(CloudAccountInfo {
            email: format!("{}@{host}", credentials.username()),
            display_name: None,
            storage_used_bytes: report.used_bytes,
            storage_limit_bytes: report.limit_bytes,
        })
    }

    /// `folder_id` is the path of a folder of the account, or the account itself without it. WebDAV
    /// has no search that works on every server, so `query` only looks at the names in that folder.
    async fn list_files(
        &self,
        creds: &CloudCredentials,
        folder_id: Option<&str>,
        query: Option<&str>,
    ) -> Result<Vec<CloudFileEntry>, CodedError> {
        let client = self.client(&webdav_connection(creds)?.credentials)?;
        let folder = AccountPath::parse(folder_id.unwrap_or_default())?;
        let entries = client.list(&folder).await?.ok_or_else(|| {
            CodedError::new(
                ErrorCode::CloudFileNotFound,
                format!("The folder {folder} does not exist in the WebDAV account."),
            )
        })?;
        let query = query.unwrap_or_default().trim().to_lowercase();
        let mut files: Vec<_> = entries
            .into_iter()
            .filter_map(|entry| {
                let name = entry.path.name()?.to_string();
                let lowercase = name.to_lowercase();
                let is_shown = entry.is_folder || lowercase.ends_with(".zip");
                (is_shown && lowercase.contains(&query)).then(|| {
                    let mime_type =
                        if entry.is_folder { "httpd/unix-directory" } else { "application/zip" };
                    let file = CloudFileEntry {
                        id: entry.path.to_string(),
                        name,
                        is_folder: entry.is_folder,
                        size_bytes: entry.size_bytes.unwrap_or(0),
                        mime_type: mime_type.to_string(),
                        modified_at: entry.modified_at.map(|date| date.to_rfc3339()),
                    };
                    ((!entry.is_folder, lowercase), file)
                })
            })
            .collect();
        files.sort_by(|(a, _), (b, _)| a.cmp(b));
        Ok(files.into_iter().map(|(_, file)| file).collect())
    }

    async fn ensure_folder_path(
        &self,
        _creds: &CloudCredentials,
        _folder_path: &str,
    ) -> Result<String, CodedError> {
        Err(cannot_export_yet())
    }

    async fn upload_file_streaming(
        &self,
        _creds: &CloudCredentials,
        _local_path: &Path,
        _file_name: &str,
        _folder_id: &str,
    ) -> Result<CloudUploadedFile, CodedError> {
        Err(cannot_export_yet())
    }

    async fn download_file_to_path(
        &self,
        creds: &CloudCredentials,
        file_id: &str,
        dest_path: &Path,
    ) -> Result<u64, CodedError> {
        let storage = self.storage(creds)?;
        let download = storage.download(&storage.resolve(file_id)?).await?;
        let size = download.size_bytes();
        download.save(dest_path, |_| {}).await?;
        Ok(size)
    }

    /// Only with a strong ETag: a date misses a second change in the same second.
    async fn file_version(
        &self,
        creds: &CloudCredentials,
        file_id: &str,
    ) -> Result<Option<CloudFileVersion>, CodedError> {
        let storage = self.storage(creds)?;
        let client = self.client(&webdav_connection(creds)?.credentials)?;
        let entry = client.stat(&storage.resolve(file_id)?.account_path()).await?;
        Ok(entry.filter(|entry| !entry.is_folder).and_then(|entry| {
            let tag = entry.etag.filter(|etag| !etag.starts_with("W/"))?;
            Some(CloudFileVersion { size_bytes: entry.size_bytes?, tag })
        }))
    }

    async fn open_download_stream(
        &self,
        creds: &CloudCredentials,
        file_id: &str,
        part: Option<&CloudFilePart>,
    ) -> Result<CloudDownloadStream, CodedError> {
        let storage = self.storage(creds)?;
        let file = storage.resolve(file_id)?;
        if let Some(CloudFilePart { bytes, version }) = part {
            let client = self.client(&webdav_connection(creds)?.credentials)?;
            let version = FileVersion::new(version.size_bytes, Some(&version.tag), None);
            match WebdavDownload::open_part(client, file.account_path(), version, bytes.clone()).await {
                // The server does not send parts
                Err(e) if e.code == ErrorCode::CloudServerUnsupported => {}
                download => {
                    return Ok(CloudDownloadStream {
                        stream: Box::new(download?.into_stream()),
                        content_length: Some(bytes.end - bytes.start),
                        is_part: true,
                    })
                }
            }
        }
        let download = storage.download(&file).await?;
        Ok(CloudDownloadStream {
            content_length: Some(download.size_bytes()),
            stream: Box::new(download.into_stream()),
            is_part: false,
        })
    }

    async fn copy_file(
        &self,
        _creds: &CloudCredentials,
        _source_file_id: &str,
        _new_name: &str,
        _dest_folder_id: &str,
    ) -> Result<CloudUploadedFile, CodedError> {
        Err(cannot_export_yet())
    }

    async fn delete_file(
        &self,
        creds: &CloudCredentials,
        file_id: &str,
        trash: TrashUse,
    ) -> Result<(), CodedError> {
        let storage = self.storage(creds)?;
        storage.delete_file(&storage.resolve(file_id)?, trash).await
    }
}

fn webdav_connection(creds: &CloudCredentials) -> Result<&WebdavConnection, CodedError> {
    match creds {
        CloudCredentials::Webdav(connection) => Ok(connection),
        CloudCredentials::GoogleDrive(_) => {
            Err(CodedError::internal("These credentials are not of WebDAV."))
        }
    }
}

/// Of the exports, which are not ready, and of the operations that only have a meaning in Google Drive:
/// new files get into WebDAV through `WebdavFiles`.
pub fn cannot_export_yet() -> CodedError {
    CodedError::new(
        ErrorCode::CloudProviderNotEnabled,
        "This version of the server cannot export games to WebDAV yet.",
    )
    .with("provider", NAME)
}
