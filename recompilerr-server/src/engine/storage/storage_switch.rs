use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use tokio::sync::RwLock;

use crate::data::model::app_settings::AppSettings;
use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::upload_session::UploadSession;
use crate::data::repo::game_repository::GameRepository;
use crate::data::repo::repo_error::RepoError;
use crate::data::repo::settings_repository::SettingsRepository;
use crate::engine::cover::cover_fetcher::CoverFetcher;
use crate::engine::scheduler::recomp_scheduler::RecompScheduler;
use crate::engine::storage::storage_gate::StorageGate;
use crate::engine::storage::storage_scope::StorageScope;
use crate::util::app_logger;

/// How the URI of a file in any WebDAV storage starts
pub const WEBDAV_FILES: &str = "cloud://webdav/";

/// Saves the settings that can change the storage mode, and rejects the change while something is
/// working in the current one. It also protects the ZIP password that the files of WebDAV need.
pub struct StorageSwitch {
    gate: Arc<StorageGate>,
    settings_repo: Arc<dyn SettingsRepository>,
    game_repo: Arc<dyn GameRepository>,
    scheduler: Arc<RecompScheduler>,
    cover_fetcher: Arc<CoverFetcher>,
    upload_sessions: Arc<RwLock<HashMap<String, UploadSession>>>,
}

impl StorageSwitch {
    pub fn new(
        gate: Arc<StorageGate>,
        settings_repo: Arc<dyn SettingsRepository>,
        game_repo: Arc<dyn GameRepository>,
        scheduler: Arc<RecompScheduler>,
        cover_fetcher: Arc<CoverFetcher>,
        upload_sessions: Arc<RwLock<HashMap<String, UploadSession>>>,
    ) -> Self {
        Self {
            gate,
            settings_repo,
            game_repo,
            scheduler,
            cover_fetcher,
            upload_sessions,
        }
    }

    /// Applies `change` and tells the clients. Saves nothing if it fails, if it would change the
    /// storage mode while there is work in progress, or if files in WebDAV would lose their password.
    pub async fn update_settings<E: From<RepoError> + From<CodedError> + Send>(
        &self,
        change: impl FnOnce(&mut AppSettings) -> Result<(), E> + Send,
    ) -> Result<AppSettings, E> {
        let closed = self.gate.close().await;
        let busy = self.work_in_progress().await;
        let is_building = self.scheduler.pending_jobs().await > 0;
        let encrypted_games = self.game_repo.count_encrypted_games(WEBDAV_FILES).await?;

        let mut change = Some(change);
        let mut rejected = None;
        let mut switched = false;
        let saved = self
            .settings_repo
            .update_settings(&mut |settings| {
                let Some(change) = change.take() else {
                    return false;
                };
                let before = StorageScope::active(&settings.cloud);
                let password = settings.cloud.zip_password().map(String::from);
                if let Err(err) = change(settings) {
                    rejected = Some(err);
                    return false;
                }
                switched = StorageScope::active(&settings.cloud) != before;
                if let Some(reason) = busy.as_ref().filter(|_| switched) {
                    rejected = Some(reason.clone().into());
                } else if settings.cloud.zip_password() != password.as_deref() {
                    // A build uses the password that there was when it started
                    let is_used = self.gate.has_work() || (is_building && password.is_some());
                    let is_storing = before.webdav_storage().is_some() && is_used;
                    rejected = password_in_use(encrypted_games, is_storing).map(E::from);
                }
                rejected.is_none()
            })
            .await;
        if let Some(err) = rejected {
            return Err(err);
        }
        let saved = saved?;

        // In its own task, so that it reaches its end even if the client goes away
        let scheduler = Arc::clone(&self.scheduler);
        let settings = saved.clone();
        let announcing = tokio::spawn(async move {
            if switched {
                // Jobs that an earlier version left in this mode have been waiting for it
                if let Err(err) = scheduler.recover_interrupted_jobs().await {
                    app_logger::error("StorageSwitch::update_settings", &err);
                }
            }
            // Before anything can happen in the new mode, so that clients know it first
            scheduler.broadcast_status_with(&settings).await;
            drop(closed);
            scheduler.notify_settings_changed();
        });
        let _ = announcing.await;
        if switched {
            app_logger::info(
                "StorageSwitch::update_settings",
                &format!("storage mode is now {:?}", StorageScope::active(&saved.cloud)),
            );
            self.cover_fetcher.spawn_backfill_missing_covers();
        }
        Ok(saved)
    }

    /// Rejects a change of the storage mode if there is work in progress. Only to know it before a
    /// preparation that takes long: work can start later, so `update_settings` looks again.
    pub async fn require_no_work(&self) -> Result<(), CodedError> {
        let _closed = self.gate.close().await;
        self.work_in_progress().await.map_or(Ok(()), Err)
    }

    /// Why the storage mode cannot change now. Needs the gate closed.
    async fn work_in_progress(&self) -> Option<CodedError> {
        let jobs = self.scheduler.pending_jobs().await;
        if jobs > 0 {
            return Some(
                CodedError::new(
                    ErrorCode::StorageBusyBuilds,
                    format!(
                        "The storage mode cannot change while builds are queued or running ({}). \
                         Wait for them to end, or cancel them.",
                        jobs
                    ),
                )
                .with("count", jobs),
            );
        }
        let now = Instant::now();
        let uploads = self.upload_sessions.read().await;
        if uploads.values().any(|s| s.is_in_progress(now)) {
            return Some(CodedError::new(
                ErrorCode::StorageBusyUpload,
                "The storage mode cannot change while a ROM is being uploaded. \
                 Wait for the upload to end, or cancel it.",
            ));
        }
        self.gate.has_work().then(|| {
            CodedError::new(
                ErrorCode::StorageBusyWork,
                "The storage mode cannot change during a project search, an import, an export or a \
                 change to a game. Try again when it ends.",
            )
        })
    }
}

/// Why the ZIP password cannot change now. `is_storing` is about a ROM or a build that can still get it.
fn password_in_use(encrypted_games: u64, is_storing: bool) -> Option<CodedError> {
    if encrypted_games > 0 {
        let message = format!(
            "The ZIP password cannot change while WebDAV has games encrypted with it ({encrypted_games}). \
             Delete them first."
        );
        return Some(CodedError::new(ErrorCode::ZipPasswordInUse, message).with("count", encrypted_games));
    }
    is_storing.then(|| {
        CodedError::new(
            ErrorCode::StorageBusyWork,
            "The ZIP password cannot change while a game is being built or stored in WebDAV. Try again when it ends.",
        )
    })
}
