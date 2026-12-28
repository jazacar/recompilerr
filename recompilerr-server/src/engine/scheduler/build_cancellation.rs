//! Cancellation of queued and running builds.

use std::sync::Arc;
use std::time::Duration;

use crate::data::model::coded_error::CodedError;
use crate::data::model::game::Game;
use crate::data::model::game_status::GameStatus;
use crate::data::model::job_log::JobLog;
use crate::data::model::sse_event::SseEvent;
use crate::data::model::target_os::TargetOs;
use crate::data::model::target_os_flags::TargetOsFlags;
use crate::data::repo::repo_error::RepoError;
use crate::engine::ai::discovery_service::DiscoveryOwners;
use crate::engine::scheduler::recomp_scheduler::{QueuedJob, RecompScheduler};
use crate::engine::scheduler::running_job::RunningJob;
use crate::engine::space::disk_reservation::DiskReservation;
use crate::util::app_logger;

/// Longer than the wait for a locked database.
const CANCEL_WAIT: Duration = Duration::from_secs(30);

const CANCELLED: &str = "[Scheduler] Build cancelled by an administrator.";
const CANCELLED_WITH_WAITING: &str = "[Scheduler] Build cancelled by an administrator, \
    together with the one that was waiting for it to end.";

impl RecompScheduler {
    pub(super) fn running_job(&self, game_id: &str) -> Option<RunningJob> {
        self.running.lock().unwrap().get(game_id).cloned()
    }

    pub(super) fn register_job(&self, request: QueuedJob, space: Result<DiskReservation, String>) {
        let game_id = request.game_id.clone();
        let job = RunningJob::new(request, space);
        self.running.lock().unwrap().insert(game_id, job);
    }

    /// Cancels every build of a game: the running one, the one in the queue, and the one that a
    /// search is about to queue (`preparing`). Returns `None` if it has none. The game is already
    /// out of its working status when this returns; the processes of the build can need some seconds
    /// more, and keep the build slot until then.
    pub async fn cancel_build(self: &Arc<Self>, game_id: &str) -> Result<Option<Game>, CodedError> {
        let sched = Arc::clone(self);
        let id = game_id.to_string();
        // In its own task, so that it reaches its end even if the client goes away
        let cancelling = tokio::spawn(async move {
            let _work = sched.storage_gate.enter().await.start_work();
            sched.active_games.require(&id).await?;
            sched.cancel_all(&id).await
        });
        let has_cancelled = tokio::time::timeout(CANCEL_WAIT, cancelling)
            .await
            .map_err(|_| RepoError::Busy("the build is still being cancelled".to_string()))?
            .map_err(|e| CodedError::internal(e.to_string()))??;
        if !has_cancelled {
            return Ok(None);
        }

        app_logger::info(
            "RecompScheduler::cancel_build",
            &format!("cancelled build of game={}", game_id),
        );
        self.stored_game(game_id).await.map(Some)
    }

    async fn cancel_all(&self, game_id: &str) -> Result<bool, CodedError> {
        let enabled = self.enabled_platforms().await;
        let mut owners = self.discovery_service.lock_owners().await;
        let game = self.stored_game(game_id).await?;
        let (queued, running) = {
            let mut queue = self.queue.lock().await;
            let queued = queue.iter().any(|j| j.game_id == game_id);
            queue.retain(|j| j.game_id != game_id);
            self.space.retain_waiting(|waiting| waiting != game_id);
            self.notify_settings_changed(); // others may have been waiting for its disk space
            // A job that already left its final status has nothing to cancel
            let running = self.running_job(game_id).filter(|j| !j.settled.is_cancelled());
            if let Some(job) = &running {
                job.cancel(queued);
            }
            (queued, running)
        };
        if let Some(job) = running {
            drop(owners);
            // The running job sends its own status when it ends
            if queued {
                self.broadcast_server_status().await;
            }
            job.settled.cancelled().await;
            return Ok(true);
        }

        // `preparing` is a build that is about to be queued. The others would be stuck.
        let has_build_status = matches!(
            game.status,
            GameStatus::Queued | GameStatus::Preparing | GameStatus::Recompiling
        );
        if !queued && !has_build_status {
            return Ok(false);
        }
        // With the same lock, so that the search cannot queue its build in between
        let settled = self
            .try_settle_cancelled(&mut owners, &enabled, game_id, None, Some(CANCELLED))
            .await;
        drop(owners);
        if settled.is_err() {
            self.settle_cancelled(game_id, None, Some(CANCELLED)).await;
        }
        if queued || game.status == GameStatus::Queued {
            self.broadcast_server_status().await;
        }
        Ok(true)
    }

