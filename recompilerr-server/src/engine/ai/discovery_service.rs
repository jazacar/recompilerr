use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use tokio::sync::{broadcast, Mutex, MutexGuard};

use crate::config::ServerConfig;
use crate::data::model::coded_error::CodedError;
use crate::data::model::game::Game;
use crate::data::model::game_status::GameStatus;
use crate::data::model::job_log::JobLog;
use crate::data::model::sse_event::SseEvent;
use crate::data::model::target_os_flags::TargetOsFlags;
use crate::data::repo::game_repository::GameRepository;
use crate::data::repo::repo_error::RepoError;
use crate::data::repo::settings_repository::SettingsRepository;
use crate::engine::ai::ai_provider::{AiProvider, DiscoveryResult};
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
    /// Nothing to queue: a running build job asked for the project and goes on by itself.
    ContinueJob,
}

/// A discovery that `begin` started and `finish` has to end.
#[derive(Debug)]
pub struct DiscoveryRun {
    id: u64,
    previous: Game,
    follow_up: DiscoveryFollowUp,
}

/// The discovery that owns the status of each game, by game id.
pub type DiscoveryOwners = HashMap<String, u64>;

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
    owners: Mutex<DiscoveryOwners>,
    next_run_id: AtomicU64,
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
            owners: Mutex::new(HashMap::new()),
            next_run_id: AtomicU64::new(1),
        }
    }

    /// Hold it to read a game and save a new status, so that no discovery does the same in between.
    /// Removing the game from it takes the status away from the discovery that is running.
    pub async fn lock_owners(&self) -> MutexGuard<'_, DiscoveryOwners> {
        self.owners.lock().await
    }

    pub async fn run_discovery(
        &self,
        game_id: &str,
        follow_up: DiscoveryFollowUp,
    ) -> Result<DiscoveryOutcome, String> {
        match self.begin(game_id, follow_up).await? {
            (_, Some(run)) => self.finish(run).await,
            (game, None) => Ok(DiscoveryOutcome {
                game,
                found: false,
                build_requested: false,
            }),
        }
    }

    /// Marks the game as `searching` and returns it. If a job or another discovery is working on
    /// it, returns it unchanged and without a run, unless it is that job who asks.
    pub async fn begin(
        &self,
        game_id: &str,
        follow_up: DiscoveryFollowUp,
    ) -> Result<(Game, Option<DiscoveryRun>), CodedError> {
        let mut owners = self.owners.lock().await;
        let mut previous = None;
        let saved = self
            .game_repo
            .update(game_id, &mut |game| {
                if game.status.is_working() && follow_up != DiscoveryFollowUp::ContinueJob {
                    return false;
                }
                previous = Some(game.clone());
                game.status = GameStatus::Searching;
                game.progress = 15;
                game.progress_label = Some("Searching projects...".to_string());
                game.phase_index = 1;
                game.queue_position = None;
                game.error_diagnosis = None;
                game.logs.push(JobLog::now(
                    "info",
                    format!(
                        "[{}] Starting discovery scan for {} ({})",
                        self.ai_provider.name(),
                        game.title,
                        game.title_id
                    ),
                ));
                true
            })
            .await?
            .ok_or_else(|| RepoError::GameNotFound(format!("game {} not found", game_id)))?;
        let Some(previous) = previous else {
            return Ok((saved, None));
        };
        let _ = self.sse_tx.send(SseEvent::GameUpdated(Box::new(saved.clone())));
        let id = self.next_run_id.fetch_add(1, Ordering::Relaxed);
        owners.insert(game_id.to_string(), id);
        let run = DiscoveryRun {
            id,
            previous,
            follow_up,
        };
        Ok((saved, Some(run)))
    }

    /// Runs the discovery started by `begin`. If it fails, the game goes back to how it was.
    pub async fn finish(&self, run: DiscoveryRun) -> Result<DiscoveryOutcome, String> {
        let result = self.discover(&run).await;
        if let Err(err) = &result {
            self.restore(&run, err).await;
        }
        let mut owners = self.owners.lock().await;
        if owners.get(&run.previous.id) == Some(&run.id) {
            owners.remove(&run.previous.id);
        }
        result
    }

    async fn discover(&self, run: &DiscoveryRun) -> Result<DiscoveryOutcome, String> {
        let game_id = run.previous.id.as_str();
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

        let owners = self.owners.lock().await;
        // Otherwise a job was queued meanwhile, and it may even have ended: the game is not ours to
        // change
        let is_owner = owners.get(game_id) == Some(&run.id);
        let final_game = if is_owner {
            self.game_repo
                .update(game_id, &mut |game| {
                    apply_discovery(game, &discovery, run.follow_up, &settings.target_os);
                    true
                })
                .await
        } else {
            self.game_repo.find_by_id(game_id).await
        }
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("game {} not found", game_id))?;
        if !is_owner {
            let mut game = final_game;
            apply_discovery(&mut game, &discovery, run.follow_up, &settings.target_os);
            return Ok(DiscoveryOutcome {
                game,
                found: discovery.found,
                build_requested: false,
            });
        }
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

        let build_requested = final_game.status == GameStatus::Preparing
            && run.follow_up != DiscoveryFollowUp::ContinueJob;
        Ok(DiscoveryOutcome {
            game: final_game,
            found: discovery.found,
            build_requested,
        })
    }

    async fn restore(&self, run: &DiscoveryRun, err: &str) {
        let previous = &run.previous;
        self.change_status(&previous.id, Some(run.id), |game| {
            game.status = previous.status;
            game.progress = previous.progress;
            game.progress_label = previous.progress_label.clone();
            game.phase_index = previous.phase_index;
            game.queue_position = previous.queue_position;
            game.error_diagnosis = previous.error_diagnosis.clone();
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
    pub async fn release_status(&self, game_id: &str, change: impl Fn(&mut Game) -> bool + Send + Sync) {
        self.change_status(game_id, None, change).await;
    }

    /// With `only_if_owner`, does nothing once that discovery no longer owns the status.
    async fn change_status(
        &self,
        game_id: &str,
        only_if_owner: Option<u64>,
        change: impl Fn(&mut Game) -> bool + Send + Sync,
    ) {
        for attempt in 1..=RESTORE_ATTEMPTS {
            let owners = self.owners.lock().await;
            if only_if_owner.is_some() && owners.get(game_id).copied() != only_if_owner {
                return;
            }
            let mut changed = false;
            let result = self
                .game_repo
                .update(game_id, &mut |game| {
                    changed = change(game);
                    changed
                })
                .await;
            let error = match result {
                Ok(Some(saved)) if changed => {
                    let _ = self.sse_tx.send(SseEvent::GameUpdated(Box::new(saved)));
                    return;
                }
                Ok(_) => return,
                Err(e) => e,
            };
            drop(owners);
            app_logger::error(
                "DiscoveryService::release_status",
                &format!(
                    "attempt {}/{} failed for game={}: {}",
                    attempt, RESTORE_ATTEMPTS, game_id, error
                ),
            );
            if attempt < RESTORE_ATTEMPTS {
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    }
}

fn apply_discovery(
    game: &mut Game,
    discovery: &DiscoveryResult,
    follow_up: DiscoveryFollowUp,
    enabled: &TargetOsFlags,
) {
    game.logs.extend(discovery.logs.iter().cloned());
    let now = Utc::now().to_rfc3339();
    game.last_search_at = Some(now.clone());
    if !discovery.improvements.is_empty() {
        game.improvements = discovery.improvements.clone();
    }
    if !discovery.found {
        game.settle_status(enabled);
        if !game.has_build {
            game.status = GameStatus::NoProjectFound;
            game.phase_index = 1;
        }
        if let Some(repo) = game.repo.as_mut() {
            repo.last_check_at = Some(now);
        }
        return;
    }

    game.repo = discovery.repo.clone();
    game.strategy = discovery.strategy.clone();
    game.update_summary = discovery.update_summary.clone();
    let will_build = match follow_up {
        DiscoveryFollowUp::None => false,
        DiscoveryFollowUp::Build | DiscoveryFollowUp::ContinueJob => true,
        DiscoveryFollowUp::BuildIfUpdated => game.is_build_outdated(enabled),
    };
    if will_build {
        game.status = GameStatus::Preparing;
        game.progress = 30;
        game.progress_label = Some("Analyzing build recipe...".to_string());
        game.phase_index = 2;
    } else {
        game.settle_status(enabled);
    }
}
