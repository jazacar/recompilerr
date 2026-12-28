use std::collections::HashMap;
use std::io::Cursor;
use std::path::Path;
use std::time::Duration;

use chrono::TimeDelta;
use tokio::time::{sleep, Instant};
use uuid::Uuid;

use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::trash_use::TrashUse;
use crate::engine::cloud::webdav::account_path::AccountPath;
use crate::engine::cloud::webdav::nextcloud_upload::{delete_parts_of, NextcloudUpload};
use crate::engine::cloud::webdav::remote_entry::RemoteEntry;
use crate::engine::cloud::webdav::remote_zip::inspect_remote_zip;
use crate::engine::cloud::webdav::storage_path::{StoragePath, StorageRoot, CONTENT_FOLDERS};
use crate::engine::cloud::webdav::webdav_client::{changed_while_read, Outcome, WebdavClient};
use crate::engine::cloud::webdav::webdav_download::WebdavDownload;
use crate::engine::cloud::webdav::webdav_errors::provider_error;
use crate::util::app_logger;
use crate::util::secret::Secret;
use crate::util::zip_crypto::ZipInspectSummary;

/// An ID has 36 characters. Anything much longer is another file.
const MAX_STORAGE_ID_BYTES: usize = 256;
/// A move without an answer that changed nothing
const MAX_MOVES: u32 = 3;
const LEFTOVER_AGE: TimeDelta = TimeDelta::hours(24);
/// A smaller upload is not announced first: no server is known to refuse one, and it ends soon
const MIN_ANNOUNCED_BYTES: u64 = 256 << 20;

/// The folder of Recompilerr in a WebDAV account, identified by the `storage-id` file in it. The ID
/// stays the same if the address, the password or the server change, so the files are still known.
pub struct WebdavStorage {
    client: WebdavClient,
    root: StorageRoot,
    id: Uuid,
    is_new: bool,
}

/// What to do if the folder has no `storage-id`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissingStorageId {
    /// Creates one only in a folder that was never used. `known` is the ID that this connection had
    /// before. In a storage in use, the file is lost or the disk is not mounted, and with a new ID
    /// all its games would disappear.
    CreateIfUnused { known: Option<Uuid> },
    /// Never creates one. The database has games in WebDAV, and this can be their folder with another
    /// address and without its disk.
    Ask,
    /// The administrator says that it is this storage.
    Restore(Uuid),
    /// The administrator wants a new storage in this folder. The files in it are not used.
    StartNew,
}

impl MissingStorageId {
    /// The only ID that `connect` can give to a storage without one, if it is not a new one.
    pub fn known(self) -> Option<Uuid> {
        match self {
            Self::CreateIfUnused { known } => known,
            Self::Restore(id) => Some(id),
            Self::Ask | Self::StartNew => None,
        }
    }
}

/// A file that is complete on the server and has its final name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredFile {
    pub path: StoragePath,
    pub size_bytes: u64,
}

/// A ROM that the database has in a storage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownRom {
    /// The path below the folder of Recompilerr
    pub relative_path: String,
    /// Of the stored file. Unknown if it is encrypted: the database has the size that it had before
    pub size_bytes: Option<u64>,
}

/// What a server did with a copy that did not fail.
#[derive(Debug, PartialEq, Eq)]
pub enum CopyResult {
    Stored(StoredFile),
    /// The server does not copy this file, for this reason, and nothing was stored. It can still be
    /// possible to download it and to upload it
    Refused(CodedError),
}

