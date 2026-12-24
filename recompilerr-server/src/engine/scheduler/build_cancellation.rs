//! Cancellation of queued and running builds.

use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;

use crate::data::model::game::Game;
use crate::data::model::game_status::GameStatus;
use crate::data::model::job_log::JobLog;
use crate::data::model::sse_event::SseEvent;
use crate::data::model::target_os::TargetOs;
use crate::data::repo::repo_error::RepoError;
use crate::engine::scheduler::recomp_scheduler::{QueuedJob, RecompScheduler};
use crate::engine::scheduler::running_job::RunningJob;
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

    pub(super) fn register_job(&self, request: QueuedJob) {
        let game_id = request.game_id.clone();
        let job = RunningJob::new(request);
        self.running.lock().unwrap().insert(game_id, job);
    }

    /// Cancels every build of a game: the running one and the one in the queue. Returns `None` if
    /// it has none. The game is already out of its working status when this returns; the processes
    /// of the build can need some seconds more, and keep the build slot until then.
    pub async fn cancel_build(self: &Arc<Self>, game_id: &str) -> Result<Option<Game>, String> {
        let (has_waiting, running) = {
            let _owners = self.discovery_service.lock_owners().await;
            let game = self.stored_game(game_id).await?;
            let mut queue = self.queue.lock().await;
            let queued = queue.iter().any(|j| j.game_id == game_id);
            queue.retain(|j| j.game_id != game_id);
            // A job that already left its final status has nothing to cancel
            let running = self.running_job(game_id).filter(|j| !j.settled.is_cancelled());
            if let Some(job) = &running {
                job.cancel(queued);
            }
            // Without a job, the status would stay like that forever
            let is_stuck = matches!(game.status, GameStatus::Queued | GameStatus::Recompiling);
            (queued || is_stuck, running)
        };
        if !has_waiting && running.is_none() {
            return Ok(None);
        }

        let settled = async {
            if let Some(job) = running {
                job.settled.cancelled().await;
            } else {
                let sched = Arc::clone(self);
                let id = game_id.to_string();
                let _ = tokio::spawn(async move {
                    sched.settle_cancelled(&id, None, Some(CANCELLED)).await;
                })
                .await;
            }
        };
        tokio::time::timeout(CANCEL_WAIT, settled)
            .await
            .map_err(|_| {
                RepoError::Busy("the build is still being cancelled".to_string()).to_string()
            })?;

        app_logger::info(
            "RecompScheduler::cancel_build",
            &format!("cancelled build of game={}", game_id),
        );
        self.broadcast_server_status().await;
        self.stored_game(game_id).await.map(Some)
    }

    async fn stored_game(&self, game_id: &str) -> Result<Game, String> {
        self.game_repo
            .find_by_id(game_id)
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("game {} not found", game_id))
    }

    pub(super) async fn finish_cancelled_job(&self, job: &RunningJob) {
        let game_id = &job.request.game_id;
        let note = if job.is_waiting_cancelled() {
            CANCELLED_WITH_WAITING
        } else {
            CANCELLED
        };
        // First of all, so that a restart while the processes stop does not resume the job
        self.settle_cancelled(game_id, Some(job), Some(note)).await;
        job.wait_for_work().await;
        // Again, for a write or a finished package that was on its way
        self.settle_cancelled(game_id, Some(job), None).await;
    }

    async fn settle_cancelled(&self, game_id: &str, job: Option<&RunningJob>, note: Option<&str>) {
        while let Err(err) = self.try_settle_cancelled(game_id, job, note).await {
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
        game_id: &str,
        job: Option<&RunningJob>,
        note: Option<&str>,
    ) -> Result<(), RepoError> {
        let enabled = self.enabled_platforms().await;
        let mut owners = self.discovery_service.lock_owners().await;
        if !job.is_some_and(|j| j.is_released()) {
            owners.remove(game_id); // a search of the job must not change the status any more
        }
        let in_use = owners.contains_key(game_id)
            || self.queue.lock().await.iter().any(|j| j.game_id == game_id);

        if let Some(mut game) = self.game_repo.find_by_id(game_id).await? {
            game.builds = self.artifact_repo.list_by_game(game_id).await?;
            let mut changed = include_current_builds(&mut game);
            if game.status.is_working() && !in_use {
                game.settle_status(&enabled);
                if game.status == GameStatus::Ready {
                    game.update_summary = None;
                }
                changed = true;
            }
            if let Some(note) = note {
                game.logs.push(JobLog::now("warn", note));
                changed = true;
            }
            if changed {
                game.updated_at = Utc::now().to_rfc3339();
                if let Some(saved) = self.game_repo.update_build_state(&game).await? {
                    let _ = self.sse_tx.send(SseEvent::GameUpdated(Box::new(saved)));
                }
            }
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

/// A job saves these fields at its end, which a cancelled one does not reach.
fn include_current_builds(game: &mut Game) -> bool {
    let current = || game.builds.iter().filter(|b| b.is_current);
    let Some(latest) = current().max_by(|a, b| a.created_at.cmp(&b.created_at)).cloned() else {
        return false;
    };
    if game.has_build && game.latest_build_at.as_deref() >= Some(latest.created_at.as_str()) {
        return false;
    }
    let platforms: Vec<TargetOs> = current().map(|b| b.target_os).collect();
    for target_os in platforms {
        game.os_ready.set_os(target_os, true);
    }
    game.has_build = true;
    game.latest_build_size_bytes = latest.size_bytes;
    game.latest_build_at = Some(latest.created_at);
    true
}
