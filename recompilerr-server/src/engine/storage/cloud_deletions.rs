use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use tokio_util::sync::{CancellationToken, DropGuard};

use crate::data::model::cloud_config::CloudConfig;
use crate::data::model::cloud_deletion::CloudDeletion;
use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::game::Game;
use crate::data::model::trash_use::TrashUse;
use crate::data::repo::artifact_repository::ArtifactRepository;
use crate::data::repo::cloud_deletion_repository::CloudDeletionRepository;
use crate::data::repo::game_repository::GameRepository;
use crate::data::repo::repo_error::RepoError;
use crate::data::repo::settings_repository::SettingsRepository;
use crate::engine::cloud::cloud_path::parse_cloud_uri;
use crate::engine::cloud::cloud_storage_registry::CloudStorageRegistry;
use crate::engine::storage::storage_scope::StorageScope;
use crate::util::app_logger;

const ROUND_INTERVAL: Duration = Duration::from_secs(60);
const LEFTOVERS_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
/// After each failure. The last one repeats.
const WAITS_MINUTES: [i64; 5] = [1, 5, 15, 30, 60];
/// Longer than what a WebDAV server can need to copy a file, or to delete it with a copy to its trash:
/// more than `WebdavTimeouts::finish` of 100 GB.
pub const LONGEST_WORK: TimeDelta = TimeDelta::hours(12);
/// How long nobody else touches a file that something is deleting. If the server stops meanwhile, the
/// next start does not wait for it.
const BUSY: TimeDelta = LONGEST_WORK;
/// For a file that is being created, which can take hours. Only the next start makes it due.
const UNTIL_RESTART: TimeDelta = TimeDelta::days(36_500);
/// A WebDAV server goes on with a copy whose client left, and Nextcloud says until its end that the
/// file does not exist. So a file that could be one is looked at again this often, for `LONGEST_WORK`.
const NEXT_LOOK: TimeDelta = TimeDelta::minutes(10);

/// Deletes the files of the cloud that the server no longer uses. This is the only place that does it.
/// What cannot be deleted now is written down and tried again later, and never without looking first
/// whether a game or a build uses the file.
pub struct CloudDeletions {
    deletion_repo: Arc<dyn CloudDeletionRepository>,
    game_repo: Arc<dyn GameRepository>,
    artifact_repo: Arc<dyn ArtifactRepository>,
    settings_repo: Arc<dyn SettingsRepository>,
    cloud_registry: Arc<CloudStorageRegistry>,
}

/// The files of a game or a build that is being deleted, already written down: if the server stops in the
/// middle, it deletes them when it starts again.
pub struct FilesDeletion {
    owner: Arc<CloudDeletions>,
    files: Vec<CloudDeletion>,
}

impl CloudDeletions {
    pub fn new(
        deletion_repo: Arc<dyn CloudDeletionRepository>,
        game_repo: Arc<dyn GameRepository>,
        artifact_repo: Arc<dyn ArtifactRepository>,
        settings_repo: Arc<dyn SettingsRepository>,
        cloud_registry: Arc<CloudStorageRegistry>,
    ) -> Self {
        Self { deletion_repo, game_repo, artifact_repo, settings_repo, cloud_registry }
    }

    /// Starts to delete the files of a game or a build, before anything about it changes in the database.
    pub async fn start_files(self: &Arc<Self>, uris: Vec<String>) -> Result<FilesDeletion, RepoError> {
        let now = Utc::now();
        let mut files = Vec::with_capacity(uris.len());
        for uri in uris {
            let file = new_deletion(uri, TrashUse::Keep, now, now + BUSY);
            self.deletion_repo.save(&file).await?;
            files.push(file);
        }
        Ok(FilesDeletion { owner: Arc::clone(self), files })
    }

    /// Writes down a file before it exists. If the server stops before `keep` or `delete`, it
    /// deletes the file, or what there is of it, when it starts again.
    pub async fn expect(&self, uri: &str) -> Result<(), RepoError> {
        let now = Utc::now();
        self.deletion_repo
            .save(&new_deletion(uri.to_string(), TrashUse::Skip, now, now + UNTIL_RESTART))
            .await
    }

    /// The ROM of a game that is now in the database is no longer one to delete.
    pub async fn keep_rom(&self, game: &Game) {
        self.keep(game.rom_path.as_deref().unwrap_or_default()).await;
    }

    /// The file of a ROM or a build that is now in the database is no longer one to delete. Only for the
    /// ones of `expect`, which are all in WebDAV.
    pub async fn keep(&self, file_path: &str) {
        if StorageScope::of_file(file_path).webdav_storage().is_some() {
            self.forget(file_path).await;
        }
    }