    pub(super) async fn stored_game(&self, game_id: &str) -> Result<Game, CodedError> {
        self.game_repo
            .find_by_id(game_id)
            .await?
            .ok_or_else(|| RepoError::GameNotFound(format!("game {} not found", game_id)).into())
    }

    pub(super) async fn finish_cancelled_job(&self, job: &RunningJob) {
        let game_id = &job.request.game_id;
        let note = if job.is_waiting_cancelled() {
            CANCELLED_WITH_WAITING
        } else {
            CANCELLED
        };
        job.wait_for_saves().await; // or one could store the working status again
        // Before the processes stop, so that a restart meanwhile does not resume the job
        self.settle_cancelled(game_id, Some(job), Some(note)).await;
        job.wait_for_work().await;
        if let Some(package) = job.take_package() {
            if let Err(err) = self.cloud_packages.discard(&package).await {
                app_logger::warn("RecompScheduler::finish_cancelled_job", &format!("{package}: {err}"));
            }
        }
        // Again, for a package that was just finished, and to correct a late progress event
        self.settle_cancelled(game_id, Some(job), None).await;
    }

    async fn settle_cancelled(&self, game_id: &str, job: Option<&RunningJob>, note: Option<&str>) {
        loop {
            let enabled = self.enabled_platforms().await;
            let mut owners = self.discovery_service.lock_owners().await;
            let settled = self
                .try_settle_cancelled(&mut owners, &enabled, game_id, job, note)
                .await;
            drop(owners);
            let Err(err) = settled else {
                return;
            };
            if !matches!(err, RepoError::Busy(_)) {
                app_logger::error(
                    "RecompScheduler::settle_cancelled",
                    &format!("could not save game={}: {}", game_id, err),
                );
                return;
            }
            app_logger::warn(
                "RecompScheduler::settle_cancelled",
                &format!("game={} not saved yet, will retry: {}", game_id, err),
            );
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    /// Takes the game out of its working status, unless a newer request or search has it, and
    /// includes the platforms that the job finished.
    async fn try_settle_cancelled(
        &self,
        owners: &mut DiscoveryOwners,
        enabled: &TargetOsFlags,
        game_id: &str,
        job: Option<&RunningJob>,
        note: Option<&str>,
    ) -> Result<(), RepoError> {
        if !job.is_some_and(|j| j.is_released()) {
            owners.remove(game_id); // a search of the job must not change the status any more
        }
        let in_use = owners.contains_key(game_id)
            || self.queue.lock().await.iter().any(|j| j.game_id == game_id);

        let builds = self.artifact_repo.list_by_game(game_id).await?;
        let settled = self
            .game_repo
            .update(game_id, &mut |game| {
                game.builds = builds.clone();
                let mut changed = include_current_builds(game);
                if game.status.is_working() && !in_use {
                    game.settle_status(enabled);
                    if game.status == GameStatus::Ready {
                        game.update_summary = None;
                    }
                    changed = true;
                }
                if let Some(note) = note {
                    JobLog::append_capped(&mut game.logs, [JobLog::now("warn", note)]);
                    changed = true;
                }
                changed
            })
            .await?;
        if let Some(game) = settled {
            let _ = self.sse_tx.send(SseEvent::GameUpdated(Box::new(game)));
        }
        // Only now: a restart would queue again a working game, even without its job
        if !in_use {
            self.forget_job(game_id).await;
        }
        if let Some(job) = job {
            job.set_released();
        }
        Ok(())
    }
}

/// A job saves these fields at its end, which a cancelled one does not reach. It does not know the
/// builds whose upload ended meanwhile either. True if one was missing.
pub(super) fn include_current_builds(game: &mut Game) -> bool {
    let current = || game.builds.iter().filter(|b| b.is_current);
    let Some(latest) = current().max_by(|a, b| a.created_at.cmp(&b.created_at)).cloned() else {
        return false;
    };
    let missing: Vec<TargetOs> = current().map(|b| b.target_os).filter(|os| !game.os_ready.get_os(*os)).collect();
    for target_os in &missing {
        game.os_ready.set_os(*target_os, true);
    }
    if game.has_build && game.latest_build_at.as_deref() >= Some(latest.created_at.as_str()) {
        return !missing.is_empty();
    }
    game.has_build = true;
    game.latest_build_size_bytes = latest.size_bytes;
    game.latest_build_at = Some(latest.created_at);
    true
}
