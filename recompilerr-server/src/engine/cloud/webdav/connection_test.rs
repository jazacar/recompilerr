use std::future::Future;

use tokio::time::sleep;

use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::webdav_test_step::WebdavTestStep;
use crate::engine::cloud::webdav::account_path::AccountPath;
use crate::engine::cloud::webdav::storage_path::{StoragePath, StorageRoot};
use crate::engine::cloud::webdav::webdav_client::{FileVersion, Outcome, WebdavClient};
use crate::engine::cloud::webdav::webdav_errors::{provider_error, unsupported};
use crate::util::app_logger;

const FILE_BYTES: usize = 4096;
const MAX_TRIES: u32 = 3;

/// The steps that worked. An error has the one that failed in its `step`.
#[derive(Default)]
pub(super) struct TestSteps(pub(super) Vec<WebdavTestStep>);

impl TestSteps {
    pub(super) async fn run<T>(
        &mut self,
        step: WebdavTestStep,
        work: impl Future<Output = Result<T, CodedError>>,
    ) -> Result<T, CodedError> {
        let result = work.await.map_err(|e| e.with("step", step.as_str()))?;
        self.0.push(step);
        Ok(result)
    }
}

/// Checks that the server can do all that a storage in `root` needs, in a folder of its own that it
/// always deletes. It creates nothing else: a missing `root` is only an error if `can_create_root`
/// is false, and then the test runs in the folder where it would be.
pub(super) async fn test_connection(
    client: &WebdavClient,
    root: &StorageRoot,
    can_create_root: bool,
    steps: &mut TestSteps,
) -> Result<(), CodedError> {
    steps.run(WebdavTestStep::Address, check_address(client)).await?;
    let place = find_place(client, root, can_create_root);
    let place = steps.run(WebdavTestStep::RootFolder, place).await?;

    let folder = StorageRoot::new(place).new_test_folder();
    let result = test_files(client, &folder, steps).await;
    let cleaned = delete_folder(client, &folder).await;
    if let Err(e) = &cleaned {
        app_logger::warn(
            "connection_test::test_connection",
            &format!("the folder {} of the test was not deleted: {e}", folder.relative()),
        );
    }
    result?;
    steps.run(WebdavTestStep::Delete, async { cleaned }).await
}

/// The most common mistakes in the address, which the servers answer in many ways.
async fn check_address(client: &WebdavClient) -> Result<(), CodedError> {
    // Nextcloud and ownCloud answer to these addresses as if they were a folder that can only be read
    let names: Vec<_> = client.url().path().split('/').filter(|name| !name.is_empty()).collect();
    let service = names.iter().position(|name| *name == "remote.php").map(|i| &names[i + 1..]);
    if matches!(service, Some([] | ["dav"] | ["dav", "files"])) {
        return Err(CodedError::new(
            ErrorCode::CloudUrlIncomplete,
            "The address does not say whose files they are. In Nextcloud it ends in /remote.php/dav/files/ and the ID of the user: copy it from the settings of Files.",
        ));
    }
    let not_webdav = || {
        CodedError::new(
            ErrorCode::CloudUrlNotWebdav,
            "There is no WebDAV folder in this address. It can be the address of the web page of the server: look for the one of WebDAV in its settings.",
        )
    };
    match client.stat(&AccountPath::default()).await {
        Ok(Some(entry)) if entry.is_folder => Ok(()),
        Ok(_) => Err(not_webdav()),
        // A web page (HTTP 200), or a server that does not know the methods of WebDAV
        Err(e) if e.code == ErrorCode::CloudServerUnsupported => Err(not_webdav()),
        Err(e) => Err(e),
    }
}

/// `root`, or the closest folder above it that exists.
async fn find_place(
    client: &WebdavClient,
    root: &StorageRoot,
    can_create_root: bool,
) -> Result<AccountPath, CodedError> {
    let mut place = root.account_path().clone();
    while let Some(parent) = place.parent() {
        match client.stat(&place).await? {
            Some(entry) if entry.is_folder => return Ok(place),
            Some(_) => {
                return Err(CodedError::new(
                    ErrorCode::InvalidRequest,
                    format!("{place} is a file of the WebDAV account, not a folder."),
                ))
            }
            None if !can_create_root => {
                let message = format!(
                    "The folder {place} does not exist in the WebDAV account. Check its name, or allow to create it."
                );
                return Err(CodedError::new(ErrorCode::CloudRootFolderMissing, message)
                    .with("folder", place.to_string().as_str()));
            }
            None => place = parent,
        }
    }
    Ok(place)
}

