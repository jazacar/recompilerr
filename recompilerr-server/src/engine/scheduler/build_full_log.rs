//! Complete log of each build job, for administrators.

use std::sync::Arc;

use crate::data::model::app_settings::AppSettings;
use crate::engine::builder::build_log::BuildLog;
use crate::engine::scheduler::recomp_scheduler::RecompScheduler;
use crate::engine::scheduler::running_job::RunningJob;
use crate::util::secret_redactor::SecretRedactor;

impl RecompScheduler {
    pub(super) fn start_full_log(
        &self,
        job: &RunningJob,
        settings: &AppSettings,
        resolved_ai_key: Option<&str>,
    ) -> Arc<BuildLog> {
        let cloud = &settings.cloud;
        let mut redactor = SecretRedactor::new([
            Some(self.config.jwt_secret.as_str()),
            settings.opencode_token_raw.as_deref(),
            settings.ai.api_key_raw.as_deref(),
            resolved_ai_key,
            settings.github_token_raw.as_deref(),
            cloud.client_secret_raw.as_deref(),
            cloud.refresh_token_raw.as_deref(),
            cloud.zip_password_raw.as_deref(),
        ]);
        redactor.add_key_files(&self.config.keys_dir());
        let create = || Arc::new(self.config.build_logs().create(&job.request.game_id, redactor));
        Arc::clone(job.full_log.get_or_init(create))
    }

    /// Writes how the job ended, or removes the log if the game was deleted.
    pub(super) async fn finish_full_log(&self, job: &RunningJob) {
        let Some(log) = job.full_log.get() else {
            return;
        };
        let game_id = &job.request.game_id;
        let game = match self.game_repo.find_by_id(game_id).await {
            Ok(Some(game)) => game,
            Ok(None) => {
                // Deleted during the job, maybe before the log was created
                self.config.build_logs().delete_game(game_id);
                return;
            }
            Err(_) => return,
        };
        let end = if job.cancel.is_cancelled() { "cancelled" } else { game.status.as_str() };
        let diagnosis = game.error_diagnosis.unwrap_or_default();
        log.write("info", format!("[Scheduler] End of the job: {}. {}", end, diagnosis).trim_end())
            .await;
    }

    pub(super) async fn delete_old_full_logs(&self, game_id: &str) {
        if let Ok(remaining) = self.artifact_repo.list_by_game(game_id).await {
            self.config.build_logs().delete_older_than_builds(game_id, &remaining);
        }
    }
}
