use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use tokio::sync::{broadcast, mpsc, Mutex, MutexGuard};

use crate::config::ServerConfig;
use crate::data::model::coded_error::CodedError;
use crate::data::model::game::{
    is_placeholder_version, is_real_commit_hash, is_same_commit, normalize_repo_identity, Game,
};
use crate::data::model::game_repo_info::GameRepoInfo;
use crate::data::model::game_status::GameStatus;
use crate::data::model::job_log::JobLog;
use crate::data::model::platform_repo_assignment::PlatformRepoAssignment;
use crate::data::model::platform_repo_status::PlatformRepoStatus;
use crate::data::model::project_candidate::ProjectCandidate;
use crate::data::model::sse_event::SseEvent;
use crate::data::model::target_os::TargetOs;
use crate::data::model::target_os_flags::TargetOsFlags;
use crate::data::model::upstream_project_metadata::UpstreamProjectMetadata;
use crate::data::repo::game_repository::GameRepository;
use crate::data::repo::repo_error::RepoError;
use crate::data::repo::settings_repository::SettingsRepository;
use crate::data::repo::user_ai_settings_repository::UserAiSettingsRepository;
use crate::engine::ai::ai_provider::{AiProvider, DiscoveryResult};
use crate::engine::ai::ai_runtime_config::AiRuntimeConfig;
use crate::engine::ai::upstream_enrichment::{
    build_simulated_upstream_metadata, UpstreamEnrichmentService,
};
use crate::engine::console::console_registry::other_console_warning;
use crate::util::app_logger;

const RESTORE_ATTEMPTS: u32 = 5;
/// Refused projects that a game remembers although its last search did not list them.
const MAX_REMEMBERED_REFUSALS: usize = 20;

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
    requested_by_user_id: Option<String>,
    /// Searches only for these platforms, and the others keep their project. `None` is every enabled
    /// platform.
    platforms: Option<Vec<TargetOs>>,
}

/// The discovery that owns the status of each game, by game id.
pub type DiscoveryOwners = HashMap<String, u64>;

#[derive(Debug, Clone)]
pub struct DiscoveryOutcome {
    pub game: Game,
    pub found: bool,
    /// True when at least one discovered project can be built in this server container.
    pub viable: bool,
    /// The game waits in `preparing` for the caller to queue its build.
    pub build_requested: bool,
}

pub struct DiscoveryService {
    config: Arc<ServerConfig>,
    game_repo: Arc<dyn GameRepository>,
    settings_repo: Arc<dyn SettingsRepository>,
    user_ai_repo: Arc<dyn UserAiSettingsRepository>,
    ai_provider: Arc<dyn AiProvider>,
    enrichment: Arc<UpstreamEnrichmentService>,
    sse_tx: broadcast::Sender<SseEvent>,
    owners: Mutex<DiscoveryOwners>,
    next_run_id: AtomicU64,
}

