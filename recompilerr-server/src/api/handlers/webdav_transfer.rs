//! What the imports and the exports of WebDAV have in common: a ZIP that gets into the storage, in a
//! task that goes on without the request that started it.

use std::future::Future;
use std::path::Path;
use std::time::Duration;

use async_trait::async_trait;
use tokio::sync::watch;
use tokio::time::timeout;
use uuid::Uuid;

use crate::api::handlers::upload_handler::{encrypt_upload, UploadRemoveOnDrop};
use crate::data::model::cloud_config::CloudConfig;
use crate::data::model::cloud_import_step::CloudImportStep;
use crate::data::model::coded_error::CodedError;
use crate::di::app_state::AppState;
use crate::engine::cloud::webdav::remote_entry::RemoteEntry;
use crate::engine::cloud::webdav::webdav_storage::CopyResult;
use crate::engine::space::space_holder::SpaceHolder;
use crate::engine::space::upload_space::{UploadSpace, UploadTarget};
use crate::engine::storage::storage_gate::StorageWork;
use crate::engine::storage::webdav_files::{NewFile, WebdavFiles};
use crate::util::app_logger;

/// Stores a ZIP in WebDAV as a new file, which stays as one to delete until its owner keeps it.
pub(super) struct WebdavTransfer {
    pub(super) state: AppState,
    pub(super) files: WebdavFiles,
    pub(super) cloud: CloudConfig,
    /// Who uses the disk of the server, if the file has to be here for a while
    pub(super) holder: SpaceHolder,
    /// The storage cannot change until the end
    pub(super) work: StorageWork,
}

/// Who wants the new file.
#[async_trait]
pub(super) trait TransferTarget: Sync {
    async fn set_step(&self, step: CloudImportStep);
    /// `set_step`, with the file that is going to exist. A new one each time, because the one of an
    /// attempt that failed can be waiting for its deletion.
    async fn new_file(&self, step: CloudImportStep) -> NewFile;
}

/// A file that is complete in the storage.
pub(super) struct Transferred {
    pub(super) file: NewFile,
    pub(super) size_bytes: u64,
    /// Inside the server, without a download
    pub(super) was_copied: bool,
}

impl WebdavTransfer {
    /// Stores a file of the account. It is only downloaded if it `needs_password`, or if the server
    /// refuses to copy it.
    pub(super) async fn store(
        &self,
        entry: &RemoteEntry,
        needs_password: bool,
        target: &dyn TransferTarget,
    ) -> Result<Transferred, CodedError> {
        if !needs_password {
            let file = target.new_file(CloudImportStep::Copying).await;
            match self.files.copy(entry, &file).await? {
                CopyResult::Stored(stored) => {
                    return Ok(Transferred { file, size_bytes: stored.size_bytes, was_copied: true })
                }
                CopyResult::Refused(reason) => {
                    let what = format!("{} is downloaded, because it cannot be copied: {reason}", entry.path);
                    app_logger::warn("WebdavTransfer::store", &what);
                }
            }
        }
        self.download_and_upload(entry, needs_password, target).await
    }

    async fn download_and_upload(
        &self,
        entry: &RemoteEntry,
        needs_password: bool,
        target: &dyn TransferTarget,
    ) -> Result<Transferred, CodedError> {
        let size_bytes = entry.size_bytes.unwrap_or(0);
        // Before the download, which can take hours
        self.files.storage().check_upload_size(size_bytes).await?;
        let place = if needs_password { UploadTarget::Cloud } else { UploadTarget::PlainCloud };
        let space = self.reserve(place, size_bytes).await?;

        target.set_step(CloudImportStep::Downloading).await;
        let folder = self.state.config.uploads_dir();
        create_folder(&folder).await?;
        let local = folder.join(format!("cloud_transfer_{}.zip", Uuid::new_v4().simple()));
        let zip = UploadRemoveOnDrop::new(local.clone(), self.work.clone());
        self.files
            .storage()
            .download_source(entry, &local, |bytes| space.set_written(bytes))
            .await?;
        let zip = if needs_password {
            let encrypted = self.encrypt(&local, target).await?;
            zip.remove().await;
            encrypted
        } else {
            zip
        };
        self.upload_and_remove(zip, target).await
    }

