use std::future::Future;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use chrono::{DateTime, Utc};
use futures::StreamExt;
use reqwest::header::{CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, DATE, ETAG, LAST_MODIFIED, RANGE};
use reqwest::redirect::Policy;
use reqwest::{Body, Certificate, Client, Method, RequestBuilder, Response, StatusCode, Url};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::sync::watch;
use tokio::time::{sleep, timeout};
use tokio_util::io::ReaderStream;

use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::trash_use::TrashUse;
use crate::engine::cloud::webdav::account_path::AccountPath;
use crate::engine::cloud::webdav::multistatus::{
    parse_http_date, parse_multistatus, parse_quota, ListedEntry, Quota,
};
use crate::engine::cloud::webdav::nextcloud_upload::PART_BYTES;
use crate::engine::cloud::webdav::remote_entry::RemoteEntry;
use crate::engine::cloud::webdav::storage_path::{StoragePath, StorageRoot};
use crate::engine::cloud::webdav::webdav_credentials::WebdavCredentials;
use crate::engine::cloud::webdav::webdav_errors::{
    no_answer, provider_error, status_error, transport_error, unsupported,
};
use crate::engine::cloud::webdav::webdav_timeouts::WebdavTimeouts;
use crate::util::upload_connection::with_send_limit;

/// In the address of every account of Nextcloud and ownCloud
const NEXTCLOUD_PATH: &str = "/remote.php/";
const UPLOAD_BLOCK_BYTES: usize = 256 * 1024;
/// What is read of an answer that nobody needs, so that its connection can be used again
const MAX_IGNORED_BYTES: usize = 64 * 1024;
/// About 30,000 files
const MAX_LISTING_BYTES: usize = 32 * 1024 * 1024;
const QUOTA_BODY: &str = r#"<?xml version="1.0" encoding="utf-8"?><propfind xmlns="DAV:"><prop><quota-used-bytes/><quota-available-bytes/></prop></propfind>"#;
const PROPFIND_BODY: &str = r#"<?xml version="1.0" encoding="utf-8"?><propfind xmlns="DAV:"><prop><resourcetype/><getcontentlength/><getetag/><getlastmodified/></prop></propfind>"#;
/// For a request that is harmless to repeat
pub(super) const MAX_TRIES: u32 = 3;
/// Apache closes a connection without requests after 5 seconds
const IDLE_CONNECTION: Duration = Duration::from_secs(4);
/// For a server to notice that the client left in the middle of an upload.
const LEAVING: Duration = Duration::from_millis(200);

/// The requests of WebDAV, one method for each. It never follows a redirect, which could take the
/// password or a deletion to another place, and it only repeats reads and the creation of folders.
#[derive(Clone)]
pub struct WebdavClient {
    http: Client,
    credentials: WebdavCredentials,
    timeouts: WebdavTimeouts,
    part_bytes: u64,
}

/// What a request that changes files did.
#[derive(Debug)]
pub(super) enum Outcome {
    Done,
    /// The folder of the destination does not exist
    FolderMissing,
    /// The destination exists, and it was not changed
    NameTaken,
    /// The request could have worked, or still be working: only the files can tell
    Unclear(CodedError),
    /// The connection of an upload ended without an answer, and before all its content was sent
    Cut(CodedError),
}

/// How the request of an upload ended.
pub(super) struct Upload {
    /// `Err` if there was no answer
    pub answer: Result<StatusCode, CodedError>,
    /// The last bytes can still be in the buffers of the connection
    pub was_all_sent: bool,
}

/// Identifies the content of a file between two requests: by its ETag, or by its date on a server
/// without ETags. The date has only whole seconds, so it misses a second change in the same one.
#[derive(Debug, Clone)]
pub struct FileVersion {
    pub size_bytes: u64,
    /// Without the mark of a weak one: Apache removes it from a file some time after its last change
    etag: Option<String>,
    modified_at: Option<DateTime<Utc>>,
}

