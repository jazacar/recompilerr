use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use tokio_util::sync::{CancellationToken, DropGuard};

use crate::data::model::cloud_config::CloudConfig;
use crate::data::model::cloud_deletion::CloudDeletion;
use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;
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
/// After each failure. The last one repeats.
const WAITS_MINUTES: [i64; 5] = [1, 5, 15, 30, 60];
/// How long nobody else touches a file that something is deleting. If the server stops meanwhile, the
/// next start does not wait for it.
const BUSY: TimeDelta = TimeDelta::hours(1);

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

/// The files of a game that is being deleted, already written down: if the server stops in the middle,
/// it deletes them when it starts again.
pub struct GameFilesDeletion {
    owner: Arc<CloudDeletions>,
    game_id: String,
    files: Vec<CloudDeletion>,
    /// Why the first of `files` could not be deleted
    failure: Option<CodedError>,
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

    /// Starts to delete the files of a game, before anything about it changes in the database.
    pub async fn start_game(
        self: &Arc<Self>,
        game_id: &str,
        uris: Vec<String>,
    ) -> Result<GameFilesDeletion, RepoError> {
        let now = Utc::now();
        let mut files = Vec::with_capacity(uris.len());
        for uri in uris {
            let file = CloudDeletion {
                uri,
                trash: TrashUse::Keep,
                attempts: 0,
                next_attempt_at: now + BUSY,
                last_error: None,
                created_at: now,
            };
            self.deletion_repo.save(&file).await?;
            files.push(file);
        }
        let (owner, game_id) = (Arc::clone(self), game_id.to_string());
        Ok(GameFilesDeletion { owner, game_id, files, failure: None })
    }

    /// Deletes a file that no game or build uses, now or later.
    pub async fn delete(&self, uri: &str, trash: TrashUse, cloud: &CloudConfig) {
        if let Err(error) = self.try_delete(uri, trash, cloud, None).await {
            let now = Utc::now();
            let file = CloudDeletion {
                uri: uri.to_string(),
                trash,
                attempts: 0,
                next_attempt_at: now,
                last_error: None,
                created_at: now,
            };
            self.retry_later(file, Some(error), now).await;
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
            if let Err(error) = self.try_delete(&file.uri, file.trash, &cloud, None).await {
                self.retry_later(file, Some(error), now).await;
                return Ok(());
            }
            self.deletion_repo.remove(&file.uri).await?;
            app_logger::info("CloudDeletions::retry_due", &format!("{} no longer waits", file.uri));
        }
    }

    /// What could not be deleted yet, of every storage.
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
            let mut interval = tokio::time::interval(ROUND_INTERVAL);
            loop {
                tokio::select! {
                    biased;
                    _ = stop.cancelled() => break,
                    _ = interval.tick() => {}
                }
                if let Err(err) = deletions.retry_due(Utc::now()).await {
                    app_logger::warn("CloudDeletions::retry_due", &err.message);
                }
            }
        });
        guard
    }

    /// It is not an error if the file does not exist, or if something uses it: then it is not deleted.
    async fn try_delete(
        &self,
        uri: &str,
        trash: TrashUse,
        cloud: &CloudConfig,
        deleted_game: Option<&str>,
    ) -> Result<(), CodedError> {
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
        if self.game_repo.uses_rom(uri, deleted_game).await? || self.artifact_repo.uses_file(uri).await? {
            app_logger::warn("CloudDeletions::try_delete", &format!("kept {uri}, which is in use"));
            return Ok(());
        }
        provider.delete_file(&credentials, &file, trash).await
    }

    /// `error` is `None` if the file was not tried.
    async fn retry_later(&self, file: CloudDeletion, error: Option<CodedError>, now: DateTime<Utc>) {
        let attempts = file.attempts + u32::from(error.is_some());
        let wait = WAITS_MINUTES[(attempts.max(1) as usize - 1).min(WAITS_MINUTES.len() - 1)];
        let uri = file.uri.clone();
        let reason = error.map(|e| e.message);
        if let Some(reason) = &reason {
            app_logger::warn(
                "CloudDeletions::retry_later",
                &format!("could not delete {uri}, next attempt in {wait} min: {reason}"),
            );
        }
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

impl GameFilesDeletion {
    /// Deletes the files, once the builds are no longer in the database. The game still is. After a
    /// failure the others are not tried, because the server is probably off.
    pub async fn run(&mut self, cloud: &CloudConfig) {
        let mut deleted = 0;
        for file in &self.files {
            let game = Some(self.game_id.as_str());
            if let Err(error) = self.owner.try_delete(&file.uri, file.trash, cloud, game).await {
                self.failure = Some(error);
                break;
            }
            // If this fails, a later round finds that the file does not exist
            if let Err(err) = self.owner.deletion_repo.remove(&file.uri).await {
                app_logger::warn("GameFilesDeletion::run", &err.to_string());
            }
            deleted += 1;
        }
        self.files.drain(..deleted);
    }

    /// Leaves the files that could not be deleted for later, once the game is no longer in the database:
    /// before, a round would find that it uses its ROM.
    pub async fn finish(self) {
        let now = Utc::now();
        let mut failure = self.failure;
        for file in self.files {
            self.owner.retry_later(file, failure.take(), now).await;
        }
    }
}