    /// An export is complete, so it is no longer one to delete. After an error it still is: unlike a ROM
    /// or a build, nothing in the database would protect it at the next start.
    pub async fn release(&self, uri: &str) -> Result<(), RepoError> {
        self.deletion_repo.remove(uri).await
    }

    /// Deletes a file that no game or build uses, now or later.
    pub async fn delete(&self, uri: &str, trash: TrashUse, cloud: &CloudConfig) {
        match self.try_delete(uri, trash, cloud).await {
            Ok(_) => self.forget(uri).await,
            Err(error) => {
                let now = Utc::now();
                let file = new_deletion(uri.to_string(), trash, now, now);
                self.retry_later(file, Some(error), now).await;
            }
        }
    }

    /// `delete` for a file that the server can still be creating, because its answer did not come. It is
    /// looked at again as after a restart, also if it does not exist now.
    pub async fn delete_unfinished(&self, uri: &str, cloud: &CloudConfig) {
        let now = Utc::now();
        let file = new_deletion(uri.to_string(), TrashUse::Skip, now, now + NEXT_LOOK);
        match self.try_delete(uri, TrashUse::Skip, cloud).await {
            Ok(true) => {
                // The next start looks for it, because of `expect`
                if let Err(err) = self.deletion_repo.save(&file).await {
                    let what = format!("{uri} is not looked at again before a restart: {err}");
                    app_logger::warn("CloudDeletions::delete_unfinished", &what);
                }
            }
            Ok(false) => self.forget(uri).await,
            Err(error) => self.retry_later(file, Some(error), now).await,
        }
    }

    /// Tries the deletions whose time has come, only in the storage that is connected now. The first
    /// failure ends the round: the server is probably off, and each attempt can take half a minute.
    pub async fn retry_due(&self, now: DateTime<Utc>) -> Result<(), CodedError> {
        loop {
            // Each time, because the connection can change meanwhile
            let cloud = self.settings_repo.get_settings().await?.cloud;
            let Some(prefix) = StorageScope::connected(&cloud).uri_prefix() else {
                return Ok(());
            };
            if self.cloud_registry.credentials_for(&cloud).is_err() {
                return Ok(());
            }
            let Some(file) = self.deletion_repo.take_due(&prefix, now, now + BUSY).await? else {
                return Ok(());
            };
            let is_gone = match self.try_delete(&file.uri, file.trash, &cloud).await {
                Ok(is_gone) => is_gone,
                Err(error) => {
                    self.retry_later(file, Some(error), now).await;
                    return Ok(());
                }
            };
            if is_gone && can_still_appear(&file, now) {
                let next_attempt_at = now + NEXT_LOOK;
                let file = CloudDeletion { next_attempt_at, last_error: None, ..file };
                self.deletion_repo.save(&file).await?;
                continue;
            }
            self.deletion_repo.remove(&file.uri).await?;
            app_logger::info("CloudDeletions::retry_due", &format!("{} no longer waits", file.uri));
        }
    }

    /// Deletes the temporary files that nobody else will delete in the connected WebDAV storage, such
    /// as the one of a copy that the server ended after its import had failed.
    pub async fn remove_leftovers(&self) -> Result<(), CodedError> {
        let cloud = self.settings_repo.get_settings().await?.cloud;
        if StorageScope::connected(&cloud).webdav_storage().is_none() {
            return Ok(());
        }
        let Ok(storage) = self.cloud_registry.webdav_storage(&cloud) else {
            return Ok(());
        };
        let old = storage.old_temporary_files().await?;
        // After that list, so that it has every file that could be in it
        let waiting = self.pending().await?;
        let in_use: Vec<_> = waiting
            .iter()
            .filter_map(|file| storage.resolve(&parse_cloud_uri(&file.uri)?.1).ok())
            .collect();
        storage.remove_leftovers(old, &in_use).await;
        Ok(())
    }

    /// What could not be deleted yet, of every storage, and what is being created or deleted now.
    pub async fn pending(&self) -> Result<Vec<CloudDeletion>, RepoError> {
        self.deletion_repo.list().await
    }

    /// Goes on with what a previous run of the server left, and then tries the failed deletions
    /// periodically, until the guard is dropped.
    pub async fn start(self: &Arc<Self>) -> DropGuard {
        // Nothing is deleting files yet
        if let Err(err) = self.deletion_repo.make_all_due(Utc::now()).await {
            app_logger::warn("CloudDeletions::start", &err.to_string());
        }
        let waiting = self.pending().await.map_or(0, |files| files.len());
        if waiting > 0 {
            app_logger::info("CloudDeletions::start", &format!("{waiting} files wait to be deleted"));
        }
        let deletions = Arc::clone(self);
        let stop = CancellationToken::new();
        let guard = stop.clone().drop_guard();
        tokio::spawn(async move {
            let mut rounds = tokio::time::interval(ROUND_INTERVAL);
            let mut cleanups = tokio::time::interval(LEFTOVERS_INTERVAL);
            loop {
                let (name, result) = tokio::select! {
                    biased;
                    _ = stop.cancelled() => break,
                    _ = rounds.tick() => ("retry_due", deletions.retry_due(Utc::now()).await),
                    _ = cleanups.tick() => ("remove_leftovers", deletions.remove_leftovers().await),
                };
                if let Err(err) = result {
                    app_logger::warn(&format!("CloudDeletions::{name}"), &err.message);
                }
            }
        });
        guard
    }