impl FileVersion {
    pub fn new(size_bytes: u64, etag: Option<&str>, modified_at: Option<DateTime<Utc>>) -> Self {
        let etag = etag.map(|etag| etag.trim_start_matches("W/").to_string());
        Self { size_bytes, etag, modified_at }
    }

    fn of_answer(size_bytes: u64, response: &Response) -> Self {
        let modified_at = header(response, LAST_MODIFIED.as_str()).and_then(parse_http_date);
        Self::new(size_bytes, header(response, ETAG.as_str()), modified_at)
    }

    /// `None` if only the size can be compared, which another content can have too.
    pub(super) fn is_same(&self, other: &Self) -> Option<bool> {
        if self.size_bytes != other.size_bytes {
            return Some(false);
        }
        match (&self.etag, &other.etag) {
            (Some(a), Some(b)) => Some(a == b),
            _ => Some(self.modified_at? == other.modified_at?),
        }
    }
}

impl WebdavClient {
    pub fn new(credentials: WebdavCredentials, timeouts: WebdavTimeouts) -> Result<Self, CodedError> {
        let http = Client::builder()
            .user_agent("Recompilerr")
            .redirect(Policy::none())
            .connect_timeout(timeouts.connect)
            .pool_idle_timeout(IDLE_CONNECTION);
        // Each request has its own limit, see `WebdavTimeouts`
        let mut http = with_send_limit(http, None);
        if let Some(pem) = credentials.ca_certificate() {
            let certificates = Certificate::from_pem_bundle(pem.as_bytes()).unwrap_or_default();
            if certificates.is_empty() {
                return Err(CodedError::new(
                    ErrorCode::InvalidRequest,
                    "The certificate of the WebDAV server must be PEM text.",
                ));
            }
            for certificate in certificates {
                http = http.add_root_certificate(certificate);
            }
        }
        let http = http.build().map_err(|e| {
            CodedError::new(
                ErrorCode::InvalidRequest,
                format!("The certificate of the WebDAV server cannot be used: {}", e.without_url()),
            )
        })?;
        Ok(Self { http, credentials, timeouts, part_bytes: PART_BYTES })
    }

    /// Another size for the parts of an upload to Nextcloud. Only for the tests.
    pub fn with_part_bytes(self, part_bytes: u64) -> Self {
        Self { part_bytes, ..self }
    }

    pub(super) fn part_bytes(&self) -> u64 {
        self.part_bytes
    }

    pub fn timeouts(&self) -> &WebdavTimeouts {
        &self.timeouts
    }

    pub(super) fn url(&self) -> &Url {
        self.credentials.url()
    }

    /// Repeats a read that got no answer. Never for a request that changes something.
    pub(super) async fn read<T, F>(&self, mut request: impl FnMut() -> F) -> Result<T, CodedError>
    where
        F: Future<Output = Result<T, CodedError>>,
    {
        let mut tries = 1;
        loop {
            match request().await {
                Err(e) if e.code == ErrorCode::CloudUnreachable && tries < MAX_TRIES => {
                    sleep(self.timeouts.retry * tries).await;
                    tries += 1;
                }
                result => return result,
            }
        }
    }

    /// The content of a small file, or `None` if it does not exist.
    pub(super) async fn read_small(
        &self,
        file: &AccountPath,
        max_bytes: usize,
    ) -> Result<Option<Bytes>, CodedError> {
        self.read(|| async {
            let response = self.get(file, None).await?;
            match response.status() {
                StatusCode::NOT_FOUND => Ok(None),
                StatusCode::OK => Ok(Some(self.body_of(response, "GET", max_bytes).await?)),
                status => Err(status_error("GET", status)),
            }
        })
        .await
    }