impl DiscoveryService {
    pub fn new(
        config: Arc<ServerConfig>,
        game_repo: Arc<dyn GameRepository>,
        settings_repo: Arc<dyn SettingsRepository>,
        user_ai_repo: Arc<dyn UserAiSettingsRepository>,
        ai_provider: Arc<dyn AiProvider>,
        enrichment: Arc<UpstreamEnrichmentService>,
        sse_tx: broadcast::Sender<SseEvent>,
    ) -> Self {
        Self {
            config,
            game_repo,
            settings_repo,
            user_ai_repo,
            ai_provider,
            enrichment,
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
        self.run_discovery_for_user(game_id, follow_up, None).await
    }

    pub async fn run_discovery_for_user(
        &self,
        game_id: &str,
        follow_up: DiscoveryFollowUp,
        requested_by_user_id: Option<String>,
    ) -> Result<DiscoveryOutcome, String> {
        match self
            .begin_for_user(game_id, follow_up, requested_by_user_id)
            .await?
        {
            (_, Some(run)) => self.finish(run).await,
            (game, None) => Ok(DiscoveryOutcome {
                game,
                found: false,
                viable: false,
                build_requested: false,
            }),
        }
    }

    /// Searches for a running job, only for `platforms`. The other ones keep their project.
    pub async fn run_discovery_for_platforms(
        &self,
        game_id: &str,
        platforms: Vec<TargetOs>,
        requested_by_user_id: Option<String>,
    ) -> Result<DiscoveryOutcome, String> {
        let follow_up = DiscoveryFollowUp::ContinueJob;
        let (_, run) = self.begin_for_user(game_id, follow_up, requested_by_user_id).await?;
        let mut run = run.ok_or_else(|| format!("game {} is being searched", game_id))?;
        run.platforms = Some(platforms);
        self.finish(run).await
    }

    /// Marks the game as `searching` and returns it. If a job or another discovery is working on
    /// it, returns it unchanged and without a run, unless it is that job who asks.
    pub async fn begin(
        &self,
        game_id: &str,
        follow_up: DiscoveryFollowUp,
    ) -> Result<(Game, Option<DiscoveryRun>), CodedError> {
        self.begin_for_user(game_id, follow_up, None).await
    }

    pub async fn begin_for_user(
        &self,
        game_id: &str,
        follow_up: DiscoveryFollowUp,
        requested_by_user_id: Option<String>,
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
                // Kept for a cancellation or a restart, which have to show the game as failed again
                if !game.has_failure_to_keep() {
                    game.error_diagnosis = None;
                }
                game.status = GameStatus::Searching;
                game.progress = 15;
                game.progress_label = Some("Searching projects...".to_string());
                game.phase_index = 1;
                game.queue_position = None;
                game.logs.push(JobLog::now(
                    "info",
                    format!(
                        "[{}] Starting discovery scan for {} ({})",
                        self.ai_provider.name(),
                        game.title,
                        game.title_id
                    ),
                ));
                let file_name = game.rom_file_name.as_deref().unwrap_or_default();
                if let Some(warning) =
                    other_console_warning(game.console_id, &game.title_id, &[file_name])
                {
                    game.logs.push(JobLog::now("warn", format!("[Discovery] WARNING: {}", warning)));
                }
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
            requested_by_user_id,
            platforms: None,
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

        let ai_cfg = AiRuntimeConfig::resolve_for_job(
            &settings,
            &self.config,
            self.user_ai_repo.as_ref(),
            run.requested_by_user_id.as_deref(),
        )
        .await
        .map_err(|e| e.message)?;

        let mut searched =
            run.platforms.clone().unwrap_or_else(|| settings.target_os.enabled_targets());
        if searched.is_empty() {
            searched.push(TargetOs::Windows);
        }

        let (progress_tx, mut progress_rx) = mpsc::channel::<String>(32);
        let prog_repo = Arc::clone(&self.game_repo);
        let prog_sse = self.sse_tx.clone();
        let prog_game_id = game.id.clone();
        let progress_task = tokio::spawn(async move {
            while let Some(label) = progress_rx.recv().await {
                if let Ok(Some(saved)) = prog_repo
                    .update(&prog_game_id, &mut |g| {
                        if g.status != GameStatus::Searching {
                            return false;
                        }
                        g.progress_label = Some(label.clone());
                        true
                    })
                    .await
                {
                    let _ = prog_sse.send(SseEvent::GameUpdated(Box::new(saved)));
                }
            }
        });

        let discovery_res = self
            .ai_provider
            .discover_project_with_config(
                &game,
                &searched,
                &ai_cfg,
                settings.github_token_raw.as_deref(),
                self.config.simulate_pipeline,
                Some(progress_tx),
            )
            .await;
        let _ = progress_task.await;
        let mut discovery = discovery_res?;

        // Normalize platform_repos when a legacy/fake provider returned only `repo` + `strategy`
        if discovery.platform_repos.is_empty()
            && discovery.found
            && !discovery.has_only_infeasible_candidates()
        {
            if let Some(ref repo) = discovery.repo {
                discovery.platform_repos = searched
                    .iter()
                    .map(|&target_os| PlatformRepoAssignment {
                        target_os,
                        status: PlatformRepoStatus::Found,
                        repo: Some(repo.clone()),
                        strategy: discovery.strategy.clone(),
                        selection_reason: None,
                        compatibility_note: None,
                        improvements: discovery.improvements.clone(),
                        upstream: None,
                        search_pending: false,
                    })
                    .collect();
            }
        }

        // The same for one that found nothing
        if discovery.platform_repos.is_empty() && !discovery.found {
            discovery.platform_repos = searched
                .iter()
                .map(|&target_os| PlatformRepoAssignment::without_project(target_os))
                .collect();
        }

        // Enrich each distinct discovered repository once (deduplicated by normalized URL)
        self.enrich_assignments(
            &mut discovery.platform_repos,
            &game.title,
            settings.github_token_raw.as_deref(),
            false,
        )
        .await;

        let owners = self.owners.lock().await;
        // Otherwise a job was queued meanwhile, and it may even have ended: the game is not ours to
        // change
        let is_owner = owners.get(game_id) == Some(&run.id);
        let final_game = if is_owner {
            self.game_repo
                .update(game_id, &mut |game| {
                    apply_discovery(game, &discovery, run, &settings.target_os, &searched);
                    true
                })
                .await
        } else {
            self.game_repo.find_by_id(game_id).await
        }
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("game {} not found", game_id))?;
        let viable = discovery.has_viable_candidate();
        if !is_owner {
            let mut game = final_game;
            apply_discovery(&mut game, &discovery, run, &settings.target_os, &searched);
            return Ok(DiscoveryOutcome {
                game,
                found: discovery.found,
                viable,
                build_requested: false,
            });
        }
        let _ = self
            .sse_tx
            .send(SseEvent::GameUpdated(Box::new(final_game.clone())));

        app_logger::info(
            "DiscoveryService::run_discovery",
            &format!(
                "game={} found={} viable={} status={}",
                final_game.id,
                discovery.found,
                viable,
                final_game.status.as_str()
            ),
        );

        let build_requested = viable
            && final_game.status == GameStatus::Preparing
            && run.follow_up != DiscoveryFollowUp::ContinueJob;
        Ok(DiscoveryOutcome {
            game: final_game,
            found: discovery.found,
            viable,
            build_requested,
        })
    }

