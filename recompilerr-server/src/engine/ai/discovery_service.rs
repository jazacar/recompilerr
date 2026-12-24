use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use tokio::sync::broadcast;

use crate::config::ServerConfig;
use crate::data::model::game::{is_same_commit, Game};
use crate::data::model::game_status::GameStatus;
use crate::data::model::job_log::JobLog;
use crate::data::model::sse_event::SseEvent;
use crate::data::repo::game_repository::GameRepository;
use crate::data::repo::settings_repository::SettingsRepository;
use crate::engine::ai::ai_provider::AiProvider;
use crate::util::app_logger;

const RESTORE_ATTEMPTS: u32 = 5;

/// What the caller does with a game once discovery has found its project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscoveryFollowUp {
    /// Nothing: the game ends in a stable status.
    None,
    /// Build it.
    Build,
    /// Build it only if it already has a build and the project has a newer commit.
    BuildIfUpdated,
}

#[derive(Debug, Clone)]
pub struct DiscoveryOutcome {
    pub game: Game,
    pub found: bool,
    /// The game waits in `preparing` for the caller to queue its build.
    pub build_requested: bool,
}

pub struct DiscoveryService {
    config: Arc<ServerConfig>,
    game_repo: Arc<dyn GameRepository>,
    settings_repo: Arc<dyn SettingsRepository>,
    ai_provider: Arc<dyn AiProvider>,
    sse_tx: broadcast::Sender<SseEvent>,
}

impl DiscoveryService {
    pub fn new(
        config: Arc<ServerConfig>,
        game_repo: Arc<dyn GameRepository>,
        settings_repo: Arc<dyn SettingsRepository>,
        ai_provider: Arc<dyn AiProvider>,
        sse_tx: broadcast::Sender<SseEvent>,
    ) -> Self {
        Self {
            config,
            game_repo,
            settings_repo,
            ai_provider,
            sse_tx,
        }
    }

    pub async fn run_discovery(
        &self,
        game_id: &str,
        follow_up: DiscoveryFollowUp,
    ) -> Result<DiscoveryOutcome, String> {
        let (_, previous) = self.begin(game_id).await?;
        self.finish(&previous, follow_up).await
    }

    /// Marks the game as `searching`. Returns it, and how it was before.
    pub async fn begin(&self, game_id: &str) -> Result<(Game, Game), String> {
        let previous = self
            .game_repo
            .find_by_id(game_id)
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("game {} not found", game_id))?;

        let mut game = previous.clone();
        game.status = GameStatus::Searching;
        game.progress = 15;
        game.progress_label = Some("Searching projects...".to_string());
        game.phase_index = 1;
        game.queue_position = None;
        game.error_diagnosis = None;
        game.updated_at = Utc::now().to_rfc3339();
        game.logs.push(JobLog::now(
            "info",
            format!(
                "[{}] Starting discovery scan for {} ({})",
                self.ai_provider.name(),
                game.title,
                game.title_id
            ),
        ));