    /// The bytes of `range` of a file that must still be `version`.
    pub(super) async fn read_range(
        &self,
        file: &AccountPath,
        range: Range<u64>,
        version: &FileVersion,
    ) -> Result<Bytes, CodedError> {
        self.read(|| async {
            let response = self.open_range(file, range.clone(), version).await?;
            let len = (range.end - range.start) as usize;
            let bytes = self.body_of(response, "GET", len).await?;
            if bytes.len() != len {
                return Err(no_answer("GET", "the content is not complete"));
            }
            Ok(bytes)
        })
        .await
    }

    /// Starts to read a whole file. The answer says its version.
    pub(super) async fn open(&self, file: &AccountPath) -> Result<(Response, FileVersion), CodedError> {
        let response = self.get(file, None).await?;
        if response.status() != StatusCode::OK {
            return Err(status_error("GET", response.status()));
        }
        // `Response::content_length` is about the body, which has no length in some answers
        let size = header(&response, CONTENT_LENGTH.as_str()).and_then(|size| size.parse().ok());
        let Some(size) = size else {
            return Err(unsupported("GET", "The WebDAV server does not say the size of the file."));
        };
        let version = FileVersion::of_answer(size, &response);
        Ok((response, version))
    }

    /// Starts to read a part of a file that must still be `version`.
    pub(super) async fn open_range(
        &self,
        file: &AccountPath,
        range: Range<u64>,
        version: &FileVersion,
    ) -> Result<Response, CodedError> {
        let response = self.get(file, Some(&range)).await?;
        match response.status() {
            StatusCode::PARTIAL_CONTENT => {}
            // Reading it all from the start could be many gigabytes for a few bytes
            StatusCode::OK => {
                return Err(unsupported(
                    "GET",
                    "The WebDAV server cannot send only a part of a file.",
                ))
            }
            // The file is now shorter
            StatusCode::RANGE_NOT_SATISFIABLE => return Err(changed_while_read()),
            status => return Err(status_error("GET", status)),
        }
        let content_range = header(&response, CONTENT_RANGE.as_str()).unwrap_or_default();
        let Some((start, size)) = parse_content_range(content_range) else {
            return Err(unsupported("GET", "The WebDAV server does not say which part of the file it sends."));
        };
        match version.is_same(&FileVersion::of_answer(size, &response)) {
            Some(true) if start == range.start => Ok(response),
            Some(_) => Err(changed_while_read()),
            None => Err(unsupported(
                "GET",
                "The WebDAV server gives no ETag or date, so a file cannot be read in parts: it could change between them.",
            )),
        }
    }

    /// What is in a path, or `None` if nothing is.
    pub async fn stat(&self, path: &AccountPath) -> Result<Option<RemoteEntry>, CodedError> {
        let base_url = self.credentials.url();
        let answer = match self.list_entries(path.file_url(base_url), "0").await {
            // Apache does this for a folder without its final slash. The address is ours, not the
            // one of the redirect.
            Err(e) if e.code == ErrorCode::CloudRedirectRefused => {
                self.list_entries(path.folder_url(base_url), "0").await?
            }
            answer => answer?,
        };
        let entry = answer.and_then(|(entries, _)| entries.into_iter().next());
        Ok(entry.map(|(_, entry)| RemoteEntry { path: path.clone(), ..entry }))
    }

    /// The content of a folder, without the folder itself, or `None` if it does not exist.
    pub async fn list(&self, folder: &AccountPath) -> Result<Option<Vec<RemoteEntry>>, CodedError> {
        let listing = self.list_with_date(folder).await?;
        Ok(listing.map(|(entries, _)| entries))
    }