    async fn enrich_assignments(
        &self,
        assignments: &mut [PlatformRepoAssignment],
        game_title: &str,
        github_token: Option<&str>,
        force_refresh: bool,
    ) {
        let mut cache: HashMap<String, Option<UpstreamProjectMetadata>> = HashMap::new();
        for assignment in assignments.iter_mut() {
            let Some(ref repo) = assignment.repo else {
                assignment.upstream = None;
                continue;
            };
            if !force_refresh && assignment.upstream.is_some() {
                continue;
            }
            let norm = normalize_repo_identity(&repo.url);
            let meta = if let Some(existing) = cache.get(&norm) {
                existing.clone()
            } else {
                let fetched = if self.config.simulate_pipeline {
                    Some(build_simulated_upstream_metadata(
                        &repo.name,
                        &repo.url,
                        game_title,
                    ))
                } else {
                    self.enrichment
                        .enrich_repo(&repo.url, github_token, force_refresh)
                        .await
                };
                cache.insert(norm, fetched.clone());
                fetched
            };
            assignment.upstream = meta;
        }
    }

    /// Re-fetches and caches upstream attribution metadata for all distinct repositories
    /// associated with `game_id` (both `platform_repos` and legacy `repo`).
    pub async fn refresh_project_metadata(&self, game_id: &str) -> Result<Game, CodedError> {
        let game = self
            .game_repo
            .find_by_id(game_id)
            .await?
            .ok_or_else(|| RepoError::GameNotFound(format!("game {} not found", game_id)))?;
        let settings = self.settings_repo.get_settings().await?;

        let mut assignments = game.platform_repos.clone();
        if assignments.is_empty() {
            if let Some(ref repo) = game.repo {
                let mut targets = settings.target_os.enabled_targets();
                if targets.is_empty() {
                    targets.push(TargetOs::Windows);
                }
                assignments = targets
                    .into_iter()
                    .map(|target_os| PlatformRepoAssignment {
                        target_os,
                        status: PlatformRepoStatus::Found,
                        repo: Some(repo.clone()),
                        strategy: game.strategy.clone(),
                        selection_reason: None,
                        compatibility_note: None,
                        improvements: game.improvements.clone(),
                        upstream: None,
                        search_pending: false,
                    })
                    .collect();
            }
        }

        self.enrich_assignments(
            &mut assignments,
            &game.title,
            settings.github_token_raw.as_deref(),
            true,
        )
        .await;

        let updated = self
            .game_repo
            .update(game_id, &mut |g| {
                // The projects of the other console were cleared meanwhile
                if g.console_id != game.console_id {
                    return false;
                }
                g.platform_repos = assignments.clone();
                true
            })
            .await?
            .ok_or_else(|| RepoError::GameNotFound(format!("game {} not found", game_id)))?;

        let _ = self
            .sse_tx
            .send(SseEvent::GameUpdated(Box::new(updated.clone())));
        Ok(updated)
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

fn format_infeasible_candidates_summary(
    game_title: &str,
    candidates: &[ProjectCandidate],
) -> String {
    let mut details = Vec::new();
    for candidate in candidates {
        let reason = candidate
            .feasibility_reason
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Requires tools or an OS not available in this Debian Linux server container.");
        let link = candidate
            .releases_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(candidate.repo.url.as_str());
        details.push(format!(
            "{} ({}): {} Releases/instructions: {}",
            candidate.repo.name, candidate.repo.url, reason, link
        ));
    }
    format!(
        "Found {} matching project(s) for {}, but none can be built in this Debian Linux server container. {}",
        candidates.len(),
        game_title,
        details.join(" | ")
    )
}

fn preserve_repo_metadata(new_repo: &mut GameRepoInfo, prev_repo: &GameRepoInfo) {
    if normalize_repo_identity(&prev_repo.url) != normalize_repo_identity(&new_repo.url) {
        return;
    }
    if new_repo.commit_hash.trim().is_empty() && is_real_commit_hash(&prev_repo.commit_hash) {
        new_repo.commit_hash = prev_repo.commit_hash.clone();
    }
    if is_placeholder_version(&new_repo.version) && !is_placeholder_version(&prev_repo.version) {
        new_repo.version = prev_repo.version.clone();
    }
}

fn find_matching_prev_repo<'a>(
    target_os: Option<TargetOs>,
    new_url: &str,
    previous_platform_repos: &'a [PlatformRepoAssignment],
    previous_legacy_repo: Option<&'a GameRepoInfo>,
) -> Option<&'a GameRepoInfo> {
    let norm = normalize_repo_identity(new_url);
    if norm.is_empty() {
        return None;
    }
    if let Some(os) = target_os {
        if let Some(repo) = previous_platform_repos
            .iter()
            .find(|p| p.target_os == os)
            .and_then(|p| p.repo.as_ref())
            .filter(|r| normalize_repo_identity(&r.url) == norm)
        {
            return Some(repo);
        }
    }
    if let Some(repo) = previous_legacy_repo.filter(|r| normalize_repo_identity(&r.url) == norm) {
        return Some(repo);
    }
    previous_platform_repos
        .iter()
        .find_map(|p| p.repo.as_ref().filter(|r| normalize_repo_identity(&r.url) == norm))
}

