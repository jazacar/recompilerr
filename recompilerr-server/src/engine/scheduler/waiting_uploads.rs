//! Packages that are finished but not in the cloud yet: what their games show, and their next uploads.

use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};

use crate::data::model::app_settings::AppSettings;
use crate::data::model::build_artifact::BuildArtifact;
use crate::data::model::coded_error::CodedError;
use crate::data::model::game::Game;
use crate::data::model::game_status::GameStatus;
use crate::data::model::job_log::JobLog;
use crate::data::model::sse_event::SseEvent;
use crate::data::model::target_os_flags::TargetOsFlags;
use crate::data::repo::repo_error::RepoError;
use crate::engine::scheduler::build_cancellation::include_current_builds;
use crate::engine::scheduler::recomp_scheduler::RecompScheduler;
use crate::util::app_logger;
use crate::util::gigabytes::gigabytes_rounded_up;

const ROUND_INTERVAL: Duration = Duration::from_secs(60);
/// How the diagnosis of a game starts while its only build waits for its upload
const BUILD_WAITS: &str = "The build is ready, but it could not be uploaded yet";

impl RecompScheduler {
    pub(super) async fn uploads_loop(self: Arc<Self>) {
        loop {
            self.upload_due(Utc::now()).await;
            let _ = tokio::time::timeout(ROUND_INTERVAL, self.uploads_wake.notified()).await;
        }
    }

    /// Uploads the packages whose time has come. The first failure ends the round: the server is
    /// probably off, and each attempt can take minutes.
    pub async fn upload_due(&self, now: DateTime<Utc>) {
        if let Err(err) = self.try_upload_due(now).await {
            app_logger::warn("RecompScheduler::upload_due", &err.to_string());
        }
    }

    async fn try_upload_due(&self, now: DateTime<Utc>) -> Result<(), CodedError> {
        let cloud = self.settings_repo.get_settings().await?.cloud;
        for package in self.cloud_packages.due(&cloud, now).await? {
            // The storage cannot change during the upload, but it can between two of them
            let _work = self.storage_gate.enter().await.start_work();
            let settings = self.settings_repo.get_settings().await?;
            if self.cloud_registry.credentials_for(&settings.cloud).is_err() {
                return Ok(());
            }
            let stored = self.cloud_packages.store(&package.build.id, &settings.cloud).await;
            match stored {
                Ok(Some(build)) => self.show_stored(&build, &settings).await,
                Ok(None) => {}
                Err(err) => {
                    self.show_pending_uploads(&package.build.game_id, &settings.target_os).await;
                    return Err(err);
                }
            }
        }
        Ok(())
    }

    /// Shows a build that got to the cloud after its job.
    async fn show_stored(&self, build: &BuildArtifact, settings: &AppSettings) {
        let note = format!("[Packager/{}] {} is now in the cloud.", build.target_os.short_label(), build.file_name);
        self.change_game(&build.game_id, |game| {
            // Deleted by an administrator since it was stored
            if !game.builds.iter().any(|stored| stored.id == build.id) {
                return;
            }
            game.os_ready.set_os(build.target_os, true);
            game.has_build = true;
            game.latest_build_size_bytes = build.size_bytes;
            game.latest_build_at = Some(build.created_at.clone());
            game.logs.push(JobLog::now("ok", note.clone()));
            settle(game, &settings.target_os);
        })
        .await;
        self.prune_builds(&build.game_id, settings).await;
        self.broadcast_server_status().await;
    }

    /// Sends the game again, after a change of its waiting packages.
    async fn show_pending_uploads(&self, game_id: &str, enabled: &TargetOsFlags) {
        self.change_game(game_id, |game| show_ended_uploads(game, enabled)).await;
    }