async fn test_files(
    client: &WebdavClient,
    folder: &StoragePath,
    steps: &mut TestSteps,
) -> Result<(), CodedError> {
    let content: Vec<u8> = (0..FILE_BYTES).map(|i| (i % 251) as u8).collect();
    let size = content.len() as u64;
    let uploaded = folder.child("upload");
    let renamed = folder.child("renamed.zip");

    steps.run(WebdavTestStep::CreateFolder, client.create_new_folder(folder)).await?;

    let upload = async {
        match client.put(std::io::Cursor::new(content.clone()), size, &uploaded).await? {
            Outcome::Done => Ok(()),
            Outcome::Unclear(e) | Outcome::Cut(e) => Err(e),
            Outcome::FolderMissing | Outcome::NameTaken => {
                Err(provider_error("The WebDAV server does not accept files in a new folder."))
            }
        }
    };
    steps.run(WebdavTestStep::Upload, upload).await?;

    let stat = async {
        match client.stat(&uploaded.account_path()).await? {
            Some(entry) if entry.size_bytes == Some(size) => Ok(()),
            _ => Err(unsupported("stat", "The WebDAV server does not give the size of a new file.")),
        }
    };
    steps.run(WebdavTestStep::Stat, stat).await?;

    steps.run(WebdavTestStep::Rename, rename(client, &uploaded, &renamed, size)).await?;

    let list = async {
        let entries = client.list(&folder.account_path()).await?.unwrap_or_default();
        match entries.as_slice() {
            [entry] if entry.path == renamed.account_path() => Ok(entry.clone()),
            _ => Err(unsupported("list", "The WebDAV server does not list the files that a folder has.")),
        }
    };
    let entry = steps.run(WebdavTestStep::List, list).await?;

    let read = async {
        let version = FileVersion::new(size, entry.etag.as_deref(), entry.modified_at);
        let part = client.read_range(&entry.path, 1000..3000, &version).await?;
        if part[..] == content[1000..3000] {
            Ok(())
        } else {
            Err(unsupported("read", "The WebDAV server does not send the part of a file that it is asked for."))
        }
    };
    steps.run(WebdavTestStep::Read, read).await
}

async fn rename(
    client: &WebdavClient,
    from: &StoragePath,
    to: &StoragePath,
    size: u64,
) -> Result<(), CodedError> {
    let mut tries = 1;
    loop {
        let (reason, can_be_repeated) = match client.rename(from, to, size).await {
            Ok(Outcome::Done) => return Ok(()),
            Ok(Outcome::Unclear(e) | Outcome::Cut(e)) => (e, true),
            Ok(Outcome::FolderMissing | Outcome::NameTaken) => {
                (provider_error("The WebDAV server rejects the new name."), false)
            }
            Err(e) => (e, false),
        };
        // Also to know if the server still answers: if not, its error is that one
        if client.stat(&to.account_path()).await?.is_some() {
            return Ok(());
        }
        if can_be_repeated && tries < MAX_TRIES {
            sleep(client.timeouts().retry * tries).await;
            tries += 1;
            continue;
        }
        if matches!(reason.code, ErrorCode::CloudPermissionDenied | ErrorCode::CloudCredentialsRejected) {
            return Err(reason);
        }
        return Err(CodedError::new(
            ErrorCode::CloudRenameFailed,
            format!(
                "The WebDAV server accepts files but cannot rename them. If a proxy adds HTTPS in front of it, the proxy must change https:// to http:// in the Destination header. {}",
                reason.message
            ),
        ));
    }
}

async fn delete_folder(client: &WebdavClient, folder: &StoragePath) -> Result<(), CodedError> {
    let mut tries = 1;
    loop {
        let result = client.delete_folder(folder).await;
        if matches!(result, Ok(Outcome::Done)) || client.stat(&folder.account_path()).await?.is_none() {
            return Ok(());
        }
        if tries == MAX_TRIES {
            return Err(match result {
                Err(e) | Ok(Outcome::Unclear(e)) => e,
                Ok(_) => provider_error("The WebDAV server did not delete the folder of the test."),
            });
        }
        sleep(client.timeouts().retry * tries).await;
        tries += 1;
    }
}