/// Shows that the known projects cannot be built here. A game with builds stays usable.
fn show_as_not_buildable(game: &mut Game, enabled: &TargetOsFlags) {
    let summary = format_infeasible_candidates_summary(&game.title, &game.candidates);
    JobLog::append_capped(
        &mut game.logs,
        [JobLog::now("warn", format!("[Discovery] {}", summary))],
    );
    if game.has_build {
        game.settle_status(enabled);
    } else {
        game.status = GameStatus::Failed;
        game.progress = 0;
        game.progress_label = Some("Not buildable in this container".to_string());
        game.phase_index = 1;
        game.queue_position = None;
        game.stalled_since = None;
        game.build_activity = None;
    }
    game.error_diagnosis = Some(summary);
}

/// The project of a platform, unless it is known that this platform cannot build it.
fn viable_project_for(game: &Game, target_os: TargetOs) -> Option<&GameRepoInfo> {
    game.repo_for_target(target_os).filter(|repo| {
        let known = game.candidates.iter().find(|c| c.matches_url(&repo.url));
        known.is_none_or(|c| c.verdict_for(target_os).is_viable())
    })
}

fn has_viable_project(game: &Game) -> bool {
    let platforms = [TargetOs::Windows, TargetOs::Linux, TargetOs::Steamdeck, TargetOs::Macos];
    game.candidates.iter().any(|c| c.is_viable())
        || platforms.iter().any(|os| viable_project_for(game, *os).is_some())
}

