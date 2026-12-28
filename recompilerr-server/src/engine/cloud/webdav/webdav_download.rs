use std::ops::Range;
use std::path::Path;

use bytes::Bytes;
use futures::stream::BoxStream;
use futures::{Stream, StreamExt};
use tokio::io::AsyncWriteExt;
use tokio::time::{sleep, timeout};

use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;
use crate::engine::cloud::webdav::account_path::AccountPath;
use crate::engine::cloud::webdav::webdav_client::{FileVersion, WebdavClient};
use crate::engine::cloud::webdav::webdav_errors::{no_answer, provider_error, transport_error};

/// Cuts in a row, without a byte between them
const MAX_CUTS: u32 = 5;

/// A file that is being read from the server. After a cut it asks for the rest, if the file is still
/// the same: a download of many gigabytes does not start again. If the server cannot tell, it ends with
/// an error, because what was already sent could be of another content.
pub struct WebdavDownload {
    client: WebdavClient,
    file: AccountPath,
    version: FileVersion,
    position: u64,
    /// Where it stops: the size of the file, or the end of a part
    end: u64,
    body: Option<BoxStream<'static, reqwest::Result<Bytes>>>,
    cuts: u32,
}

impl WebdavDownload {
    pub(super) async fn open(client: WebdavClient, file: AccountPath) -> Result<Self, CodedError> {
        let (response, version) = client.read(|| client.open(&file)).await?;
        let body = Some(response.bytes_stream().boxed());
        let end = version.size_bytes;
        Ok(Self { client, file, version, position: 0, end, body, cuts: 0 })
    }

    /// Only `part` of a file that must still be `version`. See `WebdavClient::open_range`.
    pub(super) async fn open_part(
        client: WebdavClient,
        file: AccountPath,
        version: FileVersion,
        part: Range<u64>,
    ) -> Result<Self, CodedError> {
        let response = client.read(|| client.open_range(&file, part.clone(), &version)).await?;
        let body = Some(response.bytes_stream().boxed());
        Ok(Self { client, file, version, position: part.start, end: part.end, body, cuts: 0 })
    }

    pub fn size_bytes(&self) -> u64 {
        self.version.size_bytes
    }

    pub(super) fn version(&self) -> &FileVersion {
        &self.version
    }

    /// Writes the content in a new local file, which is not complete after an error. `on_written`
    /// gets how many bytes it has each time.
    pub(super) async fn save(
        mut self,
        local: &Path,
        on_written: impl Fn(u64) + Send,
    ) -> Result<(), CodedError> {
        let failed = |e: std::io::Error| CodedError::internal(format!("could not write {local:?}: {e}"));
        let mut file = tokio::fs::File::create(local).await.map_err(failed)?;
        while let Some(block) = self.next_block().await? {
            file.write_all(&block).await.map_err(failed)?;
            on_written(self.position);
        }
        file.flush().await.map_err(failed)
    }

    /// The content. It ends with an error if a part of it is missing.
    pub fn into_stream(self) -> impl Stream<Item = std::io::Result<Bytes>> + Send + Unpin {
        futures::stream::try_unfold(self, |mut download| async move {
            let block = download.next_block().await.map_err(std::io::Error::other)?;
            Ok(block.map(|block| (block, download)))
        })
        .boxed()
    }

    async fn next_block(&mut self) -> Result<Option<Bytes>, CodedError> {
        while self.position < self.end {
            let cut = match self.read_on().await {
                Ok(block) => {
                    self.position += block.len() as u64;
                    if self.position > self.end {
                        return Err(provider_error("The WebDAV server sent more than what it was asked for."));
                    }
                    self.cuts = 0;
                    return Ok(Some(block));
                }
                Err(e) if e.code == ErrorCode::CloudUnreachable => e,
                Err(e) => return Err(e),
            };
            self.body = None;
            self.cuts += 1;
            if self.cuts > MAX_CUTS {
                return Err(cut);
            }
            sleep(self.client.timeouts().retry * self.cuts).await;
        }
        Ok(None)
    }

    async fn read_on(&mut self) -> Result<Bytes, CodedError> {
        let body = match &mut self.body {
            Some(body) => body,
            None => {
                let rest = self.position..self.end;
                let response = self.client.open_range(&self.file, rest, &self.version).await?;
                self.body.insert(response.bytes_stream().boxed())
            }
        };
        match timeout(self.client.timeouts().idle, body.next()).await {
            Ok(Some(Ok(block))) => Ok(block),
            Ok(Some(Err(e))) => Err(transport_error("GET", e)),
            Ok(None) => Err(no_answer("GET", "the content is not complete")),
            Err(_) => Err(no_answer("GET", "the transfer stopped")),
        }
    }
}
