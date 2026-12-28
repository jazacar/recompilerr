use std::io::SeekFrom;
use std::path::Path;

use reqwest::{RequestBuilder, StatusCode, Url};
use tokio::io::AsyncSeekExt;
use tokio::time::{sleep, Instant};

use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::trash_use::TrashUse;
use crate::engine::cloud::webdav::storage_path::StoragePath;
use crate::engine::cloud::webdav::webdav_client::{
    outcome_of, webdav_method, Outcome, WebdavClient, MAX_TRIES,
};
use crate::engine::cloud::webdav::webdav_errors::{provider_error, status_error};
use crate::engine::cloud::webdav::webdav_storage::unreadable;
use crate::util::app_logger;

/// Nextcloud accepts parts of 5 MB to 5 GB. By default it and Apache refuse a request of more than
/// 1 GiB, its documentation for nginx says 512 MB, and some public proxies refuse more than 100 MB. A
/// small part is also short, for a proxy with a time limit, and little to send again.
pub const PART_BYTES: u64 = 95 << 20;
/// The names of the parts go from 1 to this
const MAX_PARTS: u64 = 10_000;
/// With their waits, enough for a server that restarts
const MAX_PART_TRIES: u32 = 5;
/// Says whose the folder is, among the ones of the other programs of the user
const FOLDER_PREFIX: &str = "recompilerr-";

/// The folder for the parts of a file. It is outside the folder of Recompilerr, in a place that all
/// the programs of the user share and that cannot be listed. So its name comes from the temporary file
/// that the parts will be, and nothing else can make one: only our own folders are ever deleted.
struct PartsFolder(Url);

impl PartsFolder {
    /// `None` if the address is not the one of an account of Nextcloud.
    fn of(files: &Url, temporary: &StoragePath) -> Option<Self> {
        let mut url = uploads_url(files)?;
        let path = format!("{}{FOLDER_PREFIX}{}/", url.path(), temporary.account_path().name()?);
        url.set_path(&path);
        Some(Self(url))
    }

    fn file(&self, name: &str) -> Url {
        let mut url = self.0.clone();
        url.set_path(&format!("{}{name}", self.0.path()));
        url
    }

    /// It is not an error if it does not exist, or if the server has no such folders.
    async fn delete(&self, client: &WebdavClient) -> Result<(), CodedError> {
        let limit = client.timeouts().finish(0);
        match client.delete_at(self.0.clone(), TrashUse::Skip, limit).await {
            Ok(Outcome::Unclear(e) | Outcome::Cut(e)) => Err(e),
            Err(e) if !is_missing(e.code) => Err(e),
            _ => Ok(()),
        }
    }
}

/// An upload with the protocol of Nextcloud for large files (chunking v2): the parts go to a folder of
/// their own, and then the server joins them into the temporary file.
pub(super) struct NextcloudUpload<'a> {
    client: &'a WebdavClient,
    folder: PartsFolder,
    destination: Url,
    size_bytes: u64,
    part_bytes: u64,
}

impl<'a> NextcloudUpload<'a> {
    /// `None` if the file is small, or if the address is not the one of an account of Nextcloud.
    pub fn new(client: &'a WebdavClient, temporary: &StoragePath, size_bytes: u64) -> Option<Self> {
        if size_bytes <= client.part_bytes() {
            return None;
        }
        Some(Self {
            client,
            folder: PartsFolder::of(client.url(), temporary)?,
            destination: temporary.account_path().file_url(client.url()),
            size_bytes,
            part_bytes: client.part_bytes().max(size_bytes.div_ceil(MAX_PARTS)),
        })
    }

    /// Creates the folder for the parts, empty. It is `false` if the server does not have this protocol,
    /// which only its answer says: others use the same addresses. Nothing was sent yet, so the file can
    /// still go in a single request. Later, a missing folder is an error.
    pub async fn start(&self) -> Result<bool, CodedError> {
        let mut is_emptied = false;
        let mut tries = 1;
        loop {
            let request = self
                .with_headers(self.client.request(webdav_method("MKCOL"), self.folder.0.clone()))
                .timeout(self.client.timeouts().metadata);
            let error = match self.client.send(request, "MKCOL").await {
                Ok(status) => match status.as_u16() {
                    200..=206 => return Ok(true),
                    // It exists, with the parts of an earlier attempt
                    405 if !is_emptied => {
                        self.folder.delete(self.client).await?;
                        is_emptied = true;
                        continue;
                    }
                    403..=405 | 409 | 410 | 501 => {
                        let what = format!("the server takes no files in parts (HTTP {status})");
                        app_logger::info("NextcloudUpload::start", &what);
                        return Ok(false);
                    }
                    _ => status_error("MKCOL", status),
                },
                Err(e) => e,
            };
            let can_be_repeated = matches!(
                error.code,
                ErrorCode::CloudUnreachable | ErrorCode::CloudFileLocked | ErrorCode::CloudProviderError
            );
            if !can_be_repeated || tries >= MAX_TRIES {
                return Err(error);
            }
            sleep(self.client.timeouts().retry * tries).await;
            tries += 1;
        }
    }

    /// Announces the first part and sends nothing of it. See `WebdavClient::announce`.
    pub async fn announce(&self) -> Result<(), CodedError> {
        self.client.announce_upload(self.part_request(1, self.part_bytes)).await
    }

    /// Sends the file, one part after another. `start` must have worked.
    pub async fn send(&self, local: &Path) -> Result<(), CodedError> {
        let count = self.size_bytes.div_ceil(self.part_bytes);
        app_logger::info(
            "NextcloudUpload::send",
            &format!("sending {} bytes in {count} parts", self.size_bytes),
        );
        for number in 1..=count {
            self.send_part(local, number).await?;
        }
        Ok(())
    }