    /// Stores a file of this server, which stays here.
    pub(super) async fn upload_local(
        &self,
        local: &Path,
        needs_password: bool,
        target: &dyn TransferTarget,
    ) -> Result<Transferred, CodedError> {
        let size_bytes = size_of(local).await?;
        self.files.storage().check_upload_size(size_bytes).await?;
        if !needs_password {
            return self.upload(local, target).await;
        }
        // Only for the encrypted copy
        let _space = self.reserve(UploadTarget::PlainCloud, size_bytes).await?;
        create_folder(&self.state.config.uploads_dir()).await?;
        let encrypted = self.encrypt(local, target).await?;
        self.upload_and_remove(encrypted, target).await
    }

    async fn reserve(&self, place: UploadTarget, size_bytes: u64) -> Result<UploadSpace, CodedError> {
        UploadSpace::reserve(&self.state.space, self.holder.clone(), place, size_bytes)
            .await
            .map_err(|refusal| refusal.file_error())
    }

    async fn encrypt(
        &self,
        local: &Path,
        target: &dyn TransferTarget,
    ) -> Result<UploadRemoveOnDrop, CodedError> {
        target.set_step(CloudImportStep::Encrypting).await;
        // `WebdavFiles::new` does not accept a storage with encryption and without it
        let password = self
            .cloud
            .zip_password()
            .ok_or_else(|| CodedError::internal("there is no ZIP password to encrypt the file"))?;
        encrypt_upload(&self.state, local, password.to_string(), &self.work).await
    }

    async fn upload_and_remove(
        &self,
        zip: UploadRemoveOnDrop,
        target: &dyn TransferTarget,
    ) -> Result<Transferred, CodedError> {
        let uploaded = match &zip.path {
            Some(path) => self.upload(path, target).await,
            None => Err(CodedError::internal("the temporary file is no longer there")),
        };
        zip.remove().await;
        uploaded
    }

    async fn upload(&self, local: &Path, target: &dyn TransferTarget) -> Result<Transferred, CodedError> {
        let size_bytes = size_of(local).await?;
        let file = target.new_file(CloudImportStep::Uploading).await;
        self.files.upload(local, &file).await?;
        Ok(Transferred { file, size_bytes, was_copied: false })
    }
}

async fn create_folder(folder: &Path) -> Result<(), CodedError> {
    tokio::fs::create_dir_all(folder)
        .await
        .map_err(|e| CodedError::internal(format!("could not create {folder:?}: {e}")))
}

async fn size_of(local: &Path) -> Result<u64, CodedError> {
    let metadata = tokio::fs::metadata(local).await;
    metadata
        .map(|metadata| metadata.len())
        .map_err(|e| CodedError::internal(format!("could not read {local:?}: {e}")))
}

/// Runs `work` in another task, so that one that panics ends with an error, and not as running.
pub(super) async fn run_in_task<T: Send + 'static>(
    work: impl Future<Output = Result<T, CodedError>> + Send + 'static,
) -> Result<T, CodedError> {
    tokio::spawn(work)
        .await
        .unwrap_or_else(|e| Err(CodedError::internal(format!("the task of a transfer failed: {e}"))))
}

/// The end of a task, or `None` if it does not come before a proxy would close the request.
pub(super) async fn wait_for_end<T: Clone>(
    mut task: watch::Receiver<T>,
    limit: Duration,
    has_ended: impl FnMut(&T) -> bool,
) -> Option<T> {
    let _ = timeout(limit, task.wait_for(has_ended)).await.ok()?;
    let last = task.borrow().clone();
    Some(last)
}