/// Gives the platforms for which an incomplete search found no project the one they had.
fn keep_viable_assignments(game: &mut Game, found: &mut [PlatformRepoAssignment], now: &str) {
    for assignment in found.iter_mut().filter(|a| a.repo.is_none()) {
        let target_os = assignment.target_os;
        let Some(mut repo) = viable_project_for(game, target_os).cloned() else {
            continue;
        };
        let note = format!(
            "[Discovery] The search could not be completed and found no buildable project for {}. It keeps {}.",
            target_os.display_name(),
            repo.name
        );
        repo.last_check_at = Some(now.to_string());
        *assignment = game
            .assignment_for_target(target_os)
            .cloned()
            .unwrap_or_else(|| PlatformRepoAssignment::without_project(target_os));
        assignment.repo = Some(repo);
        assignment.strategy = game.strategy_for_target(target_os).cloned();
        JobLog::append_capped(&mut game.logs, [JobLog::now("warn", note)]);
    }
}

/// Keeps the candidates that these platforms could build, with their verdicts.
fn keep_viable_candidates(
    game: &mut Game,
    previous: &[ProjectCandidate],
    platforms: &[TargetOs],
    evaluated: &[TargetOs],
) {
    for &target_os in platforms {
        for earlier in previous {
            let verdict = earlier.verdict_for(target_os);
            if !verdict.is_viable() {
                continue;
            }
            match game.candidates.iter_mut().find(|c| c.matches_url(&earlier.repo.url)) {
                Some(known) => known.set_verdict(verdict, evaluated),
                None => game.candidates.push(earlier.clone()),
            }
        }
    }
}

/// Keeps the projects that a build refused as wrong, also if this search did not list them, or a later
/// one could choose them again. The oldest ones go first when there are too many.
fn keep_refused_candidates(game: &mut Game, previous: &[ProjectCandidate]) {
    for listed in &mut game.candidates {
        if let Some(earlier) = previous.iter().find(|p| p.matches_url(&listed.repo.url)) {
            listed.keep_refusals_of_other_platforms(earlier);
        }
    }
    // The ones of the last search are before the ones that were only remembered
    let unlisted: Vec<ProjectCandidate> = previous
        .iter()
        .filter(|earlier| !game.candidates.iter().any(|c| c.matches_url(&earlier.repo.url)))
        .filter_map(ProjectCandidate::only_refusals)
        .collect();
    game.candidates.extend(unlisted);
    limit_refused_candidates(&mut game.candidates);
}

fn limit_refused_candidates(candidates: &mut Vec<ProjectCandidate>) {
    let mut refused = 0;
    candidates.retain(|candidate| {
        refused += usize::from(candidate.is_only_refused());
        !candidate.is_only_refused() || refused <= MAX_REMEMBERED_REFUSALS
    });
}

/// Ends a search that failed to look everywhere and found nothing that can be built: what an
/// earlier search found is still the best answer.
fn keep_earlier_projects(game: &mut Game, previous_status: GameStatus, enabled: &TargetOsFlags) {
    JobLog::append_capped(
        &mut game.logs,
        [JobLog::now(
            "warn",
            "[Discovery] The search could not be completed and found no buildable project. The projects found earlier are kept.",
        )],
    );
    if !game.candidates.is_empty() && game.candidates.iter().all(|c| !c.feasible) {
        show_as_not_buildable(game, enabled);
        return;
    }
    // Older versions left games with a known project in `no_project_found`: they stay in it
    game.status = previous_status;
    game.settle_status(enabled);
}

/// Records when the projects of the game were last looked for.
fn mark_checked(game: &mut Game, now: &str) {
    let assigned = game.platform_repos.iter_mut().filter_map(|p| p.repo.as_mut());
    for repo in game.repo.iter_mut().chain(assigned) {
        repo.last_check_at = Some(now.to_string());
    }
}