    /// A part without an answer is sent again, which replaces what there is of it. One that the server
    /// refused is not.
    async fn send_part(&self, local: &Path, number: u64) -> Result<(), CodedError> {
        let start = (number - 1) * self.part_bytes;
        let size = self.part_bytes.min(self.size_bytes - start);
        let mut tries = 1;
        loop {
            let mut file = tokio::fs::File::open(local).await.map_err(|e| unreadable(local, &e))?;
            file.seek(SeekFrom::Start(start)).await.map_err(|e| unreadable(local, &e))?;
            let upload = self.client.upload(self.part_request(number, size), file, size).await;
            let error = match upload.answer {
                // By the request that was cut, which the server has not noticed yet
                Ok(StatusCode::LOCKED) if tries > 1 => status_error("PUT", StatusCode::LOCKED),
                Ok(status) => match outcome_of("PUT", Ok(status))? {
                    Outcome::Done => return Ok(()),
                    Outcome::Unclear(e) if upload.was_all_sent => {
                        return self.wait_for_part(number, size, e).await;
                    }
                    Outcome::Unclear(e) | Outcome::Cut(e) => return Err(e),
                    Outcome::FolderMissing | Outcome::NameTaken => {
                        return Err(lost_parts())
                    }
                },
                Err(e) => e,
            };
            if tries >= MAX_PART_TRIES {
                return Err(error);
            }
            let what = format!("part {number} did not arrive and is sent again: {error}");
            app_logger::warn("NextcloudUpload::send_part", &what);
            sleep(self.client.timeouts().poll * (1 << (tries - 1))).await;
            tries += 1;
        }
    }

    /// After an error that can come from a proxy that did not wait, while the server still works.
    async fn wait_for_part(&self, number: u64, size: u64, error: CodedError) -> Result<(), CodedError> {
        let started = Instant::now();
        let is_working = error.code == ErrorCode::CloudUnreachable;
        let timeouts = self.client.timeouts();
        loop {
            let entries = self.client.list_entries(self.part_url(number), "0").await?;
            let entry = entries.and_then(|(entries, _)| entries.into_iter().next());
            if entry.and_then(|(_, entry)| entry.size_bytes) == Some(size) {
                return Ok(());
            }
            if !is_working || started.elapsed() >= timeouts.finish(size) {
                return Err(error);
            }
            sleep(timeouts.poll).await;
        }
    }

    /// Makes the server join the parts into the temporary file, which must not exist. It copies all of
    /// them, and then deletes their folder.
    pub async fn join(&self) -> Result<Outcome, CodedError> {
        let request = self
            .with_headers(self.client.request(webdav_method("MOVE"), self.folder.file(".file")))
            .header("Overwrite", "F")
            .timeout(self.client.timeouts().finish(self.size_bytes));
        match self.client.send(request, "MOVE").await {
            Ok(StatusCode::NOT_FOUND | StatusCode::GONE) => Err(lost_parts()),
            answer => outcome_of("MOVE", answer),
        }
    }

    /// Nextcloud deletes what stays, a day or two later.
    pub async fn discard(&self) {
        if let Err(e) = self.folder.delete(self.client).await {
            let what = format!("the parts of an upload stay until the server deletes them: {e}");
            app_logger::warn("NextcloudUpload::discard", &what);
        }
    }

    fn part_request(&self, number: u64, size: u64) -> RequestBuilder {
        self.with_headers(self.client.upload_request(self.part_url(number), size))
    }

    /// The server joins the parts in the order of their names.
    fn part_url(&self, number: u64) -> Url {
        self.folder.file(&format!("{number:05}"))
    }

    /// Every request needs the destination. With the size of the file, the server checks the space
    /// before the first part, and before it joins them that none is missing.
    fn with_headers(&self, request: RequestBuilder) -> RequestBuilder {
        request
            .header("Destination", self.destination.as_str())
            .header("OC-Total-Length", self.size_bytes)
    }
}

/// Deletes the parts that an upload to this temporary file left, if there are any.
pub(super) async fn delete_parts_of(
    client: &WebdavClient,
    temporary: &StoragePath,
) -> Result<(), CodedError> {
    match PartsFolder::of(client.url(), temporary) {
        Some(folder) => folder.delete(client).await,
        None => Ok(()),
    }
}

/// Whether files of any size can be uploaded to this address, as far as it says: in Nextcloud they go
/// in parts.
pub fn uploads_in_parts(url: &str) -> bool {
    Url::parse(url).is_ok_and(|url| uploads_url(&url).is_some())
}

/// Where the account of an address such as `https://host/remote.php/dav/files/user/` has its uploads.
/// The old addresses, `/remote.php/webdav/`, do not say the ID of the user.
fn uploads_url(files: &Url) -> Option<Url> {
    let (server, account) = files.path().split_once("/remote.php/dav/files/")?;
    let user = account.split('/').next().filter(|user| !user.is_empty())?;
    let mut url = files.clone();
    url.set_path(&format!("{server}/remote.php/dav/uploads/{user}/"));
    Some(url)
}

/// Something deleted their folder during the upload. The file does not start again in a single request:
/// the server takes parts, so it probably refuses one of that size.
fn lost_parts() -> CodedError {
    provider_error("The WebDAV server lost the parts of the upload.")
}

fn is_missing(code: ErrorCode) -> bool {
    matches!(
        code,
        ErrorCode::CloudFileNotFound
            | ErrorCode::CloudPermissionDenied
            | ErrorCode::CloudServerUnsupported
    )
}