#[derive(Clone, Copy)]
enum Source<'a> {
    Local(&'a Path),
    Remote(&'a AccountPath),
}

impl WebdavStorage {
    /// Reads the ID of the storage, or creates it as `if_missing` says.
    pub async fn connect(
        client: WebdavClient,
        root: StorageRoot,
        if_missing: MissingStorageId,
    ) -> Result<Self, CodedError> {
        let mut storage = Self { client, root, id: Uuid::nil(), is_new: false };
        storage.id = match storage.read_id().await? {
            Some(id) => id,
            None => {
                storage.is_new = !matches!(if_missing, MissingStorageId::Restore(_));
                storage.create_id(if_missing).await?
            }
        };
        Ok(storage)
    }

    /// A storage that was connected before, without any request. Each operation that needs to be sure
    /// that it is still there checks it.
    pub fn open(client: WebdavClient, root: StorageRoot, id: Uuid) -> Self {
        Self { client, root, id, is_new: false }
    }

    pub fn id(&self) -> Uuid {
        self.id
    }

    /// Whether `connect` created the storage, instead of finding it.
    pub fn is_new(&self) -> bool {
        self.is_new
    }

    pub fn root(&self) -> &StorageRoot {
        &self.root
    }

    /// The part of `cloud://webdav/<reference>` that identifies a file.
    pub fn reference(&self, file: &StoragePath) -> String {
        format!("{}/{}", self.id, file.relative())
    }

    /// The file of a reference, which must be of this storage: another one can have the same path.
    pub fn resolve(&self, reference: &str) -> Result<StoragePath, CodedError> {
        let (id, path) = reference.split_once('/').unwrap_or_default();
        if Uuid::parse_str(id) != Ok(self.id) {
            return Err(storage_mismatch("The file is in another WebDAV storage."));
        }
        self.root.resolve(path)
    }

    /// Checks that the server still has this storage. Without it, an empty folder where a disk is
    /// not mounted looks like a storage whose files were deleted.
    pub async fn verify(&self) -> Result<(), CodedError> {
        match self.read_id().await? {
            Some(id) if id == self.id => Ok(()),
            Some(_) => Err(storage_mismatch("The WebDAV folder now has another storage.")),
            None => Err(storage_id_missing()),
        }
    }

    /// How long the request of a client can wait for this storage.
    pub fn client_wait(&self) -> Duration {
        self.client.timeouts().client_wait
    }

    /// Looks whether the server refuses an upload of this size, before anybody sends its content. One
    /// that accepts it says nothing, so a large file takes a few seconds. Neither does one behind a
    /// proxy that waits for the content: then only the upload finds the limit. For Nextcloud it is about
    /// one part of the file. A full quota is often only found by the upload, after its first part: with
    /// Apache, Nextcloud answers about it when it has the whole request.
    pub async fn check_upload_size(&self, size_bytes: u64) -> Result<(), CodedError> {
        if size_bytes < MIN_ANNOUNCED_BYTES {
            return Ok(());
        }
        let temporary = self.root.new_temporary_file();
        if let Some(upload) = NextcloudUpload::new(&self.client, &temporary, size_bytes) {
            self.verify().await?;
            self.client.create_folder(&self.root.temporary_folder()).await?;
            if upload.start().await? {
                let answer = upload.announce().await;
                upload.discard().await;
                return answer;
            }
        }
        let (is_there, answer) =
            tokio::join!(self.verify(), self.client.announce(size_bytes, &temporary));
        self.discard(&temporary).await;
        is_there.and(answer)
    }

    /// Uploads a local file, which gets its final name only when it is complete. It is an error if
    /// another file has that name.
    pub async fn publish(&self, local: &Path, target: &StoragePath) -> Result<StoredFile, CodedError> {
        let size = tokio::fs::metadata(local).await.map_err(|e| unreadable(local, &e))?.len();
        self.prepare(target, size).await?;
        let temporary = self.fill(target, Source::Local(local), size).await?;
        self.place(&temporary, size, target).await
    }

    /// Reads the list of files of a `.zip` of the account with a few small reads, and checks that
    /// `password` opens it if it is encrypted. The entry identifies the content that it had then.
    pub async fn inspect(
        &self,
        source: &AccountPath,
        password: Option<Secret>,
    ) -> Result<(RemoteEntry, ZipInspectSummary), CodedError> {
        let entry = self.client.stat(source).await?.ok_or_else(file_not_found)?;
        let zip = inspect_remote_zip(&self.client, &entry, password).await?;
        Ok((entry, zip))
    }

    /// What the server says about a file of the storage, which must exist.
    pub async fn entry(&self, file: &StoragePath) -> Result<RemoteEntry, CodedError> {
        match self.client.stat(&file.account_path()).await? {
            Some(entry) => Ok(entry),
            None => {
                self.verify().await?;
                Err(file_not_found())
            }
        }
    }

    /// Copies a file of the account into the storage, without downloading it. The source is only read.
    /// It is an error if it is no longer the one of the entry.
    pub async fn publish_copy(
        &self,
        source: &RemoteEntry,
        target: &StoragePath,
    ) -> Result<CopyResult, CodedError> {
        let version = source.version().ok_or_else(|| provider_error("Only a file can be copied."))?;
        let size = version.size_bytes;
        self.prepare(target, size).await?;
        let temporary = match self.fill(target, Source::Remote(&source.path), size).await {
            Err(e) if is_about_the_copy(e.code) => return Ok(CopyResult::Refused(e)),
            result => result?,
        };
        let now = self.client.stat(&source.path).await;
        let is_same = now.map(|now| {
            let now = now.and_then(|entry| entry.version());
            now.is_some_and(|now| now.is_same(&version) != Some(false))
        });
        if !matches!(is_same, Ok(true)) {
            self.discard(&temporary).await;
            return Err(is_same.err().unwrap_or_else(changed_while_read));
        }
        self.place(&temporary, size, target).await.map(CopyResult::Stored)
    }

    /// Downloads a file of the account that `inspect` looked at. It is an error if it changed since
    /// then. See `WebdavDownload::save` for `on_written`.
    pub async fn download_source(
        &self,
        source: &RemoteEntry,
        local: &Path,
        on_written: impl Fn(u64) + Send,
    ) -> Result<(), CodedError> {
        let download = WebdavDownload::open(self.client.clone(), source.path.clone()).await?;
        let version = source.version().ok_or_else(|| provider_error("Only a file can be downloaded."))?;
        if download.version().is_same(&version) == Some(false) {
            return Err(changed_while_read());
        }
        download.save(local, on_written).await
    }

    /// Starts to read a file. It goes on after a cut, if the file is still the same.
    pub async fn download(&self, file: &StoragePath) -> Result<WebdavDownload, CodedError> {
        match WebdavDownload::open(self.client.clone(), file.account_path()).await {
            Err(e) if e.code == ErrorCode::CloudFileNotFound => {
                self.verify().await?;
                Err(e)
            }
            result => result,
        }
    }

    /// Deletes a file. It is not an error if it does not exist, but it is if it is a folder. One that
    /// skips the trash never was in the library, so its upload can have ended at any point: what it
    /// left with its temporary name is deleted too.
    pub async fn delete_file(&self, file: &StoragePath, trash: TrashUse) -> Result<(), CodedError> {
        let temporaries = match trash {
            TrashUse::Skip => self.root.temporaries_of(file).to_vec(),
            TrashUse::Keep => vec![],
        };
        // The file is the last one, because a move that is still running can only go from here to there
        let mut files = temporaries.iter().chain([file]);
        let first = files.next().unwrap_or(file);
        // Another storage in this folder can have a file with the same path
        let path = first.account_path();
        let ((), entry) = tokio::try_join!(self.verify(), self.client.stat(&path))?;
        if let Some(temporary) = temporaries.first() {
            // Before the files, because the server joins the parts into the first one
            delete_parts_of(&self.client, temporary).await?;
        }
        self.delete_entry(first, entry, trash).await?;
        for file in files {
            let entry = self.client.stat(&file.account_path()).await?;
            self.delete_entry(file, entry, trash).await?;
        }
        self.remove_own_folder(file).await;
        Ok(())
    }

    /// Deletes the folder of a build or an export that has no file now, unless somebody put something in
    /// it. Never the one of the game: a new build could be getting into it, and the server would delete
    /// that too.
    async fn remove_own_folder(&self, file: &StoragePath) {
        let Some(folder) = self.root.own_folder_of(file) else { return };
        let removed = match self.client.list(&folder.account_path()).await {
            Ok(Some(files)) if files.is_empty() => self.client.delete_folder(&folder).await.map(|_| ()),
            other => other.map(|_| ()),
        };
        if let Err(error) = removed {
            let what = format!("the empty folder {} stays: {error}", folder.relative());
            app_logger::warn("WebdavStorage::remove_own_folder", &what);
        }
    }

    /// `entry` is what the server has in the path of `file`.
    async fn delete_entry(
        &self,
        file: &StoragePath,
        entry: Option<RemoteEntry>,
        trash: TrashUse,
    ) -> Result<(), CodedError> {
        let size = match entry {
            Some(entry) if entry.is_folder => {
                return Err(provider_error("A folder cannot be deleted as if it were a file."))
            }
            Some(entry) => entry.size_bytes.unwrap_or_default(),
            None => return Ok(()),
        };
        // Nextcloud copies the file to its trash if that is on another disk, or if another account
        // shares the folder
        let limit = self.client.timeouts().finish(size);
        let result = self.client.delete_unchecked(file, trash, limit).await;
        if matches!(result, Ok(Outcome::Done)) {
            return Ok(());
        }
        // It can still be working, also after a proxy or this client stopped waiting. Then the file
        // is there, Nextcloud answers 423 to another deletion, and a later one finds that it is gone
        if self.client.stat(&file.account_path()).await?.is_none() {
            return Ok(());
        }
        Err(match result {
            Err(e) | Ok(Outcome::Unclear(e)) => e,
            Ok(_) => provider_error("The WebDAV server did not delete the file."),
        })
    }

    /// Before a file of this size gets into the storage with the name `target`.
    async fn prepare(&self, target: &StoragePath, size: u64) -> Result<(), CodedError> {
        if size == 0 {
            return Err(provider_error("An empty file cannot be stored."));
        }
        // It also finds a wrong password or a server that is off before sending gigabytes
        self.verify().await?;
        // A move into a missing folder has a different error on each server
        if let Some(folder) = self.root.parent_of(target) {
            self.client.create_folder(&folder).await?;
        }
        Ok(())
    }

    /// Writes the content of `source` in a temporary file of `target`, which it returns. After an error
    /// there is no file. An upload that is cut in the middle is repeated once, if the storage is still
    /// there, with another name: the server can still have the first file open. One that got an answer,
    /// whatever it says, is not: it can have several GB, and the next answer would often be the same.
    async fn fill(
        &self,
        target: &StoragePath,
        source: Source<'_>,
        size: u64,
    ) -> Result<StoragePath, CodedError> {
        let [mut temporary, second] = self.root.temporaries_of(target);
        if let Source::Local(local) = source {
            if self.fill_in_parts(&temporary, local, size).await? {
                return Ok(temporary);
            }
        }
        let started = Instant::now();
        let mut outcome = self.fill_once(&temporary, source, size).await;
        if let Ok(Outcome::Cut(cut)) = &outcome {
            let what = format!("the upload of {} did not end and starts again: {cut}", target.relative());
            app_logger::warn("WebdavStorage::fill", &what);
            sleep(self.client.timeouts().poll).await;
            self.discard(&temporary).await;
            self.verify().await?;
            temporary = second;
            outcome = self.fill_once(&temporary, source, size).await;
        }
        let work_started = match source {
            // The upload can have taken hours
            Source::Local(_) => Instant::now(),
            // The request had this same limit
            Source::Remote(_) => started,
        };
        let filled = match outcome {
            Ok(outcome) => self.check_filled(&temporary, outcome, size, work_started).await,
            Err(e) => Err(e),
        };
        if filled.is_err() {
            self.discard(&temporary).await;
        }
        filled.map(|()| temporary)
    }

    /// `fill` for a large file in Nextcloud. It is `false`, and nothing was sent, if the file has to go
    /// in a single request.
    async fn fill_in_parts(
        &self,
        temporary: &StoragePath,
        local: &Path,
        size: u64,
    ) -> Result<bool, CodedError> {
        let Some(upload) = NextcloudUpload::new(&self.client, temporary, size) else {
            return Ok(false);
        };
        // Nextcloud looks at the space of the folder where the file will be
        self.client.create_folder(&self.root.temporary_folder()).await?;
        if !upload.start().await? {
            return Ok(false);
        }
        let filled = async {
            upload.send(local).await?;
            // The parts can have taken hours, and they are outside the storage
            self.verify().await?;
            // The one of an earlier attempt, which the server would not replace
            self.discard(temporary).await;
            let started = Instant::now();
            let outcome = upload.join().await?;
            self.check_filled(temporary, outcome, size, started).await
        };
        let filled = filled.await;
        if filled.is_err() {
            upload.discard().await;
            self.discard(temporary).await;
        }
        filled.map(|()| true)
    }

    /// Whether the server has the whole file, after `fill_once`. It can need its time for the file since
    /// `work_started`.
    async fn check_filled(
        &self,
        temporary: &StoragePath,
        outcome: Outcome,
        size: u64,
        work_started: Instant,
    ) -> Result<(), CodedError> {
        match outcome {
            Outcome::Done if self.size_of(temporary).await? == Some(size) => Ok(()),
            Outcome::Done => Err(provider_error("The WebDAV server did not store the whole file.")),
            Outcome::Unclear(e) => {
                // A proxy can stop waiting for the answer while the server still works on a large
                // file. Any other error is of a server that has ended
                let is_working = e.code == ErrorCode::CloudUnreachable;
                let wait = if is_working { self.client.timeouts().finish(size) } else { Duration::ZERO };
                let deadline = work_started + wait;
                while self.size_of(temporary).await? != Some(size) {
                    if Instant::now() >= deadline {
                        return Err(e);
                    }
                    sleep(self.client.timeouts().poll).await;
                }
                Ok(())
            }
            Outcome::Cut(e) => Err(e),
            Outcome::FolderMissing | Outcome::NameTaken => {
                Err(provider_error("The WebDAV server does not accept new files in the folder of Recompilerr."))
            }
        }
    }

    /// Sends the content, after creating the temporary folder if it is missing.
    async fn fill_once(
        &self,
        temporary: &StoragePath,
        source: Source<'_>,
        size: u64,
    ) -> Result<Outcome, CodedError> {
        let outcome = self.send_content(temporary, source, size).await?;
        if !matches!(outcome, Outcome::FolderMissing) {
            return Ok(outcome);
        }
        self.client.create_folder(&self.root.temporary_folder()).await?;
        self.send_content(temporary, source, size).await
    }

    async fn send_content(
        &self,
        temporary: &StoragePath,
        source: Source<'_>,
        size: u64,
    ) -> Result<Outcome, CodedError> {
        match source {
            Source::Local(path) => {
                let file = tokio::fs::File::open(path).await.map_err(|e| unreadable(path, &e))?;
                self.client.put(file, size, temporary).await
            }
            Source::Remote(path) => self.client.copy_from(path, temporary, size).await,
        }
    }

    /// Gives a complete file its final name. When it is not clear what the server did, the temporary
    /// file stays: deleting it could cut a move in progress.
    async fn place(
        &self,
        temporary: &StoragePath,
        size: u64,
        target: &StoragePath,
    ) -> Result<StoredFile, CodedError> {
        self.move_into_place(temporary, size, target).await?;
        app_logger::info(
            "WebdavStorage::place",
            &format!("stored {} ({size} bytes)", target.relative()),
        );
        Ok(StoredFile { path: target.clone(), size_bytes: size })
    }

    async fn move_into_place(
        &self,
        temporary: &StoragePath,
        size: u64,
        target: &StoragePath,
    ) -> Result<(), CodedError> {
        let timeouts = self.client.timeouts();
        // It starts with the first move, which sends no content and has this same limit
        let deadline = Instant::now() + timeouts.finish(size);
        let mut unclear_moves = 0;
        loop {
            let (error, is_held) = match self.client.rename(temporary, target, size).await {
                Ok(Outcome::Done) => break,
                Ok(Outcome::Unclear(e)) => {
                    unclear_moves += 1;
                    (e, false)
                }
                other => {
                    let error = match other {
                        Err(e) => e,
                        Ok(Outcome::NameTaken) => {
                            provider_error("Another file on the WebDAV server has the same name.")
                        }
                        Ok(_) => provider_error("The WebDAV server could not find the folder of the file."),
                    };
                    if unclear_moves == 0 {
                        self.discard(temporary).await;
                        return Err(error);
                    }
                    // About an earlier move, which holds the file or has already moved it
                    (error, true)
                }
            };
            let is_waiting = self.size_of(temporary).await?.is_some();
            if !is_waiting && self.size_of(target).await? == Some(size) {
                return Ok(());
            }
            if (unclear_moves >= MAX_MOVES && !is_held) || Instant::now() >= deadline {
                return Err(error);
            }
            sleep(timeouts.poll).await;
        }
        if self.size_of(target).await? != Some(size) {
            return Err(provider_error("The WebDAV server did not keep the whole file."));
        }
        Ok(())
    }

    /// The temporary files with a date of a day ago or more. They can be in use, because in Nextcloud
    /// and rclone a copy has the date of its source. It is an error if the folder now has another
    /// storage, whose files are not ours.
    pub async fn old_temporary_files(&self) -> Result<Vec<StoragePath>, CodedError> {
        let folder = self.root.temporary_folder();
        let path = folder.account_path();
        let ((), listing) = tokio::try_join!(self.verify(), self.client.list_with_date(&path))?;
        // The clock of the server, which is the one that dated the files
        let Some((entries, Some(now))) = listing else { return Ok(vec![]) };
        let is_old = |entry: &&RemoteEntry| {
            !entry.is_folder && entry.modified_at.is_some_and(|date| now - date > LEFTOVER_AGE)
        };
        let names = entries.iter().filter(is_old).filter_map(|entry| entry.path.name());
        Ok(names.map(|name| folder.child(name)).collect())
    }

    /// Deletes the files of `old_temporary_files` that are not of any of `in_use`.
    pub async fn remove_leftovers(&self, old: Vec<StoragePath>, in_use: &[StoragePath]) {
        let in_use: Vec<_> = in_use.iter().flat_map(|file| self.root.temporaries_of(file)).collect();
        for file in old.iter().filter(|file| !in_use.contains(file)) {
            self.discard(file).await;
        }
    }

    /// Leftovers are not an error: they never have the name of a file in use.
    async fn discard(&self, temporary: &StoragePath) {
        let limit = self.client.timeouts().metadata;
        let _ = self.client.delete_unchecked(temporary, TrashUse::Skip, limit).await;
    }

    async fn size_of(&self, file: &StoragePath) -> Result<Option<u64>, CodedError> {
        let entry = self.client.stat(&file.account_path()).await?;
        Ok(entry.filter(|entry| !entry.is_folder).and_then(|entry| entry.size_bytes))
    }

    async fn read_id(&self) -> Result<Option<Uuid>, CodedError> {
        let file = self.root.storage_id().account_path();
        let Some(content) = self.client.read_small(&file, MAX_STORAGE_ID_BYTES).await? else {
            return Ok(None);
        };
        let text = std::str::from_utf8(&content).unwrap_or_default();
        match Uuid::parse_str(text.trim()) {
            Ok(id) if !id.is_nil() => Ok(Some(id)),
            _ => Err(CodedError::new(
                ErrorCode::CloudStorageIdInvalid,
                "The .recompilerr/storage-id file of the WebDAV storage has no valid ID. Restore it from a copy.",
            )),
        }
    }

    async fn create_id(&self, if_missing: MissingStorageId) -> Result<Uuid, CodedError> {
        let id = match if_missing {
            MissingStorageId::Restore(id) => id,
            MissingStorageId::StartNew => Uuid::new_v4(),
            MissingStorageId::Ask => return Err(storage_id_missing()),
            MissingStorageId::CreateIfUnused { known } => {
                if known.is_some() || self.has_content().await? {
                    return Err(storage_id_missing());
                }
                Uuid::new_v4()
            }
        };
        self.client.create_root(&self.root).await?;
        self.client.create_folder(&self.root.temporary_folder()).await?;
        let temporary = self.root.new_temporary_file();
        let content = id.to_string();
        let size = content.len() as u64;
        let written = self.client.put(Cursor::new(content), size, &temporary).await;
        let moved = match written {
            Ok(_) => self.client.rename(&temporary, &self.root.storage_id(), size).await,
            Err(e) => Err(e),
        };
        if !matches!(moved, Ok(Outcome::Done)) {
            self.discard(&temporary).await;
        }
        // Two servers that start at once must use the same ID. Most of them keep the first one, but
        // Apache looks at the destination before it moves a file, so the last one can stay.
        sleep(self.client.timeouts().retry).await;
        match (self.read_id().await?, moved) {
            (Some(stored), _) => Ok(stored),
            (None, Err(e) | Ok(Outcome::Unclear(e))) => Err(e),
            (None, Ok(_)) => Err(provider_error("The WebDAV server did not keep the ID of the storage.")),
        }
    }

    /// Whether the folder has at least one of these files, which says that it is the storage that had
    /// them, also with another address. Their names have a random part, so another storage does not have
    /// them. It only reads, and a server that does not answer is an error.
    pub async fn has_any_rom(&self, roms: &[KnownRom]) -> Result<bool, CodedError> {
        if roms.is_empty() {
            return Ok(false);
        }
        let sizes: HashMap<_, _> =
            roms.iter().map(|rom| (rom.relative_path.as_str(), rom.size_bytes)).collect();
        let entries = self.client.list(&self.root.roms_folder().account_path()).await?;
        Ok(entries.unwrap_or_default().iter().filter(|entry| !entry.is_folder).any(|entry| {
            let path = entry.path.name().map(|name| self.root.roms_folder().child(name).relative());
            let size = path.and_then(|path| sizes.get(path.as_str()).copied());
            size.is_some_and(|known| known.is_none() || entry.size_bytes.is_none() || known == entry.size_bytes)
        }))
    }

    /// Whether something was ever stored in it.
    pub(super) async fn has_content(&self) -> Result<bool, CodedError> {
        let entries = self.client.list(self.root.account_path()).await?.unwrap_or_default();
        Ok(entries.iter().any(|entry| {
            entry.is_folder && entry.path.name().is_some_and(|name| CONTENT_FOLDERS.contains(&name))
        }))
    }
}

pub(super) fn storage_id_missing() -> CodedError {
    CodedError::new(
        ErrorCode::CloudStorageIdMissing,
        "The WebDAV storage is in use, but its .recompilerr/storage-id file is missing. Check that its disk is mounted.",
    )
}

fn storage_mismatch(message: &str) -> CodedError {
    CodedError::new(ErrorCode::CloudStorageMismatch, message)
}

/// Whether the server can say this because it does not copy the file, and still let it be downloaded.
fn is_about_the_copy(code: ErrorCode) -> bool {
    matches!(
        code,
        ErrorCode::CloudServerUnsupported
            | ErrorCode::CloudPermissionDenied
            | ErrorCode::CloudProviderError
    )
}

fn file_not_found() -> CodedError {
    CodedError::new(ErrorCode::CloudFileNotFound, "The file does not exist on the WebDAV server.")
}

pub(super) fn unreadable(local: &Path, error: &std::io::Error) -> CodedError {
    CodedError::internal(format!("could not read {local:?}: {error}"))
}