/// `searched` are the platforms that this search was for.
fn apply_discovery(
    game: &mut Game,
    discovery: &DiscoveryResult,
    run: &DiscoveryRun,
    enabled: &TargetOsFlags,
    searched: &[TargetOs],
) {
    let pending = game.platforms_pending_search();
    JobLog::append_capped(&mut game.logs, discovery.logs.iter().cloned());
    let now = Utc::now().to_rfc3339();
    game.last_search_at = Some(now.clone());
    if run.platforms.is_some() {
        apply_to_platforms(game, discovery, enabled, searched);
    } else {
        apply_to_all_platforms(game, discovery, run, enabled, now);
    }
    // One search for each refusal, but one that could not look everywhere does not count
    for assignment in &mut game.platform_repos {
        let was_searched = !discovery.inconclusive && searched.contains(&assignment.target_os);
        assignment.search_pending =
            assignment.repo.is_none() && pending.contains(&assignment.target_os) && !was_searched;
    }
}

/// Ends a search for `searched`, which had no project. Nothing changes for the other platforms.
fn apply_to_platforms(
    game: &mut Game,
    discovery: &DiscoveryResult,
    enabled: &TargetOsFlags,
    searched: &[TargetOs],
) {
    for candidate in &discovery.candidates {
        let mut found = candidate.clone();
        let known = game.candidates.iter_mut().find(|c| c.matches_url(&found.repo.url));
        if let Some(known) = known {
            found.carry_forward_from(known);
            for target_os in searched {
                known.set_verdict(found.verdict_for(*target_os), &enabled.enabled_targets());
            }
        } else {
            // The refused ones go last, from the newest to the oldest
            let refused = game.candidates.iter().position(ProjectCandidate::is_only_refused);
            game.candidates.insert(refused.unwrap_or(game.candidates.len()), found);
        }
    }
    limit_refused_candidates(&mut game.candidates);

    for &target_os in searched {
        let found = discovery.platform_repos.iter().find(|p| {
            let known = |url: &str| game.candidates.iter().find(|c| c.matches_url(url));
            p.target_os == target_os
                && p.repo.as_ref().is_some_and(|repo| {
                    known(&repo.url).is_none_or(|c| c.verdict_for(target_os).is_viable())
                })
        });
        let name = target_os.display_name();
        let (level, note) = match found {
            Some(found) => {
                game.platform_repos.retain(|p| p.target_os != target_os);
                game.platform_repos.push(found.clone());
                ("ok", format!("{} has a new project.", name))
            }
            None if discovery.inconclusive => {
                ("warn", format!("The search for {} could not be completed.", name))
            }
            None => ("warn", format!("No other project was found for {}.", name)),
        };
        let note = format!("[Discovery] {} The other platforms keep theirs.", note);
        JobLog::append_capped(&mut game.logs, [JobLog::now(level, note)]);
    }
    show_as_preparing(game);
}

/// Shows that a build follows the search.
fn show_as_preparing(game: &mut Game) {
    game.status = GameStatus::Preparing;
    game.progress = 30;
    game.progress_label = Some("Analyzing build recipe...".to_string());
    game.phase_index = 2;
}

