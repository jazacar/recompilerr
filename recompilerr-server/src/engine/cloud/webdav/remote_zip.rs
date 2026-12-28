use std::collections::VecDeque;
use std::io::{self, Read, Seek, SeekFrom};

use bytes::Bytes;
use tokio::runtime::Handle;

use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;
use crate::engine::cloud::webdav::account_path::AccountPath;
use crate::engine::cloud::webdav::remote_entry::RemoteEntry;
use crate::engine::cloud::webdav::webdav_client::{FileVersion, WebdavClient};
use crate::util::secret::Secret;
use crate::util::zip_crypto::{inspect_zip_directory, read_nup_title_ids, ZipInspectSummary};

const BLOCK_BYTES: u64 = 256 * 1024;
const MAX_BLOCKS_IN_MEMORY: usize = 8;
/// 64 MiB, for a directory with hundreds of thousands of files
const MAX_REQUESTS: u32 = 256;

/// Inspects a `.zip` of the account with a few small reads, without downloading it. It reads the
/// list of files at its end, the start of its `.nup` files and, if it is encrypted, the start of one
/// file to check the password.
pub async fn inspect_remote_zip(
    client: &WebdavClient,
    entry: &RemoteEntry,
    password: Option<Secret>,
) -> Result<ZipInspectSummary, CodedError> {
    let version = entry.version().ok_or_else(|| {
        CodedError::new(ErrorCode::FileNotZip, "Only a .zip file of the WebDAV server can be inspected.")
    })?;
    let mut reader = RemoteReader {
        client: client.clone(),
        file: entry.path.clone(),
        version,
        position: 0,
        blocks: VecDeque::new(),
        requests: 0,
        failure: None,
        runtime: Handle::current(),
    };
    tokio::task::spawn_blocking(move || {
        let password = password.as_ref().map(Secret::expose);
        let result = inspect_zip_directory(&mut reader, password);
        // For the ZIP reader, a file that cannot be read is a ZIP that is not valid
        let mut zip = reader.failure.take().map_or(result, Err)?;
        // After that, because a header that cannot be read is not a failure of the inspection
        zip.nup_title_ids = read_nup_title_ids(&mut reader, &zip.entry_names, password);
        Ok(zip)
    })
    .await
    .map_err(|e| CodedError::internal(format!("the inspection of a remote zip failed: {e}")))?
}

/// Reads a remote file from a blocking thread as if it were local, one block for each request.
struct RemoteReader {
    client: WebdavClient,
    file: AccountPath,
    version: FileVersion,
    position: u64,
    /// The last blocks, with the position of each one
    blocks: VecDeque<(u64, Bytes)>,
    requests: u32,
    failure: Option<CodedError>,
    runtime: Handle,
}

impl RemoteReader {
    /// The block that contains `position`. They are counted from the end of the file, so that the
    /// first one has the whole list of files of most archives.
    fn block_at(&mut self, position: u64) -> Result<(u64, Bytes), CodedError> {
        let size = self.version.size_bytes;
        let blocks_after = (size - 1 - position) / BLOCK_BYTES;
        let end = size - blocks_after * BLOCK_BYTES;
        let start = end.saturating_sub(BLOCK_BYTES);
        if let Some(block) = self.blocks.iter().find(|(at, _)| *at == start) {
            return Ok(block.clone());
        }
        // The server does not answer, or the file changed
        if let Some(failure) = &self.failure {
            return Err(failure.clone());
        }
        if self.requests == MAX_REQUESTS {
            let message = "The .zip archive has too many files to inspect it on the server.";
            return Err(CodedError::new(ErrorCode::ZipInvalid, message));
        }
        self.requests += 1;
        let read = self.client.read_range(&self.file, start..end, &self.version);
        let block = (start, self.runtime.block_on(read)?);
        if self.blocks.len() == MAX_BLOCKS_IN_MEMORY {
            self.blocks.pop_front();
        }
        self.blocks.push_back(block.clone());
        Ok(block)
    }
}

impl Read for RemoteReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.position >= self.version.size_bytes || buf.is_empty() {
            return Ok(0);
        }
        let (start, block) = self.block_at(self.position).map_err(|e| {
            self.failure = Some(e.clone());
            io::Error::other(e)
        })?;
        let rest = &block[(self.position - start) as usize..];
        let len = rest.len().min(buf.len());
        buf[..len].copy_from_slice(&rest[..len]);
        self.position += len as u64;
        Ok(len)
    }
}

impl Seek for RemoteReader {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let position = match to {
            SeekFrom::Start(position) => Some(position),
            SeekFrom::End(offset) => self.version.size_bytes.checked_add_signed(offset),
            SeekFrom::Current(offset) => self.position.checked_add_signed(offset),
        };
        self.position = position.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.position)
    }
}