    /// `list`, with the time of the clock of the server.
    pub(super) async fn list_with_date(
        &self,
        folder: &AccountPath,
    ) -> Result<Option<(Vec<RemoteEntry>, Option<DateTime<Utc>>)>, CodedError> {
        let base_url = self.credentials.url();
        let Some((entries, date)) = self.list_entries(folder.folder_url(base_url), "1").await? else {
            return Ok(None);
        };
        // Compared by their depth, because a server can write the same names in another way
        let depth = base_url.path().split('/').filter(|name| !name.is_empty()).count() + folder.depth();
        if !entries.iter().any(|(names, entry)| names.len() == depth && entry.is_folder) {
            return Err(unsupported("PROPFIND", "The WebDAV server does not describe the folder that it was asked for."));
        }
        let children = entries.into_iter().filter(|(names, _)| names.len() == depth + 1);
        let children = children.filter_map(|(names, entry)| {
            // A name that a path cannot have cannot be opened either
            let path = AccountPath::parse(&format!("{folder}/{}", names.last()?)).ok()?;
            Some(RemoteEntry { path, ..entry })
        });
        Ok(Some((children.collect(), date)))
    }

    /// The space of the account, as far as the server says it.
    pub(super) async fn quota(&self, folder: &AccountPath) -> Result<Quota, CodedError> {
        let url = folder.folder_url(self.credentials.url());
        let answer = self.propfind(url, "0", QUOTA_BODY, parse_quota).await?;
        Ok(answer.map(|(quota, _)| quota).unwrap_or_default())
    }

    pub(super) async fn list_entries(
        &self,
        url: Url,
        depth: &'static str,
    ) -> Result<Option<(Vec<ListedEntry>, Option<DateTime<Utc>>)>, CodedError> {
        self.propfind(url, depth, PROPFIND_BODY, parse_multistatus).await
    }

    /// The answer as `parse` reads it, with the time of the server, or `None` if nothing is there.
    async fn propfind<T>(
        &self,
        url: Url,
        depth: &'static str,
        properties: &'static str,
        parse: fn(&[u8]) -> Result<T, CodedError>,
    ) -> Result<Option<(T, Option<DateTime<Utc>>)>, CodedError> {
        self.read(|| async {
            let request = self
                .request(webdav_method("PROPFIND"), url.clone())
                .header("Depth", depth)
                .header(CONTENT_TYPE, "application/xml; charset=utf-8")
                .body(properties);
            let response = self.head_of(request, "PROPFIND").await?;
            match response.status().as_u16() {
                207 => {}
                404 => return Ok(None),
                // Not a WebDAV address: the page of a web server
                200 => return Err(status_error("PROPFIND", StatusCode::METHOD_NOT_ALLOWED)),
                _ => return Err(status_error("PROPFIND", response.status())),
            }
            let date = header(&response, DATE.as_str()).and_then(parse_http_date);
            let body = self.body_of(response, "PROPFIND", MAX_LISTING_BYTES).await?;
            if body.len() == MAX_LISTING_BYTES {
                return Err(provider_error("The WebDAV folder has too many files to list them."));
            }
            Ok(Some((parse(&body)?, date)))
        })
        .await
    }

    async fn get(&self, file: &AccountPath, range: Option<&Range<u64>>) -> Result<Response, CodedError> {
        let mut request = self.request(Method::GET, file.file_url(self.credentials.url()));
        if let Some(range) = range {
            request = request.header(RANGE, format!("bytes={}-{}", range.start, range.end - 1));
        }
        self.head_of(request, "GET").await
    }

    /// Waits only for the head of the answer: its body can take hours.
    async fn head_of(&self, request: RequestBuilder, method: &str) -> Result<Response, CodedError> {
        match timeout(self.timeouts.metadata, request.send()).await {
            Ok(response) => response.map_err(|e| transport_error(method, e)),
            Err(_) => Err(no_answer(method, "timeout")),
        }
    }

    /// The body of an answer, up to `max_bytes`.
    async fn body_of(
        &self,
        response: Response,
        method: &str,
        max_bytes: usize,
    ) -> Result<Bytes, CodedError> {
        let mut body = Vec::new();
        let mut chunks = response.bytes_stream();
        while body.len() < max_bytes {
            match timeout(self.timeouts.idle, chunks.next()).await {
                Ok(Some(Ok(chunk))) => body.extend_from_slice(&chunk),
                Ok(Some(Err(e))) => return Err(transport_error(method, e)),
                Ok(None) => break,
                Err(_) => return Err(no_answer(method, "timeout")),
            }
        }
        body.truncate(max_bytes);
        Ok(body.into())
    }