fn apply_to_all_platforms(
    game: &mut Game,
    discovery: &DiscoveryResult,
    run: &DiscoveryRun,
    enabled: &TargetOsFlags,
    now: String,
) {
    game.error_diagnosis = None;
    let knows_projects =
        game.has_any_project() || game.candidates.iter().any(|c| !c.is_only_refused());
    if !discovery.found && discovery.inconclusive && knows_projects {
        keep_earlier_projects(game, run.previous.status, enabled);
        mark_checked(game, &now);
        return;
    }

    let previous_platform_repos = game.platform_repos.clone();
    let previous_legacy_repo = game.repo.clone();
    let previous_candidates = game.candidates.clone();

    let mut merged_candidates = discovery.candidates.clone();
    for cand in &mut merged_candidates {
        if let Some(prev) = previous_candidates
            .iter()
            .find(|p| p.matches_url(&cand.repo.url))
        {
            preserve_repo_metadata(&mut cand.repo, &prev.repo);
            cand.carry_forward_from(prev);
        } else if let Some(prev_repo) = find_matching_prev_repo(
            None,
            &cand.repo.url,
            &previous_platform_repos,
            previous_legacy_repo.as_ref(),
        ) {
            preserve_repo_metadata(&mut cand.repo, prev_repo);
        }
    }
    let only_infeasible =
        !merged_candidates.is_empty() && merged_candidates.iter().all(|c| !c.feasible);
    if only_infeasible && discovery.inconclusive && has_viable_project(game) {
        keep_earlier_projects(game, run.previous.status, enabled);
        mark_checked(game, &now);
        return;
    }
    if !discovery.improvements.is_empty() {
        game.improvements = discovery.improvements.clone();
    }

    if only_infeasible {
        let mut new_repo = discovery
            .repo
            .clone()
            .or_else(|| merged_candidates.first().map(|c| c.repo.clone()));
        if let Some(ref mut repo) = new_repo {
            if let Some(prev_repo) = find_matching_prev_repo(
                None,
                &repo.url,
                &previous_platform_repos,
                previous_legacy_repo.as_ref(),
            ) {
                preserve_repo_metadata(repo, prev_repo);
            }
        }
        game.candidates = merged_candidates;
        game.repo = new_repo;
        // Keep `strategy` unset so a subsequent manual retry re-checks discovery instead of
        // wasting a full build attempt on a known-infeasible candidate (an admin can still opt in
        // explicitly via `selected_candidate_url` in `PATCH /api/v1/games/{id}`).
        game.strategy = None;
        if !game.has_build {
            game.platform_repos.clear();
        }
        game.update_summary = None;
        show_as_not_buildable(game, enabled);
        keep_refused_candidates(game, &previous_candidates);
        return;
    }

    if !discovery.found {
        // They came from an earlier search, and this one says that there are none
        game.candidates.clear();
        keep_refused_candidates(game, &previous_candidates);
        if game.has_build {
            // The builds came from its project: their downloads show its version and credits, and
            // it can still be built again
            game.settle_status(enabled);
            mark_checked(game, &now);
            return;
        }
        game.repo = None;
        game.strategy = None;
        game.update_summary = None;
        game.platform_repos = discovery.platform_repos.clone();
        game.status = GameStatus::NoProjectFound;
        game.settle_status(enabled);
        return;
    }

    let mut updated_platforms = discovery.platform_repos.clone();
    let evaluated: Vec<TargetOs> = updated_platforms.iter().map(|p| p.target_os).collect();
    let mut unresolved: Vec<TargetOs> = Vec::new();
    if discovery.inconclusive {
        let without_project = updated_platforms.iter().filter(|p| p.repo.is_none());
        unresolved.extend(without_project.map(|p| p.target_os));
        keep_viable_assignments(game, &mut updated_platforms, &now);
    }
    let mut updated_notes: Vec<String> = Vec::new();
    let mut seen_notes: HashSet<TargetOs> = HashSet::new();

    for assignment in &mut updated_platforms {
        if let Some(ref mut new_repo) = assignment.repo {
            if let Some(prev_matching) = find_matching_prev_repo(
                Some(assignment.target_os),
                &new_repo.url,
                &previous_platform_repos,
                previous_legacy_repo.as_ref(),
            ) {
                preserve_repo_metadata(new_repo, prev_matching);
            }

            let prev_repo = previous_platform_repos
                .iter()
                .find(|p| p.target_os == assignment.target_os)
                .and_then(|p| p.repo.as_ref())
                .or(previous_legacy_repo.as_ref());

            let build_for_os = game
                .builds
                .iter()
                .filter(|b| b.target_os == assignment.target_os)
                .max_by(|a, b| (a.is_current, &a.created_at).cmp(&(b.is_current, &b.created_at)));

            let repo_changed_vs_prev = prev_repo.is_some_and(|old| {
                normalize_repo_identity(&old.url) != normalize_repo_identity(&new_repo.url)
            });
            let commit_changed_vs_prev = prev_repo
                .is_some_and(|old| !is_same_commit(&old.commit_hash, &new_repo.commit_hash));
            let older_than_build = build_for_os.is_some_and(|b| {
                let url_diff = b
                    .repo_url
                    .as_deref()
                    .filter(|u| !u.trim().is_empty())
                    .is_some_and(|u| normalize_repo_identity(u) != normalize_repo_identity(&new_repo.url));
                url_diff || !is_same_commit(&b.commit_hash, &new_repo.commit_hash)
            });

            // When a build already exists for this target OS, compare strictly against that build
            // so a stale or corrupted `prev_repo` cannot trigger a false update.
            let is_updated = if build_for_os.is_some() {
                older_than_build
            } else {
                game.has_build && (repo_changed_vs_prev || commit_changed_vs_prev)
            };

            if is_updated {
                assignment.status = PlatformRepoStatus::UpdateAvailable;
                if seen_notes.insert(assignment.target_os) {
                    if repo_changed_vs_prev {
                        updated_notes.push(format!(
                            "{}: switched to {} ({})",
                            assignment.target_os.short_label(),
                            new_repo.name,
                            new_repo.version
                        ));
                    } else if new_repo.commit_hash.trim().is_empty() {
                        if new_repo.version.trim().is_empty() {
                            updated_notes.push(format!(
                                "{}: {}",
                                assignment.target_os.short_label(),
                                new_repo.name
                            ));
                        } else {
                            updated_notes.push(format!(
                                "{}: {} ({})",
                                assignment.target_os.short_label(),
                                new_repo.name,
                                new_repo.version
                            ));
                        }
                    } else {
                        updated_notes.push(format!(
                            "{}: {} @ {}",
                            assignment.target_os.short_label(),
                            new_repo.name,
                            new_repo.commit_hash
                        ));
                    }
                }
            } else {
                assignment.status = PlatformRepoStatus::Found;
            }
        } else {
            assignment.status = PlatformRepoStatus::NoProjectFound;
        }
    }

    game.platform_repos = updated_platforms;
    let mut new_primary_repo = discovery.repo.clone().or_else(|| {
        game.platform_repos
            .iter()
            .find_map(|p| p.repo.clone())
    });
    if let Some(ref mut primary_repo) = new_primary_repo {
        if let Some(prev_repo) = find_matching_prev_repo(
            None,
            &primary_repo.url,
            &previous_platform_repos,
            previous_legacy_repo.as_ref(),
        ) {
            preserve_repo_metadata(primary_repo, prev_repo);
        }
    }
    game.repo = new_primary_repo;
    game.strategy = discovery.strategy.clone().or_else(|| {
        game.platform_repos
            .iter()
            .find_map(|p| p.strategy.clone())
    });
    game.candidates = if !merged_candidates.is_empty() {
        merged_candidates
    } else if let Some(repo) = &game.repo {
        let mut fallback_cand = ProjectCandidate {
            repo: repo.clone(),
            strategy: game.strategy.clone(),
            feasible: true,
            feasibility_reason: None,
            feasibility_source: None,
            releases_url: ProjectCandidate::default_releases_url(&repo.url),
            discarded_reason: None,
            platform_verdicts: Vec::new(),
        };
        if let Some(prev) = previous_candidates
            .iter()
            .find(|p| p.matches_url(&fallback_cand.repo.url))
        {
            fallback_cand.carry_forward_from(prev);
        }
        vec![fallback_cand]
    } else {
        Vec::new()
    };
    keep_viable_candidates(game, &previous_candidates, &unresolved, &evaluated);
    keep_refused_candidates(game, &previous_candidates);
    game.update_summary = discovery.update_summary.clone().or_else(|| {
        if updated_notes.is_empty() {
            None
        } else {
            Some(updated_notes.join(" · "))
        }
    });
    let will_build = match run.follow_up {
        DiscoveryFollowUp::None => false,
        DiscoveryFollowUp::Build | DiscoveryFollowUp::ContinueJob => true,
        DiscoveryFollowUp::BuildIfUpdated => game.needs_automatic_update(enabled),
    };
    if will_build {
        show_as_preparing(game);
    } else {
        game.settle_status(enabled);
    }
}
