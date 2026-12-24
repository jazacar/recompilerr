use std::sync::Arc;

use chrono::Utc;
use tokio::sync::broadcast;

use crate::config::ServerConfig;
use crate::data::model::game::Game;
use crate::data::model::game_status::GameStatus;
use crate::data::model::job_log::JobLog;
use crate::data::model::sse_event::SseEvent;
use crate::data::repo::game_repository::GameRepository;
use crate::data::repo::settings_repository::SettingsRepository;
use crate::engine::ai::ai_provider::AiProvider;
use crate::util::app_logger;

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

    pub async fn run_discovery(&self, game_id: &str) -> Result<(Game, bool), String> {
        let mut game = self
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

        game.status = GameStatus::Searching;
        game.progress = 15;
        game.progress_label = Some("Searching projects...".to_string());
        game.phase_index = 1;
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

        let effective_model = if settings.opencode_model.trim().is_empty() {
            self.config.opencode_model.as_str()
        } else {
            settings.opencode_model.as_str()
        };

        let discovery = self
            .ai_provider
            .discover_project(
                &saved,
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
            .unwrap_or(saved);

        updated.logs.extend(discovery.logs);
        updated.updated_at = Utc::now().to_rfc3339();

        if discovery.found {
            let had_prev_build = updated.has_build;
            let prev_commit = updated.repo.as_ref().map(|r| r.commit_hash.clone());
            let new_commit = discovery.repo.as_ref().map(|r| r.commit_hash.clone());

            updated.repo = discovery.repo;
            updated.strategy = discovery.strategy;
            if !discovery.improvements.is_empty() {
                updated.improvements = discovery.improvements;
            }
            updated.update_summary = discovery.update_summary;

            if had_prev_build && prev_commit != new_commit && !settings.auto_recompile {
                updated.status = GameStatus::UpdateAvailable;
                updated.progress = 100;
                updated.progress_label = None;
                updated.phase_index = 5;
            } else {
                updated.status = GameStatus::Preparing;
                updated.progress = 30;
                updated.progress_label = Some("Analyzing build recipe...".to_string());
                updated.phase_index = 2;
            }
        } else {
            updated.status = if updated.has_build {
                GameStatus::Ready
            } else {
                GameStatus::NoProjectFound
            };
            updated.progress = if updated.has_build { 100 } else { 0 };
            updated.progress_label = None;
            updated.phase_index = if updated.has_build { 5 } else { 1 };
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

        Ok((final_game, discovery.found))
    }
}