    /// Sends `size_bytes` of `content` as they are read, so that a large file never is in memory. The
    /// last ones can still be in the buffers of the connection when they count as sent, so a small file
    /// that is cut is `Unclear`, and not `Cut`.
    pub(super) async fn put(
        &self,
        content: impl AsyncRead + Send + 'static,
        size_bytes: u64,
        to: &StoragePath,
    ) -> Result<Outcome, CodedError> {
        let request = self.upload_request(to.account_path().file_url(self.credentials.url()), size_bytes);
        let Upload { answer, was_all_sent } = self.upload(request, content, size_bytes).await;
        let is_answered = answer.is_ok();
        match outcome_of("PUT", answer)? {
            Outcome::Unclear(e) if !was_all_sent && is_answered => Err(e),
            Outcome::Unclear(e) if !was_all_sent => Ok(Outcome::Cut(e)),
            outcome => Ok(outcome),
        }
    }

    /// A `PUT` without its content.
    pub(super) fn upload_request(&self, url: Url, size_bytes: u64) -> RequestBuilder {
        self.request(Method::PUT, url)
            .header(CONTENT_LENGTH, size_bytes)
            .header(CONTENT_TYPE, "application/octet-stream")
    }

    /// Sends `size_bytes` of `content` with a request of `upload_request`.
    pub(super) async fn upload(
        &self,
        request: RequestBuilder,
        content: impl AsyncRead + Send + 'static,
        size_bytes: u64,
    ) -> Upload {
        let sent_bytes = Arc::new(AtomicU64::new(0));
        // The connection drops its end of this channel when it has all the content
        let (progress, mut moved) = watch::channel(());
        let counter = Arc::clone(&sent_bytes);
        let content = ReaderStream::with_capacity(content.take(size_bytes), UPLOAD_BLOCK_BYTES)
            .inspect(move |block| {
                let len = block.as_ref().map_or(0, |block| block.len() as u64);
                counter.fetch_add(len, Ordering::Relaxed);
                progress.send_replace(());
            });
        let request = request.body(Body::wrap_stream(content));
        let watchdog = async {
            while let Ok(changed) = timeout(self.timeouts.idle, moved.changed()).await {
                if changed.is_err() {
                    sleep(self.timeouts.finish(size_bytes)).await;
                    return "timeout after the last byte";
                }
            }
            "the transfer stopped"
        };
        let answer = tokio::select! {
            answer = self.send(request, "PUT") => answer,
            reason = watchdog => Err(no_answer("PUT", reason)),
        };
        Upload { answer, was_all_sent: sent_bytes.load(Ordering::Relaxed) == size_bytes }
    }

    /// Announces an upload of this size and sends nothing of it. It is an error if the server rejects
    /// it already, as Nextcloud and Apache do with one over their limit, or if it fails: the upload
    /// would get the same answer. The others wait for the content, and some of them create an empty file.
    pub(super) async fn announce(&self, size_bytes: u64, to: &StoragePath) -> Result<(), CodedError> {
        let url = to.account_path().file_url(self.credentials.url());
        self.announce_upload(self.upload_request(url, size_bytes)).await
    }

    /// `announce` for a request of `upload_request`.
    pub(super) async fn announce_upload(&self, request: RequestBuilder) -> Result<(), CodedError> {
        let request =
            request.body(Body::wrap_stream(futures::stream::pending::<std::io::Result<Bytes>>()));
        let Ok(result) = timeout(self.timeouts.announce, self.send(request, "PUT")).await else {
            // rclone closes its empty file then. If it was deleted before, it appears again
            sleep(LEAVING).await;
            return Ok(());
        };
        match outcome_of("PUT", result)? {
            Outcome::Unclear(e) => Err(e),
            _ => Ok(()),
        }
    }