    /// A busy database is tried again, or the game would stay as before until the next build.
    async fn change_game(&self, game_id: &str, mut change: impl FnMut(&mut Game) + Send) {
        const MAX_ATTEMPTS: u32 = 30;
        for attempt in 1..=MAX_ATTEMPTS {
            let changed = self
                .game_repo
                .update(game_id, &mut |game| {
                    change(game);
                    true
                })
                .await;
            match changed {
                Ok(Some(game)) => {
                    let _ = self.sse_tx.send(SseEvent::GameUpdated(Box::new(game)));
                    return;
                }
                Ok(None) => return,
                Err(RepoError::Busy(_)) if attempt < MAX_ATTEMPTS => {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                Err(err) => {
                    app_logger::error("RecompScheduler::change_game", &format!("game={game_id}: {err}"));
                    return;
                }
            }
        }
    }

    /// For a job that a restart interrupted when it only had to upload.
    pub(super) async fn settle_after_builds(&self, game_id: &str) {
        let enabled = self.enabled_platforms().await;
        self.change_game(game_id, |game| {
            include_current_builds(game);
            match game.pending_uploads.first() {
                Some(waiting) => {
                    let size_bytes = waiting.size_bytes;
                    show_waiting(game, size_bytes, &enabled);
                }
                None => game.settle_status(&enabled),
            }
        })
        .await;
    }

    /// For a server that stopped after it stored a build and before its game showed it.
    pub(super) async fn show_uploads_of_an_earlier_run(&self, games: &[Game]) {
        let enabled = self.enabled_platforms().await;
        for game in games.iter().filter(|game| is_about_uploads(game) && game.pending_uploads.is_empty()) {
            self.show_pending_uploads(&game.id, &enabled).await;
        }
    }

    /// Tries the uploads of a game now. `None` if none waits.
    pub async fn retry_uploads(&self, game_id: &str) -> Result<Option<Game>, CodedError> {
        let _work = self.storage_gate.enter().await.start_work();
        self.active_games.require(game_id).await?;
        if self.cloud_packages.retry_now(game_id).await? == 0 {
            return Ok(None);
        }
        self.uploads_wake.notify_one();
        self.stored_game(game_id).await.map(Some)
    }

    /// Deletes a package that waits for its upload, and its build with it. `None` if it does not wait,
    /// also when its upload ended just before.
    pub async fn discard_upload(self: &Arc<Self>, game_id: &str, id: &str) -> Result<Option<Game>, CodedError> {
        let sched = Arc::clone(self);
        let (game_id, id) = (game_id.to_string(), id.to_string());
        // In its own task, so that the game shows it even if the client goes away
        tokio::spawn(async move { sched.discard_and_show(&game_id, &id).await })
            .await
            .map_err(|err| CodedError::internal(err.to_string()))?
    }

    async fn discard_and_show(&self, game_id: &str, id: &str) -> Result<Option<Game>, CodedError> {
        let _work = self.storage_gate.enter().await.start_work();
        self.active_games.require(game_id).await?;
        let waiting = self.cloud_packages.of_game(game_id).await?;
        if !waiting.iter().any(|package| package.build.id == id) {
            return Ok(None);
        }
        let is_discarded = self.cloud_packages.discard(id).await?;
        self.show_pending_uploads(game_id, &self.enabled_platforms().await).await;
        self.notify_settings_changed(); // builds can have been waiting for its disk space
        if !is_discarded {
            return Ok(None);
        }
        self.stored_game(game_id).await.map(Some)
    }
}

/// The status of a game after its job, when what is left are packages that wait for their upload. Users
/// see it too, so the error is only in `pending_uploads`, for administrators.
pub(super) fn show_waiting(game: &mut Game, size_bytes: u64, enabled: &TargetOsFlags) {
    game.error_diagnosis = Some(format!(
        "{BUILD_WAITS}. The package ({}) stays on the disk of the server, where other builds can have \
         to wait for its space. The upload is tried again automatically, without building the game again.",
        gigabytes_rounded_up(size_bytes)
    ));
    if game.has_build {
        game.settle_status(enabled);
        return;
    }
    game.status = GameStatus::Failed;
    game.progress = 0;
    game.progress_label = Some("Waiting for its upload".to_string());
    game.queue_position = None;
    game.stalled_since = None;
    game.build_activity = None;
}

fn is_about_uploads(game: &Game) -> bool {
    game.error_diagnosis.as_deref().is_some_and(|text| text.starts_with(BUILD_WAITS))
}

/// Corrects a game that was changed without knowing that some of its uploads ended meanwhile.
pub(super) fn show_ended_uploads(game: &mut Game, enabled: &TargetOsFlags) {
    if include_current_builds(game) || is_about_uploads(game) {
        settle(game, enabled);
    }
}

/// Takes a game out of `show_waiting` when nothing of it waits any more. A job or a search that works on
/// it decides its status later.
fn settle(game: &mut Game, enabled: &TargetOsFlags) {
    let is_about_uploads = is_about_uploads(game);
    let is_waiting = !game.pending_uploads.is_empty();
    if is_about_uploads && !is_waiting {
        game.error_diagnosis = None;
    }
    if game.status.is_working() || (is_waiting && !game.has_build) {
        return;
    }
    if game.has_build || is_about_uploads {
        if game.status == GameStatus::Failed {
            game.status = GameStatus::Uncompiled;
        }
        game.settle_status(enabled);
    }
}