    /// Whether the file no longer exists. It is `false`, and not an error, if something uses it.
    async fn try_delete(
        &self,
        uri: &str,
        trash: TrashUse,
        cloud: &CloudConfig,
    ) -> Result<bool, CodedError> {
        let scope = StorageScope::of_file(uri);
        let provider = parse_cloud_uri(uri)
            .and_then(|(id, file)| Some((self.cloud_registry.get(id)?, file)))
            .filter(|_| scope == StorageScope::connected(cloud));
        let Some((provider, file)) = provider else {
            return Err(CodedError::new(
                ErrorCode::CloudNotConnected,
                "The storage of the file is not connected.",
            ));
        };
        let credentials = self.cloud_registry.credentials_for(cloud)?;
        if self.game_repo.uses_rom(uri).await? || self.artifact_repo.uses_file(uri).await? {
            app_logger::warn("CloudDeletions::try_delete", &format!("kept {uri}, which is in use"));
            return Ok(false);
        }
        provider.delete_file(&credentials, &file, trash).await?;
        Ok(true)
    }

    async fn forget(&self, uri: &str) {
        // Later, it finds that the file is in use or does not exist
        if let Err(err) = self.deletion_repo.remove(uri).await {
            app_logger::warn("CloudDeletions::forget", &format!("{uri} stays written down: {err}"));
        }
    }

    /// `error` is `None` if the file was not tried.
    async fn retry_later(&self, file: CloudDeletion, error: Option<CodedError>, now: DateTime<Utc>) {
        let attempts = file.attempts + u32::from(error.is_some());
        let wait = minutes_to_wait(attempts);
        let uri = file.uri.clone();
        let reason = error.map(|e| e.message);
        let what_happened = match &reason {
            Some(reason) => format!("could not delete {uri}, next attempt in {wait} min: {reason}"),
            None => format!("{uri} waits to be deleted, first attempt in {wait} min"),
        };
        app_logger::warn("CloudDeletions::retry_later", &what_happened);
        let file = CloudDeletion {
            attempts,
            next_attempt_at: now + TimeDelta::minutes(wait),
            last_error: reason.or(file.last_error),
            ..file
        };
        if let Err(err) = self.deletion_repo.save(&file).await {
            app_logger::error(
                "CloudDeletions::retry_later",
                &format!("{uri} stays in the cloud, because its deletion could not be saved: {err}"),
            );
        }
    }
}

impl FilesDeletion {
    /// The game or the build stays, and so do its files.
    pub async fn abandon(self) {
        for file in self.files {
            self.owner.forget(&file.uri).await;
        }
    }

    /// Deletes the files, once nothing in the database has them. After a failure the
    /// others are left for later, because the server is probably off.
    pub async fn run(self, cloud: &CloudConfig) {
        let mut files = self.files.into_iter();
        for file in files.by_ref() {
            if let Err(error) = self.owner.try_delete(&file.uri, file.trash, cloud).await {
                self.owner.retry_later(file, Some(error), Utc::now()).await;
                break;
            }
            self.owner.forget(&file.uri).await;
        }
        for file in files {
            self.owner.retry_later(file, None, Utc::now()).await;
        }
    }
}

/// How long something of the cloud waits after it failed this many times.
pub fn minutes_to_wait(attempts: u32) -> i64 {
    WAITS_MINUTES[(attempts.max(1) as usize - 1).min(WAITS_MINUTES.len() - 1)]
}

/// Only a file that never was in the library can be one that the server is still copying.
fn can_still_appear(file: &CloudDeletion, now: DateTime<Utc>) -> bool {
    let is_in_webdav = StorageScope::of_file(&file.uri).webdav_storage().is_some();
    is_in_webdav && file.trash == TrashUse::Skip && now - file.created_at < LONGEST_WORK
}

fn new_deletion(
    uri: String,
    trash: TrashUse,
    created_at: DateTime<Utc>,
    next_attempt_at: DateTime<Utc>,
) -> CloudDeletion {
    CloudDeletion { uri, trash, attempts: 0, next_attempt_at, last_error: None, created_at }
}