    /// Renames a file. It never replaces another one.
    pub(super) async fn rename(
        &self,
        from: &StoragePath,
        to: &StoragePath,
        size_bytes: u64,
    ) -> Result<Outcome, CodedError> {
        self.transfer("MOVE", &from.account_path(), to, size_bytes).await
    }

    /// Copies a file inside the server. It never replaces another one, or changes the source.
    pub(super) async fn copy_from(
        &self,
        source: &AccountPath,
        to: &StoragePath,
        size_bytes: u64,
    ) -> Result<Outcome, CodedError> {
        self.transfer("COPY", source, to, size_bytes).await
    }

    async fn transfer(
        &self,
        method: &'static str,
        from: &AccountPath,
        to: &StoragePath,
        size_bytes: u64,
    ) -> Result<Outcome, CodedError> {
        let base_url = self.credentials.url();
        let request = self
            .request(webdav_method(method), from.file_url(base_url))
            // Some servers reject a destination without the host
            .header("Destination", to.account_path().file_url(base_url).as_str())
            // Without this, the standard says to delete what is in the destination
            .header("Overwrite", "F")
            .timeout(self.timeouts.finish(size_bytes));
        outcome_of(method, self.send(request, method).await)
    }

    /// Deletes without looking at what it is: many servers delete a folder with all that it contains.
    /// `limit` is for the answer. The server can go on after it.
    pub(super) async fn delete_unchecked(
        &self,
        file: &StoragePath,
        trash: TrashUse,
        limit: Duration,
    ) -> Result<Outcome, CodedError> {
        self.delete_at(file.account_path().file_url(self.credentials.url()), trash, limit).await
    }

    /// Deletes a folder with all that it contains, which skips the trash. Apache needs its final slash.
    pub(super) async fn delete_folder(&self, folder: &StoragePath) -> Result<Outcome, CodedError> {
        let url = folder.account_path().folder_url(self.credentials.url());
        self.delete_at(url, TrashUse::Skip, self.timeouts.metadata).await
    }

    pub(super) async fn delete_at(
        &self,
        url: Url,
        trash: TrashUse,
        limit: Duration,
    ) -> Result<Outcome, CodedError> {
        let is_nextcloud = url.path().contains(NEXTCLOUD_PATH);
        let mut request = self.request(Method::DELETE, url).timeout(limit);
        if trash == TrashUse::Skip && is_nextcloud {
            // A version that does not know it ignores it
            request = request.header("X-NC-Skip-Trashbin", "true");
        }
        outcome_of("DELETE", self.send(request, "DELETE").await)
    }

    pub(super) async fn create_folder(&self, folder: &StoragePath) -> Result<(), CodedError> {
        self.create_folder_at(&folder.account_path()).await
    }

    /// Creates a folder whose name nobody has used, in one that exists.
    pub(super) async fn create_new_folder(&self, folder: &StoragePath) -> Result<(), CodedError> {
        let status = self.mkcol(&folder.account_path()).await?;
        match status.as_u16() {
            200..=206 => Ok(()),
            // It does not exist, so the server does not create folders: `rclone --read-only`
            405 => Err(CodedError::new(
                ErrorCode::CloudPermissionDenied,
                "The WebDAV account can only be read (MKCOL: HTTP 405).",
            )),
            _ => Err(status_error("MKCOL", status)),
        }
    }

    pub(super) async fn create_root(&self, root: &StorageRoot) -> Result<(), CodedError> {
        self.create_folder_at(root.account_path()).await
    }