        let saved = self.game_repo.upsert(&game).await.map_err(|e| e.to_string())?;
        let _ = self.sse_tx.send(SseEvent::GameUpdated(Box::new(saved.clone())));
        Ok((saved, previous))
    }

    /// Runs the discovery started by `begin`. If it fails, the game goes back to `previous`.
    pub async fn finish(
        &self,
        previous: &Game,
        follow_up: DiscoveryFollowUp,
    ) -> Result<DiscoveryOutcome, String> {
        let result = self.discover(&previous.id, follow_up).await;
        if let Err(err) = &result {
            self.restore(previous, err).await;
        }
        result
    }

    async fn discover(
        &self,
        game_id: &str,
        follow_up: DiscoveryFollowUp,
    ) -> Result<DiscoveryOutcome, String> {
        let game = self
            .game_repo
            .find_by_id(game_id)
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("game {} not found", game_id))?;

        let settings = self
            .settings_repo
            .get_settings()
            .await
            .map_err(|e| e.to_string())?;

        let effective_model = if settings.opencode_model.trim().is_empty() {
            self.config.opencode_model.as_str()
        } else {
            settings.opencode_model.as_str()
        };

        let discovery = self
            .ai_provider
            .discover_project(
                &game,
                settings.opencode_token_raw.as_deref(),
                Some(effective_model),
                settings.github_token_raw.as_deref(),
                self.config.simulate_pipeline,
            )
            .await?;

        let mut updated = self
            .game_repo
            .find_by_id(game_id)
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("game {} not found", game_id))?;

        // If the status changed meanwhile, a build job or another discovery owns it now.
        let owns_status = updated.status == GameStatus::Searching;
        let has_job = matches!(
            updated.status,
            GameStatus::Queued | GameStatus::Recompiling
        );
        let mut build_requested = false;

        updated.logs.extend(discovery.logs);
        updated.updated_at = Utc::now().to_rfc3339();

        if discovery.found {
            let built_commit = updated
                .current_build_commit()
                .or(updated.repo.as_ref().map(|r| r.commit_hash.as_str()))
                .unwrap_or("")
                .to_string();
            let new_commit = discovery
                .repo
                .as_ref()
                .map(|r| r.commit_hash.clone())
                .unwrap_or_default();
            let outdated = updated.has_build && !is_same_commit(&built_commit, &new_commit);

            updated.repo = discovery.repo;
            updated.strategy = discovery.strategy;
            if !discovery.improvements.is_empty() {
                updated.improvements = discovery.improvements;
            }
            updated.update_summary = discovery.update_summary;

            build_requested = !has_job
                && match follow_up {
                    DiscoveryFollowUp::None => false,
                    DiscoveryFollowUp::Build => true,
                    DiscoveryFollowUp::BuildIfUpdated => outdated,
                };

            if owns_status {
                if build_requested {
                    updated.status = GameStatus::Preparing;
                    updated.progress = 30;
                    updated.progress_label = Some("Analyzing build recipe...".to_string());
                    updated.phase_index = 2;
                } else {
                    updated.settle_status();
                    if outdated {
                        updated.status = GameStatus::UpdateAvailable;
                    }
                }
            }
        } else {
            if owns_status {
                updated.settle_status();
                if !updated.has_build {
                    updated.status = GameStatus::NoProjectFound;
                    updated.phase_index = 1;
                }
            }
            if let Some(repo) = updated.repo.as_mut() {
                repo.last_check_at = Some(updated.updated_at.clone());
            }
            if !discovery.improvements.is_empty() {
                updated.improvements = discovery.improvements;
            }
        }

        let final_game = self
            .game_repo
            .upsert(&updated)
            .await
            .map_err(|e| e.to_string())?;
        let _ = self
            .sse_tx
            .send(SseEvent::GameUpdated(Box::new(final_game.clone())));

        app_logger::info(
            "DiscoveryService::run_discovery",
            &format!(
                "game={} found={} status={}",
                final_game.id,
                discovery.found,
                final_game.status.as_str()
            ),
        );

        Ok(DiscoveryOutcome {
            game: final_game,
            found: discovery.found,
            build_requested,
        })
    }

    async fn restore(&self, previous: &Game, err: &str) {
        self.release_status(&previous.id, |game| {
            if game.status != GameStatus::Searching {
                return false;
            }
            if matches!(
                previous.status,
                GameStatus::Searching | GameStatus::Preparing
            ) {
                game.settle_status();
            } else {
                game.status = previous.status;
                game.progress = previous.progress;
                game.progress_label = previous.progress_label.clone();
                game.phase_index = previous.phase_index;
                game.queue_position = previous.queue_position;
                game.error_diagnosis = previous.error_diagnosis.clone();
            }
            game.logs.push(JobLog::now(
                "error",
                format!("[Discovery] Search failed: {}", err),
            ));
            true
        })
        .await;
    }

    /// Takes a game out of a working status that no job will finish. `change` returns false to
    /// leave the game as it is. A busy database is retried, or the game would stay stuck.
    pub async fn release_status(&self, game_id: &str, change: impl Fn(&mut Game) -> bool) {
        for attempt in 1..=RESTORE_ATTEMPTS {
            let error = match self.game_repo.find_by_id(game_id).await {
                Ok(None) => return,
                Ok(Some(mut game)) => {
                    if !change(&mut game) {
                        return;
                    }
                    game.updated_at = Utc::now().to_rfc3339();
                    match self.game_repo.upsert(&game).await {
                        Ok(saved) => {
                            let _ = self.sse_tx.send(SseEvent::GameUpdated(Box::new(saved)));
                            return;
                        }
                        Err(e) => e,
                    }
                }
                Err(e) => e,
            };
            app_logger::error(
                "DiscoveryService::release_status",
                &format!(
                    "attempt {}/{} failed for game={}: {}",
                    attempt, RESTORE_ATTEMPTS, game_id, error
                ),
            );
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }
}
