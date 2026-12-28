//! Deletion of one build by an administrator. Its game, its ROM and its other builds stay.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use tokio::task::JoinHandle;

use crate::data::model::build_artifact::BuildArtifact;
use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::game::Game;
use crate::data::model::game_status::GameStatus;
use crate::data::model::job_log::JobLog;
use crate::data::model::sse_event::SseEvent;
use crate::data::model::target_os_flags::TargetOsFlags;
use crate::engine::cloud::cloud_path::is_cloud_uri;
use crate::engine::scheduler::recomp_scheduler::RecompScheduler;
use crate::engine::scheduler::waiting_uploads::show_waiting;
use crate::util::app_logger;

/// How long the answer waits for the file in the cloud. A large one can take minutes
const CLOUD_FILE_WAIT: Duration = Duration::from_secs(3);

impl RecompScheduler {
    /// Deletes a build with its file. The one of the cloud can still be there when this returns: then
    /// the server goes on with it, and tries again later if it fails.
    pub async fn delete_build(self: &Arc<Self>, game_id: &str, id: &str) -> Result<Game, CodedError> {
        let sched = Arc::clone(self);
        let (game_id, id) = (game_id.to_string(), id.to_string());
        // To the end, also if the client leaves
        let (game, cloud_file) =
            tokio::spawn(async move { sched.delete_build_and_start_file(&game_id, &id).await })
                .await
                .map_err(|err| CodedError::internal(format!("the deletion of the build failed: {err}")))??;
        if let Some(cloud_file) = cloud_file {
            let _ = tokio::time::timeout(CLOUD_FILE_WAIT, cloud_file).await;
        }
        Ok(game)
    }

    /// The task deletes the file of the build in the cloud.
    async fn delete_build_and_start_file(
        &self,
        game_id: &str,
        id: &str,
    ) -> Result<(Game, Option<JoinHandle<()>>), CodedError> {
        let work = self.storage_gate.enter().await.start_work();
        // No upload ends meanwhile, and no other deletion of a build runs
        let library = self.cloud_packages.hold_library().await;
        // No search or job of the game can start while these are locked
        let owners = self.discovery_service.lock_owners().await;
        let game = self.active_games.require(game_id).await?;
        let build = self.artifact_repo.find_by_id(id).await?.filter(|build| build.game_id == game_id);
        let build = build.ok_or_else(build_not_found)?;
        // A job has its own copy of what is built, and would store it again
        if game.status.is_working() || self.has_unfinished_job(game_id).await {
            return Err(CodedError::new(
                ErrorCode::GameBusy,
                "the game is being searched or built: wait for it, or cancel it, before deleting a build",
            ));
        }
        let deleting = self.build_uses.delete(id).ok_or_else(|| {
            CodedError::new(ErrorCode::BuildInUse, "the build is being exported: wait for the export to end")
        })?;

        let settings = self.settings_repo.get_settings().await?;
        // Its package can still be written down after its upload, and would be uploaded again
        library.discard_build(id).await?;
        let cloud_files = Some(build.file_path.clone()).filter(|path| is_cloud_uri(path));
        let deletion = self.cloud_deletions.start_files(cloud_files.into_iter().collect()).await?;
        let deleted = self
            .game_repo
            .delete_build(game_id, id, &mut |game| {
                show_deleted(game, &build, &settings.target_os);
                true
            })
            .await;
        let game = match deleted {
            Ok(game) => game,
            Err(err) => {
                deletion.abandon().await;
                return Err(err.into());
            }
        };
        drop((deleting, owners, library));
        // Deleted meanwhile by the retention, which also deletes its file
        let game = game.ok_or_else(build_not_found)?;

        let cloud_file = if is_cloud_uri(&build.file_path) {
            Some(tokio::spawn(async move {
                deletion.run(&settings.cloud).await;
                // Until here, the provider stays connected
                drop(work);
            }))
        } else {
            self.delete_local_build(&build.file_path).await;
            None
        };
        self.delete_old_full_logs(game_id).await;
        let _ = self.sse_tx.send(SseEvent::GameUpdated(Box::new(game.clone())));
        self.broadcast_server_status().await;
        self.notify_settings_changed(); // builds can have been waiting for its disk space
        app_logger::info("RecompScheduler::delete_build", &format!("deleted build={id} of game={game_id}"));
        Ok((game, cloud_file))
    }

    /// A job that saved its result only cleans its work folder. A cancelled one is released before its
    /// processes stop, so it counts until its end.
    async fn has_unfinished_job(&self, game_id: &str) -> bool {
        // A job goes from the queue to `running` with the queue locked
        let queue = self.queue.lock().await;
        queue.iter().any(|job| job.game_id == game_id)
            || self.running_job(game_id).is_some_and(|job| !job.settled.is_cancelled() || job.is_released())
    }

    /// Leaves the file if something uses it, if that is not known, or if it is not in the folder of the
    /// builds.
    async fn delete_local_build(&self, file_path: &str) {
        let is_used = match self.artifact_repo.uses_file(file_path).await {
            Ok(false) => self.game_repo.uses_rom(file_path).await,
            other => other,
        };
        let result = match is_used {
            Ok(false) if is_inside(Path::new(file_path), &self.config.builds_dir) => {
                match std::fs::remove_file(file_path) {
                    Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err.to_string()),
                    _ => Ok(()),
                }
            }
            Ok(false) => Err("it is not in the folder of the builds".to_string()),
            Ok(true) => Err("it is in use".to_string()),
            Err(err) => Err(err.to_string()),
        };
        if let Err(reason) = result {
            app_logger::warn("RecompScheduler::delete_local_build", &format!("kept {file_path}: {reason}"));
        }
    }
}

fn build_not_found() -> CodedError {
    CodedError::new(ErrorCode::BuildNotFound, "the game has no such build")
}

fn is_inside(file: &Path, folder: &Path) -> bool {
    let parent = file.parent().and_then(|parent| parent.canonicalize().ok());
    parent.zip(folder.canonicalize().ok()).is_some_and(|(parent, folder)| parent.starts_with(folder))
}

/// What a game without a job shows once `deleted` is no longer in `game.builds`.
fn show_deleted(game: &mut Game, deleted: &BuildArtifact, enabled: &TargetOsFlags) {
    let line = format!(
        "[Admin] Deleted the {} build {} ({}).",
        deleted.target_os.short_label(),
        deleted.file_name,
        deleted.version
    );
    JobLog::append_capped(&mut game.logs, [JobLog::now("info", line)]);
    game.forget_build(deleted);
    if let Some(size_bytes) = game.pending_uploads.first().map(|p| p.size_bytes).filter(|_| !game.has_build) {
        show_waiting(game, size_bytes, enabled);
        return;
    }
    // The last job failed, and that is still true
    if game.status == GameStatus::Failed {
        return;
    }
    if !game.has_build {
        game.error_diagnosis = None; // of a job that built only some platforms
    }
    game.settle_status(enabled);
    if game.status != GameStatus::UpdateAvailable {
        game.update_summary = None;
    }
}