    /// Creates a folder and the ones above it that are missing. The most common case, that it
    /// exists, takes a single request.
    async fn create_folder_at(&self, folder: &AccountPath) -> Result<(), CodedError> {
        // The missing folders, from the innermost one
        let mut pending = vec![folder.clone()];
        let mut was_parent_created = false;
        let mut tries = 1;
        while let Some(folder) = pending.last() {
            let error = match self.mkcol(folder).await {
                Ok(status) => match status.as_u16() {
                    // 405 is for a folder that exists
                    200..=206 | 405 => {
                        pending.pop();
                        was_parent_created = true;
                        continue;
                    }
                    404 | 409 if !was_parent_created => match folder.parent() {
                        Some(parent) if parent.name().is_some() => {
                            pending.push(parent);
                            continue;
                        }
                        _ => return Err(status_error("MKCOL", StatusCode::NOT_FOUND)),
                    },
                    _ => status_error("MKCOL", status),
                },
                Err(e) => e,
            };
            // Another upload can be creating the same folder: 423 on Nextcloud and rclone, and 403
            // on Apache
            let can_be_repeated = matches!(
                error.code,
                ErrorCode::CloudFileLocked
                    | ErrorCode::CloudPermissionDenied
                    | ErrorCode::CloudProviderError
                    | ErrorCode::CloudUnreachable
            );
            if !can_be_repeated || tries >= MAX_TRIES {
                return Err(error);
            }
            sleep(self.timeouts.retry * tries).await;
            tries += 1;
        }
        Ok(())
    }

    async fn mkcol(&self, folder: &AccountPath) -> Result<StatusCode, CodedError> {
        let request = self
            .request(webdav_method("MKCOL"), folder.folder_url(self.credentials.url()))
            .timeout(self.timeouts.metadata);
        self.send(request, "MKCOL").await
    }

    pub(super) fn request(&self, method: Method, url: Url) -> RequestBuilder {
        self.http
            .request(method, url)
            .basic_auth(self.credentials.username(), Some(self.credentials.password().expose()))
    }

    pub(super) async fn send(&self, request: RequestBuilder, method: &str) -> Result<StatusCode, CodedError> {
        let response = request.send().await.map_err(|e| transport_error(method, e))?;
        let status = response.status();
        let mut ignored = 0;
        let mut body = response.bytes_stream();
        let _ = timeout(self.timeouts.retry, async {
            while let Some(Ok(chunk)) = body.next().await {
                ignored += chunk.len();
                if ignored > MAX_IGNORED_BYTES {
                    break;
                }
            }
        })
        .await;
        Ok(status)
    }
}

/// `Err` only for an answer that says that nothing changed.
pub(super) fn outcome_of(
    method: &'static str,
    result: Result<StatusCode, CodedError>,
) -> Result<Outcome, CodedError> {
    let status = match result {
        Ok(status) => status,
        Err(e) => return Ok(Outcome::Unclear(e)),
    };
    match status.as_u16() {
        // A list of what failed, or an error that can come after the work or from a proxy that did
        // not wait for it
        207 => Ok(Outcome::Unclear(provider_error("The WebDAV server only did a part of the request."))),
        500 | 502..=504 => Ok(Outcome::Unclear(status_error(method, status))),
        200..=299 => Ok(Outcome::Done),
        // A PUT has no source that could be missing
        404 if method == "PUT" => Ok(Outcome::FolderMissing),
        409 => Ok(Outcome::FolderMissing),
        412 => Ok(Outcome::NameTaken),
        _ => Err(status_error(method, status)),
    }
}

pub(super) fn webdav_method(name: &'static str) -> Method {
    // Only fails for a name with characters that a method cannot have
    Method::from_bytes(name.as_bytes()).unwrap_or_default()
}

pub(super) fn changed_while_read() -> CodedError {
    provider_error("The file changed on the WebDAV server while it was being read.")
}

fn header<'a>(response: &'a Response, name: &str) -> Option<&'a str> {
    response.headers().get(name)?.to_str().ok()
}

/// The first byte and the total size of `bytes 0-99/1234`.
fn parse_content_range(value: &str) -> Option<(u64, u64)> {
    let (range, size) = value.trim().strip_prefix("bytes ")?.split_once('/')?;
    let (start, _) = range.split_once('-')?;
    Some((start.trim().parse().ok()?, size.trim().parse().ok()?))
}
