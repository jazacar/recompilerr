//! `BUILD_BLOCKED` fallback when each platform has its own project or its own verdict about one.

#[allow(dead_code)]
mod fakes;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use recompilerr_server::api::handlers::games_handler::perform_update_game;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::model::app_settings::AppSettings;
use recompilerr_server::data::model::build_strategy::BuildStrategy;
use recompilerr_server::data::model::game::Game;
use recompilerr_server::data::model::game_repo_info::GameRepoInfo;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::model::platform_repo_assignment::PlatformRepoAssignment;
use recompilerr_server::data::model::platform_repo_status::PlatformRepoStatus;
use recompilerr_server::data::model::platform_verdict::PlatformVerdict;
use recompilerr_server::data::model::project_candidate::ProjectCandidate;
use recompilerr_server::data::model::target_os::TargetOs::{self, Linux, Windows};
use recompilerr_server::data::model::target_os_flags::TargetOsFlags;
use recompilerr_server::data::repo::game_repository::GameRepository;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::ai::discovery_service::DiscoveryFollowUp;
use recompilerr_server::engine::builder::build_runner::{
    BuildOutput, BuildProgress, BuildRequest, BuildRunner,
};
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use recompilerr_server::engine::scheduler::recomp_scheduler::MAX_CANDIDATE_FALLBACKS;
use serde_json::json;
use tempfile::TempDir;
use tokio::sync::mpsc;

use fakes::fake_ai_provider::FakeAiProvider;
use fakes::fake_artifact_repository::FakeArtifactRepository;
use fakes::fake_game_repository::FakeGameRepository;
use fakes::fake_settings_repository::FakeSettingsRepository;
use fakes::fake_user_repository::FakeUserRepository;
use fakes::sample_game::sample_game;

const GAME_ID: &str = "g";

fn url(name: &str) -> String {
    format!("https://github.com/owner/{name}")
}

/// Fails the builds of `failures`, by platform and project, and succeeds with the others.
#[derive(Default)]
struct PlatformRunner {
    failures: HashMap<(TargetOs, String), String>,
    built: Mutex<Vec<(TargetOs, String)>>,
    /// Packaging of the strategy that each build got
    packaging: Mutex<Vec<String>>,
    /// The build of this platform only ends if it is cancelled
    endless: Mutex<Option<TargetOs>>,
}

impl PlatformRunner {
    fn failing(failures: &[(TargetOs, &str, &str)]) -> Self {
        Self {
            failures: failures
                .iter()
                .map(|(os, name, error)| ((*os, url(name)), error.to_string()))
                .collect(),
            ..Default::default()
        }
    }
}

#[async_trait]
impl BuildRunner for PlatformRunner {
    fn mode_name(&self) -> &'static str {
        "local"
    }

    async fn run_build(
        &self,
        req: BuildRequest,
        _progress_tx: mpsc::Sender<BuildProgress>,
    ) -> Result<BuildOutput, String> {
        let repo_url = req.repo_url.clone().unwrap_or_default();
        let name = repo_url.rsplit('/').next().unwrap_or_default().to_string();
        let packaging = req.strategy.as_ref().map(|s| s.packaging.clone());
        self.built.lock().unwrap().push((req.target_os, name.clone()));
        self.packaging.lock().unwrap().push(packaging.unwrap_or_default());

        if *self.endless.lock().unwrap() == Some(req.target_os) {
            req.cancel.cancelled().await;
            return Err("stopped".to_string());
        }
        let job_dir = req.work_dir.join(&req.game_id);
        std::fs::create_dir_all(job_dir.join("repos").join(&name)).map_err(|e| e.to_string())?;
        if let Some(error) = self.failures.get(&(req.target_os, repo_url)) {
            return Err(error.clone());
        }
        let staged_dir = job_dir.join(format!("staged-{}", req.target_os.as_str()));
        std::fs::create_dir_all(&staged_dir).map_err(|e| e.to_string())?;
        std::fs::write(staged_dir.join("game.exe"), b"MZ-PORTABLE-TEST-BINARY")
            .map_err(|e| e.to_string())?;
        Ok(BuildOutput { staged_dir: Some(staged_dir), logs: Vec::new() })
    }
}

fn strategy(packaging: &str) -> BuildStrategy {
    BuildStrategy {
        deps: "CMake".to_string(),
        command: "opencode-agent".to_string(),
        packaging: packaging.to_string(),
    }
}

/// A candidate of an older version, without verdicts per platform.
fn legacy_candidate(name: &str) -> ProjectCandidate {
    ProjectCandidate {
        repo: GameRepoInfo {
            name: format!("owner/{name}"),
            url: url(name),
            commit_hash: "abc1234".to_string(),
            version: "v1.0.0".to_string(),
            last_check_at: None,
            next_check_at: None,
        },
        strategy: Some(strategy("general")),
        feasible: true,
        feasibility_reason: None,
        feasibility_source: None,
        releases_url: None,
        discarded_reason: None,
        platform_verdicts: Vec::new(),
    }
}

/// A candidate that can be built only for the platforms of `feasible`.
fn candidate(name: &str, feasible: &[TargetOs]) -> ProjectCandidate {
    let verdict = |target_os: TargetOs| PlatformVerdict {
        target_os,
        feasible: feasible.contains(&target_os),
        feasibility_reason: Some(format!("{name} verdict for {}", target_os.as_str())),
        feasibility_source: Some(ProjectCandidate::FEASIBILITY_SOURCE_AI.to_string()),
        strategy: Some(strategy(&format!("{name} {}", target_os.as_str()))),
        discarded_reason: None,
    };
    ProjectCandidate {
        feasible: !feasible.is_empty(),
        platform_verdicts: vec![verdict(Windows), verdict(Linux)],
        ..legacy_candidate(name)
    }
}

fn assignment(target_os: TargetOs, name: &str) -> PlatformRepoAssignment {
    PlatformRepoAssignment {
        target_os,
        status: PlatformRepoStatus::Found,
        repo: Some(legacy_candidate(name).repo),
        strategy: Some(strategy("assigned")),
        selection_reason: None,
        compatibility_note: None,
        improvements: Vec::new(),
        upstream: None,
        search_pending: false,
    }
}

/// A game with a project for Windows and another (or the same) for Linux.
fn game_with(windows: &str, linux: &str, candidates: Vec<ProjectCandidate>) -> Game {
    Game {
        repo: Some(legacy_candidate(windows).repo),
        strategy: Some(strategy("assigned")),
        platform_repos: vec![assignment(Windows, windows), assignment(Linux, linux)],
        candidates,
        ..sample_game(GAME_ID)
    }
}

struct Lab {
    tmp: TempDir,
    state: AppState,
    games: Arc<FakeGameRepository>,
    runner: Arc<PlatformRunner>,
    ai: Arc<FakeAiProvider>,
}

impl Lab {
    async fn new(game: Game, runner: PlatformRunner) -> Self {
        Self::with_ai(game, runner, FakeAiProvider::failing()).await
    }

    async fn with_ai(game: Game, runner: PlatformRunner, ai: FakeAiProvider) -> Self {
        let tmp = TempDir::new().unwrap();
        let config = Arc::new(ServerConfig::for_temp_dir(tmp.path(), false).unwrap());
        let games = Arc::new(FakeGameRepository::new());
        games.upsert(&game).await.unwrap();
        let runner = Arc::new(runner);
        let ai = Arc::new(ai);
        let settings = AppSettings {
            target_os: TargetOsFlags { linux: true, ..Default::default() },
            ..Default::default()
        };
        let state = AppState::from_parts(
            config,
            Arc::new(FakeUserRepository::new()),
            games.clone(),
            Arc::new(FakeArtifactRepository::new()),
            Arc::new(FakeSettingsRepository::new(settings)),
            Arc::new(ConsoleRegistry::new_default()),
            ai.clone(),
            runner.clone(),
        );
        Self { tmp, state, games, runner, ai }
    }

    async fn build(&self) -> Game {
        self.state.scheduler.execute_build_job(GAME_ID.to_string()).await;
        self.games.find_by_id(GAME_ID).await.unwrap().unwrap()
    }

    /// Queues a job and waits for its end. Needs the background loops.
    async fn run_job(&self, force: bool, targets: Option<Vec<TargetOs>>) -> Game {
        let (scheduler, id) = (&self.state.scheduler, GAME_ID.to_string());
        match targets {
            Some(targets) => scheduler.enqueue_targets(id, force, targets).await.unwrap(),
            None => scheduler.enqueue_recompile(id, force).await.unwrap(),
        };
        for _ in 0..1000 {
            let game = self.games.find_by_id(GAME_ID).await.unwrap().unwrap();
            if !game.status.is_working() && self.games.list_jobs().await.unwrap().is_empty() {
                return game;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("the job did not end");
    }

    fn searches(&self) -> Vec<Vec<TargetOs>> {
        self.ai.searches.lock().unwrap().clone()
    }

    fn built(&self) -> Vec<(TargetOs, String)> {
        self.runner.built.lock().unwrap().clone()
    }
}

fn builds(expected: &[(TargetOs, &str)]) -> Vec<(TargetOs, String)> {
    expected.iter().map(|(os, name)| (*os, name.to_string())).collect()
}

fn project_of(game: &Game, os: TargetOs) -> &str {
    game.repo_for_target(os).unwrap().name.as_str()
}

fn verdict_of(game: &Game, name: &str, os: TargetOs) -> PlatformVerdict {
    let candidate = game.candidates.iter().find(|c| c.matches_url(&url(name))).unwrap();
    candidate.verdict_for(os)
}

#[tokio::test]
async fn a_blocked_project_of_one_platform_is_replaced_while_the_other_keeps_its_own() {
    let both = [Windows, Linux];
    let game = game_with(
        "a",
        "b",
        vec![candidate("a", &[Windows]), candidate("b", &both), candidate("c", &both)],
    );
    let runner = PlatformRunner::failing(&[(Linux, "b", "BUILD_BLOCKED: needs an SDK")]);
    let lab = Lab::new(game, runner).await;
    let game = lab.build().await;

    // Never "a" for Linux: it comes first and works, but only for Windows
    assert_eq!(lab.built(), builds(&[(Windows, "a"), (Linux, "b"), (Linux, "c")]));
    assert_eq!(lab.runner.packaging.lock().unwrap()[2], "c linux");
    assert_eq!(game.status, GameStatus::Ready);
    assert!(game.os_ready.windows && game.os_ready.linux);
    assert!(game.error_diagnosis.is_none());

    assert_eq!(project_of(&game, Windows), "owner/a");
    assert_eq!(project_of(&game, Linux), "owner/c");
    assert_eq!(game.repo.as_ref().unwrap().name, "owner/a");
    let blocked = verdict_of(&game, "b", Linux);
    assert_eq!(blocked.discarded_reason.as_deref(), Some("needs an SDK"));
    assert!(verdict_of(&game, "b", Windows).is_viable());
    assert!(game.candidates[1].is_viable(), "Windows could still use it");

    // The next build of Windows can reuse its checkout
    let checkout = lab.tmp.path().join("work").join(GAME_ID).join("repos/a");
    assert!(checkout.exists(), "{checkout:?}");
}

/// The game was built, but no computer can play it.
#[tokio::test]
async fn a_project_whose_game_does_not_start_is_replaced_only_for_that_platform() {
    let both = [Windows, Linux];
    let broken = "BUILD_BLOCKED: DOES_NOT_START: no shader compiles";
    let runner = PlatformRunner::failing(&[(Linux, "a", broken)]);
    let game = game_with("a", "a", vec![candidate("a", &both), candidate("b", &both)]);
    let game = Lab::new(game, runner).await.build().await;

    assert_eq!(game.status, GameStatus::Ready);
    assert_eq!((project_of(&game, Windows), project_of(&game, Linux)), ("owner/a", "owner/b"));
    let verdict = verdict_of(&game, "a", Linux);
    let reason = verdict.discarded_reason.unwrap_or_default();
    assert!(reason.contains("no shader compiles"), "{reason}");
}

#[tokio::test]
async fn platforms_that_share_a_blocked_project_get_one_that_each_can_build() {
    let game = game_with(
        "a",
        "a",
        vec![
            candidate("a", &[Windows, Linux]),
            candidate("b", &[Windows]),
            candidate("c", &[Linux]),
        ],
    );
    let blocked = "BUILD_BLOCKED: needs an SDK";
    let runner = PlatformRunner::failing(&[(Windows, "a", blocked), (Linux, "a", blocked)]);
    let lab = Lab::new(game, runner).await;
    let game = lab.build().await;

    assert_eq!(
        lab.built(),
        builds(&[(Windows, "a"), (Linux, "a"), (Windows, "b"), (Linux, "c")])
    );
    assert_eq!(game.status, GameStatus::Ready);
    assert_eq!(project_of(&game, Windows), "owner/b");
    assert_eq!(project_of(&game, Linux), "owner/c");
    // Nothing uses the old main project anymore
    assert_eq!(game.repo.as_ref().unwrap().name, "owner/b");
    assert_eq!(game.candidates[0].discarded_reason.as_deref(), Some("needs an SDK"));
}

#[tokio::test]
async fn a_platform_without_another_viable_candidate_does_not_get_an_infeasible_one() {
    let game = game_with(
        "a",
        "a",
        vec![candidate("a", &[Windows, Linux]), candidate("b", &[Windows])],
    );
    let runner = PlatformRunner::failing(&[(Linux, "a", "BUILD_BLOCKED: needs an SDK")]);
    let lab = Lab::new(game, runner).await;
    let game = lab.build().await;

    assert_eq!(lab.built(), builds(&[(Windows, "a"), (Linux, "a")]));
    assert!(game.os_ready.windows && !game.os_ready.linux);
    assert_eq!(project_of(&game, Windows), "owner/a");
    assert!(game.candidates[0].is_viable(), "it works for Windows");
    assert!(!verdict_of(&game, "a", Linux).is_viable());
    let diagnosis = game.error_diagnosis.unwrap();
    assert!(diagnosis.contains("Linux x86_64") && diagnosis.contains("needs an SDK"));
}

#[tokio::test]
async fn each_platform_stops_at_the_limit_and_the_built_ones_are_not_repeated() {
    let names = ["a", "b", "c", "d", "e"];
    let candidates = names.map(|name| candidate(name, &[Windows, Linux])).to_vec();
    let failures = names.map(|name| (Linux, name, "BUILD_BLOCKED: needs an SDK"));
    let lab = Lab::new(game_with("a", "a", candidates), PlatformRunner::failing(&failures)).await;
    let game = lab.build().await;

    assert_eq!(
        lab.built(),
        builds(&[(Windows, "a"), (Linux, "a"), (Linux, "b"), (Linux, "c")])
    );
    assert_eq!(MAX_CANDIDATE_FALLBACKS, 3);
    assert!(game.logs.iter().any(|l| l.msg.contains("the limit of 3 candidates was reached")));
    assert_eq!(project_of(&game, Windows), "owner/a");
}

#[tokio::test]
async fn platforms_that_block_on_the_projects_of_each_other_do_not_loop() {
    let blocked = "BUILD_BLOCKED: needs an SDK";
    let game = game_with(
        "a",
        "b",
        vec![candidate("a", &[Windows, Linux]), candidate("b", &[Windows, Linux])],
    );
    let runner = PlatformRunner::failing(&[
        (Windows, "a", blocked),
        (Windows, "b", blocked),
        (Linux, "a", blocked),
        (Linux, "b", blocked),
    ]);
    let lab = Lab::new(game, runner).await;
    let game = lab.build().await;

    assert_eq!(
        lab.built(),
        builds(&[(Windows, "a"), (Linux, "b"), (Windows, "b"), (Linux, "a")])
    );
    assert_eq!(game.status, GameStatus::Failed);
    assert!(game.candidates.iter().all(|c| c.discarded_reason.is_some()));
    let diagnosis = game.error_diagnosis.unwrap();
    assert!(diagnosis.contains("All 2 viable candidate(s)"), "{diagnosis}");
}

#[tokio::test]
async fn another_kind_of_failure_does_not_stop_the_fallback_of_a_blocked_platform() {
    let game = game_with(
        "a",
        "b",
        vec![
            candidate("a", &[Windows, Linux]),
            candidate("b", &[Windows, Linux]),
            candidate("c", &[Windows, Linux]),
        ],
    );
    let runner = PlatformRunner::failing(&[
        (Windows, "a", "network timeout"),
        (Linux, "b", "BUILD_BLOCKED: needs an SDK"),
    ]);
    let lab = Lab::new(game, runner).await;
    let game = lab.build().await;

    assert_eq!(lab.built(), builds(&[(Windows, "a"), (Linux, "b"), (Linux, "a")]));
    assert!(!game.os_ready.windows && game.os_ready.linux);
    assert_eq!(project_of(&game, Windows), "owner/a");
    assert!(game.error_diagnosis.unwrap().contains("network timeout"));
}

/// Games saved before the assignments and the verdicts per platform: both platforms use the main
/// project, and the verdict of a candidate applies to all of them.
#[tokio::test]
async fn a_legacy_game_falls_back_only_for_the_blocked_platform() {
    let mut stored = serde_json::to_value(Game {
        repo: Some(legacy_candidate("a").repo),
        strategy: Some(strategy("general")),
        candidates: vec![legacy_candidate("a"), legacy_candidate("b")],
        ..sample_game(GAME_ID)
    })
    .unwrap();
    stored.as_object_mut().unwrap().remove("platform_repos");
    assert!(stored["candidates"][0].get("platform_verdicts").is_none());
    let game: Game = serde_json::from_value(stored).unwrap();

    let runner = PlatformRunner::failing(&[(Linux, "a", "BUILD_BLOCKED: needs an SDK")]);
    let lab = Lab::new(game, runner).await;
    let game = lab.build().await;

    assert_eq!(lab.built(), builds(&[(Windows, "a"), (Linux, "a"), (Linux, "b")]));
    assert_eq!(game.repo.as_ref().unwrap().name, "owner/a");
    assert_eq!(project_of(&game, Windows), "owner/a");
    assert_eq!(project_of(&game, Linux), "owner/b");
    assert!(verdict_of(&game, "a", Windows).is_viable());
    assert!(!verdict_of(&game, "a", Linux).is_viable());
}

#[tokio::test]
async fn selecting_a_candidate_skips_the_platforms_that_cannot_build_it() {
    let mut chosen = candidate("b", &[Windows]);
    chosen.discard_for(Windows, "blocked before", &[Windows, Linux]);
    let game = game_with("a", "a", vec![candidate("a", &[Windows, Linux]), chosen]);
    let lab = Lab::new(game, PlatformRunner::default()).await;

    let game = perform_update_game(&lab.state, GAME_ID, None, false, Some(&url("b")), None)
        .await
        .unwrap();
    assert_eq!(project_of(&game, Windows), "owner/b");
    assert_eq!(project_of(&game, Linux), "owner/a");
    assert!(verdict_of(&game, "b", Windows).is_viable(), "it can be tried again");
    let windows = game.assignment_for_target(Windows).unwrap();
    assert_eq!(windows.strategy.as_ref().unwrap().packaging, "b windows");
}

/// Without assignments, every platform follows the main project of the game.
#[tokio::test]
async fn selecting_a_candidate_does_not_give_it_to_a_platform_without_assignment_that_cannot_build_it()
{
    let candidates = vec![candidate("a", &[Windows, Linux]), candidate("b", &[Windows])];
    let mut game = game_with("a", "a", candidates);
    game.platform_repos.clear();
    let mut without_project = game.clone();
    without_project.repo = None;
    let mut infeasible_too = game.clone();
    infeasible_too.candidates[0] = candidate("a", &[Windows]);

    for (game, expected) in [
        (game, Some("owner/a")),
        (without_project, None),
        (infeasible_too, None),
    ] {
        let lab = Lab::new(game, PlatformRunner::default()).await;
        let game = perform_update_game(&lab.state, GAME_ID, None, false, Some(&url("b")), None)
            .await
            .unwrap();
        assert_eq!(project_of(&game, Windows), "owner/b");
        assert_eq!(game.repo_for_target(Linux).map(|r| r.name.as_str()), expected);
        if expected.is_some() {
            assert_eq!(game.strategy_for_target(Linux).unwrap().packaging, "assigned");
        }
    }
}

#[tokio::test]
async fn a_verdict_without_strategy_never_uses_the_one_of_another_project() {
    for (general, expected) in [(Some(strategy("general")), "general"), (None, "")] {
        let mut next = candidate("b", &[Linux]);
        next.strategy = general;
        next.platform_verdicts[1].strategy = None;
        let game = game_with("a", "a", vec![candidate("a", &[Windows, Linux]), next]);
        let runner = PlatformRunner::failing(&[(Linux, "a", "BUILD_BLOCKED: needs an SDK")]);
        let lab = Lab::new(game, runner).await;
        lab.build().await;

        assert_eq!(lab.built(), builds(&[(Windows, "a"), (Linux, "a"), (Linux, "b")]));
        assert_eq!(lab.runner.packaging.lock().unwrap()[2], expected);
    }
}

async fn search(lab: &Lab) -> Game {
    let service = &lab.state.discovery_service;
    service.run_discovery(GAME_ID, DiscoveryFollowUp::None).await.unwrap().game
}

#[tokio::test]
async fn a_build_after_a_search_without_results_searches_again() {
    let earlier = game_with("a", "a", vec![candidate("a", &[Windows, Linux])]);
    let lab = Lab::with_ai(earlier.clone(), PlatformRunner::default(), FakeAiProvider::not_found());
    let searched = search(&lab.await).await;
    assert_eq!(searched.status, GameStatus::NoProjectFound);

    // Older versions kept the main project, although no platform had one
    let mut stored = earlier;
    stored.status = GameStatus::NoProjectFound;
    stored.platform_repos = [Windows, Linux].map(PlatformRepoAssignment::without_project).to_vec();

    for game in [searched, stored] {
        let ai = FakeAiProvider::not_found();
        let lab = Lab::with_ai(game.clone(), PlatformRunner::default(), ai).await;
        let still_nothing = lab.build().await;
        assert_eq!(still_nothing.status, GameStatus::NoProjectFound);
        assert!(still_nothing.error_diagnosis.is_none());
        assert!(!still_nothing.has_any_project() && lab.built().is_empty());

        let lab = Lab::with_ai(game, PlatformRunner::default(), FakeAiProvider::found()).await;
        let found = lab.build().await;
        assert_eq!(found.status, GameStatus::Ready, "{:?}", found.error_diagnosis);
        assert!(found.os_ready.windows && found.os_ready.linux);
        assert_eq!(lab.built().len(), 2);
    }
}

#[tokio::test]
async fn a_built_game_can_be_built_again_after_a_search_without_results() {
    let game = game_with("a", "a", vec![candidate("a", &[Windows, Linux])]);
    let lab = Lab::with_ai(game, PlatformRunner::default(), FakeAiProvider::not_found()).await;
    lab.build().await;
    let searched = search(&lab).await;
    assert_eq!(searched.status, GameStatus::Ready);
    assert!(searched.has_build && searched.candidates.is_empty());

    let game = lab.build().await;
    assert_eq!(game.status, GameStatus::Ready);
    let twice = [(Windows, "a"), (Linux, "a"), (Windows, "a"), (Linux, "a")];
    assert_eq!(lab.built(), builds(&twice));
}

#[test]
fn verdicts_are_carried_forward_for_each_platform() {
    let deterministic = |name: &str| {
        let mut found = candidate(name, &[Windows, Linux]);
        for verdict in &mut found.platform_verdicts {
            verdict.feasibility_source =
                Some(ProjectCandidate::FEASIBILITY_SOURCE_DETERMINISTIC.to_string());
        }
        found
    };

    // Infeasible for Linux and blocked for Windows
    let mut previous = candidate("a", &[Windows]);
    previous.discard_for(Windows, "needs an SDK", &[Windows, Linux]);
    let mut found = deterministic("a");
    found.carry_forward_from(&previous);
    assert!(!found.verdict_for(Linux).feasible);
    assert!(found.verdict_for(Linux).discarded_reason.is_none());
    assert!(found.verdict_for(Windows).feasible);
    assert_eq!(found.discarded_reason.as_deref(), Some("needs an SDK"));

    // A new commit can be tried again, but the verdict of the AI stays
    let mut found = deterministic("a");
    found.repo.commit_hash = "def5678".to_string();
    found.carry_forward_from(&previous);
    assert!(found.is_viable() && !found.verdict_for(Linux).feasible);

    // Not listed is not the same as judged infeasible
    let mut previous = candidate("a", &[Windows]).evaluated_for(Windows);
    previous.mark_unlisted_platforms(&[Windows, Linux]);
    assert!(!previous.verdict_for(Linux).feasible);
    let mut found = deterministic("a");
    found.carry_forward_from(&previous);
    assert!(found.verdict_for(Linux).is_viable());
}

#[test]
fn verdicts_deserialize_without_their_optional_fields() {
    let mut stored = serde_json::to_value(legacy_candidate("a")).unwrap();
    stored["platform_verdicts"] = json!([{ "target_os": "linux", "feasible": false }]);
    let candidate: ProjectCandidate = serde_json::from_value(stored).unwrap();
    assert!(!candidate.verdict_for(Linux).feasible);
    assert!(candidate.verdict_for(Windows).is_viable());
}

const OTHER_CONSOLE: &str = "INCOMPATIBLE: it is a Nintendo 3DS project";

#[tokio::test]
async fn a_project_of_another_console_is_replaced_and_later_commits_do_not_bring_it_back() {
    let both = [Windows, Linux];
    let candidates = vec![candidate("a", &[Windows]), candidate("b", &both), candidate("c", &both)];
    let runner = PlatformRunner::failing(&[(Linux, "b", OTHER_CONSOLE)]);
    let lab = Lab::new(game_with("a", "b", candidates), runner).await;
    let game = lab.build().await;

    assert_eq!(lab.built(), builds(&[(Windows, "a"), (Linux, "b"), (Linux, "c")]));
    assert_eq!(game.status, GameStatus::Ready);
    assert_eq!(project_of(&game, Windows), "owner/a");
    assert_eq!(project_of(&game, Linux), "owner/c");
    let refused = verdict_of(&game, "b", Linux);
    assert!(!refused.feasible);
    assert_eq!(refused.feasibility_reason.as_deref(), Some("it is a Nintendo 3DS project"));
    assert!(verdict_of(&game, "b", Windows).is_viable());

    // Not even if the AI lists the project again
    let earlier = game.candidates.iter().find(|c| c.matches_url(&url("b"))).unwrap();
    let mut found_again = candidate("b", &both);
    found_again.repo.commit_hash = "def5678".to_string();
    found_again.carry_forward_from(earlier);
    assert!(!found_again.verdict_for(Linux).feasible);
    assert!(found_again.verdict_for(Windows).is_viable());

    // Only an admin that selects it by hand
    let game = perform_update_game(&lab.state, GAME_ID, None, false, Some(&url("b")), None)
        .await
        .unwrap();
    assert_eq!(project_of(&game, Linux), "owner/b");
    assert!(verdict_of(&game, "b", Linux).is_viable());
}

#[tokio::test]
async fn a_wrong_project_without_a_replacement_is_not_built_again() {
    let mut without_candidates = game_with("a", "a", Vec::new());
    without_candidates.platform_repos.clear();
    for game in [game_with("a", "a", vec![candidate("a", &[Windows, Linux])]), without_candidates] {
        let runner = PlatformRunner::failing(&[
            (Windows, "a", OTHER_CONSOLE),
            (Linux, "a", OTHER_CONSOLE),
        ]);
        let lab = Lab::new(game, runner).await;
        let game = lab.build().await;

        // The answer for the first platform is enough
        assert_eq!(lab.built(), builds(&[(Windows, "a")]));
        assert_eq!(game.status, GameStatus::Failed);
        let diagnosis = game.error_diagnosis.as_deref().unwrap();
        assert!(diagnosis.contains("it is a Nintendo 3DS project"), "{diagnosis}");
        assert!(!game.has_any_project() && game.is_failed_without_project());
        assert!([Windows, Linux].iter().all(|os| !verdict_of(&game, "a", *os).feasible));

        lab.build().await;
        assert_eq!(lab.built().len(), 1, "the next build looks for another project first");
    }
}

#[tokio::test]
async fn a_wrong_project_of_one_platform_does_not_change_the_one_that_works() {
    let game = game_with(
        "a",
        "b",
        vec![candidate("a", &[Windows]), candidate("b", &[Linux])],
    );
    let runner = PlatformRunner::failing(&[(Linux, "b", OTHER_CONSOLE)]);
    let lab = Lab::new(game, runner).await;
    let game = lab.build().await;

    assert!(game.os_ready.windows && !game.os_ready.linux);
    assert_eq!(project_of(&game, Windows), "owner/a");
    assert!(game.repo_for_target(Linux).is_none());
    assert_eq!(game.repo.as_ref().unwrap().name, "owner/a");
    let linux = game.assignment_for_target(Linux).unwrap();
    assert_eq!(linux.selection_reason.as_deref(), Some("it is a Nintendo 3DS project"));
}

#[tokio::test]
async fn a_refusal_is_kept_if_the_job_is_cancelled_during_another_platform() {
    for (error, has_other) in [(OTHER_CONSOLE, false), (OTHER_CONSOLE, true), ("BUILD_BLOCKED: needs an SDK", true)] {
        let mut candidates = vec![candidate("a", &[Windows]), candidate("b", &[Linux])];
        candidates.extend(has_other.then(|| candidate("c", &[Windows])));
        let runner = PlatformRunner::failing(&[(Windows, "a", error)]);
        *runner.endless.lock().unwrap() = Some(Linux);
        let lab = Lab::with_ai(game_with("a", "b", candidates), runner, FakeAiProvider::not_found()).await;
        let cancelling = async {
            while lab.built().len() < 2 {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
            lab.state.scheduler.cancel_build(GAME_ID).await.unwrap().unwrap();
        };
        let (game, ()) = tokio::join!(lab.build(), cancelling);
        assert!(!game.status.is_working());
        assert!(!verdict_of(&game, "a", Windows).is_viable(), "{error}");
        assert_eq!(project_of(&game, Linux), "owner/b");
        if has_other {
            assert_eq!(project_of(&game, Windows), "owner/c");
        } else {
            assert_eq!(game.platforms_pending_search(), [Windows]);
        }

        *lab.runner.endless.lock().unwrap() = None;
        lab.build().await;
        let expected = if has_other {
            builds(&[(Windows, "a"), (Linux, "b"), (Windows, "c"), (Linux, "b")])
        } else {
            builds(&[(Windows, "a"), (Linux, "b"), (Linux, "b")])
        };
        assert_eq!(lab.built(), expected, "the refused project is not built again");
    }
}

#[tokio::test]
async fn an_admin_can_select_a_refused_project_that_the_last_search_did_not_list() {
    let game = game_with("a", "b", vec![candidate("a", &[Windows]), candidate("b", &[Linux])]);
    let runner = PlatformRunner::failing(&[(Linux, "b", OTHER_CONSOLE)]);
    let lab = Lab::with_ai(game, runner, FakeAiProvider::found()).await;
    lab.build().await;
    let game = search(&lab).await;
    assert!(verdict_of(&game, "b", Linux).is_refused());
    assert!(!game.candidates.iter().any(|c| c.matches_url(&url("a"))));

    let game = perform_update_game(&lab.state, GAME_ID, None, false, Some(&url("b")), None)
        .await
        .unwrap();
    assert_eq!(project_of(&game, Linux), "owner/b");
    assert_ne!(project_of(&game, Windows), "owner/b");
    assert!(verdict_of(&game, "b", Linux).is_viable());
}

/// A game whose build kept "a" for Windows and refused "b", the only project for Linux.
async fn game_without_linux() -> Game {
    let game = game_with("a", "b", vec![candidate("a", &[Windows]), candidate("b", &[Linux])]);
    let runner = PlatformRunner::failing(&[(Linux, "b", OTHER_CONSOLE)]);
    let lab = Lab::with_ai(game, runner, FakeAiProvider::found()).await;
    let game = lab.build().await;
    assert_eq!(game.platforms_pending_search(), [Linux]);
    assert!(lab.searches().is_empty());
    game
}

#[tokio::test]
async fn a_platform_that_lost_its_project_gets_one_search_in_the_next_build() {
    let game = game_without_linux().await;
    let lab = Lab::with_ai(game, PlatformRunner::default(), FakeAiProvider::not_found()).await;
    for _ in 0..3 {
        let game = lab.build().await;
        assert_eq!(lab.searches(), [[Linux]], "one search, and never for Windows");
        assert!(game.platforms_pending_search().is_empty());
        assert_eq!(game.status, GameStatus::Ready);
        assert_eq!(project_of(&game, Windows), "owner/a");
        assert!(game.repo_for_target(Linux).is_none());
        assert!(verdict_of(&game, "b", Linux).is_refused());
    }
    assert_eq!(lab.built(), builds(&[(Windows, "a"), (Windows, "a"), (Windows, "a")]));
}

#[tokio::test]
async fn the_project_found_for_a_platform_does_not_change_the_other_ones() {
    let before = game_without_linux().await;
    let ai = FakeAiProvider::found();
    let lab = Lab::with_ai(before.clone(), PlatformRunner::default(), ai).await;
    let game = lab.build().await;

    let found = project_of(&game, Linux).to_string();
    let name = found.rsplit('/').next().unwrap();
    assert_eq!(lab.built(), builds(&[(Windows, "a"), (Linux, name)]));
    assert!(game.os_ready.windows && game.os_ready.linux);
    assert!(game.platforms_pending_search().is_empty());
    assert_eq!(project_of(&game, Windows), "owner/a");
    assert_eq!(game.repo.as_ref().unwrap().name, "owner/a");
    assert_eq!(game.strategy.as_ref().unwrap().packaging, "assigned");
    assert!(verdict_of(&game, "a", Windows).is_viable());
    assert!(verdict_of(&game, "b", Linux).is_refused());
    assert_eq!(game.candidates.len(), before.candidates.len() + 1);
}

/// The AI or GitHub can be down for a long time: the good projects are still built.
#[tokio::test]
async fn a_search_that_cannot_be_completed_is_tried_again_only_by_a_build_of_a_user() {
    let unfinished = || FakeAiProvider { is_inconclusive: true, ..FakeAiProvider::not_found() };
    for ai in [FakeAiProvider::failing(), unfinished()] {
        let lab = Lab::with_ai(game_without_linux().await, PlatformRunner::default(), ai).await;
        for attempts in 1..=2 {
            let game = lab.build().await;
            assert_eq!(lab.searches().len(), attempts);
            assert_eq!(game.platforms_pending_search(), [Linux]);
            assert_eq!(game.status, GameStatus::Ready);
            assert_eq!(lab.built().len(), attempts, "Windows is built anyway");
        }

        lab.state.scheduler.start_background_loops();
        lab.run_job(false, None).await; // as the periodic check does
        assert_eq!(lab.built().len(), 3);
        lab.run_job(true, Some(vec![Windows])).await;
        assert_eq!(lab.built().len(), 4);
        assert_eq!(lab.searches().len(), 2);
        let game = lab.run_job(true, None).await;
        assert_eq!(lab.searches().len(), 3);
        assert_eq!(game.platforms_pending_search(), [Linux]);
    }
}

#[tokio::test]
async fn a_build_only_for_the_platform_that_lost_its_project_keeps_the_other_ones() {
    for (ai, status, is_pending) in [
        (FakeAiProvider::found(), GameStatus::Ready, false),
        (FakeAiProvider::not_found(), GameStatus::Ready, false),
        (FakeAiProvider::failing(), GameStatus::Ready, true),
    ] {
        let is_found = ai.should_find;
        let lab = Lab::with_ai(game_without_linux().await, PlatformRunner::default(), ai).await;
        lab.state.scheduler.start_background_loops();
        let game = lab.run_job(true, Some(vec![Linux])).await;
        assert_eq!(lab.searches(), [[Linux]]);
        assert_eq!(lab.built().len(), usize::from(is_found));
        assert_eq!(game.repo_for_target(Linux).is_some(), is_found);
        assert_eq!(project_of(&game, Windows), "owner/a");
        assert_eq!(!game.platforms_pending_search().is_empty(), is_pending);
        assert_eq!(game.status, status, "{:?}", game.error_diagnosis);
    }
}

/// Steam Deck has no project either, but no build refused one for it.
#[tokio::test]
async fn a_job_without_any_project_searches_once_for_all_its_platforms() {
    use TargetOs::Steamdeck;
    let finds_for = |os| FakeAiProvider { finds_only_for: Some(os), ..FakeAiProvider::found() };
    for (ai, found) in [
        (finds_for(Steamdeck), Some(Steamdeck)),
        (finds_for(Linux), Some(Linux)),
        (FakeAiProvider::not_found(), None),
    ] {
        let mut game = game_without_linux().await;
        game.platform_repos.push(PlatformRepoAssignment::without_project(Steamdeck));
        let lab = Lab::with_ai(game, PlatformRunner::default(), ai).await;
        let settings = &lab.state.settings_repo;
        let mut enabled = settings.get_settings().await.unwrap();
        enabled.target_os.steamdeck = true;
        settings.save_settings(&enabled).await.unwrap();
        lab.state.scheduler.start_background_loops();

        let game = lab.run_job(true, Some(vec![Linux, Steamdeck])).await;
        assert_eq!(lab.searches(), [[Linux, Steamdeck]]);
        let built: Vec<TargetOs> = lab.built().into_iter().map(|(os, _)| os).collect();
        assert_eq!(built, Vec::from_iter(found));
        for os in [Linux, Steamdeck] {
            assert_eq!(game.repo_for_target(os).is_some(), found == Some(os));
        }
        assert_eq!(project_of(&game, Windows), "owner/a");
        assert!(game.platforms_pending_search().is_empty());

        // With a project in the job, only the platforms with the mark are searched
        lab.run_job(true, None).await;
        assert_eq!(lab.searches().len(), 1);
    }
}

#[tokio::test]
async fn a_candidate_that_the_limit_left_untried_is_built_before_a_search() {
    let names = ["b", "c", "d", "e"];
    let mut candidates = vec![candidate("a", &[Windows])];
    candidates.extend(names.map(|name| candidate(name, &[Linux])));
    let failures = names.map(|name| (Linux, name, OTHER_CONSOLE));
    let runner = PlatformRunner::failing(&failures);
    let lab = Lab::with_ai(game_with("a", "b", candidates), runner, FakeAiProvider::not_found()).await;

    let game = lab.build().await;
    assert_eq!(lab.built(), builds(&[(Windows, "a"), (Linux, "b"), (Linux, "c"), (Linux, "d")]));
    assert_eq!(project_of(&game, Linux), "owner/e");
    assert_eq!(project_of(&game, Windows), "owner/a");
    assert!(game.platforms_pending_search().is_empty());

    let game = lab.build().await;
    assert_eq!(lab.built()[4..], builds(&[(Windows, "a"), (Linux, "e")]));
    assert!(lab.searches().is_empty());
    assert_eq!(game.platforms_pending_search(), [Linux], "now there is none left");
}

#[tokio::test]
async fn a_search_of_the_whole_game_or_a_selection_also_ends_the_wait() {
    for (is_inconclusive, pending) in [(false, vec![]), (true, vec![Linux])] {
        let ai = FakeAiProvider { is_inconclusive, ..FakeAiProvider::not_found() };
        let lab = Lab::with_ai(game_without_linux().await, PlatformRunner::default(), ai).await;
        let game = search(&lab).await;
        assert_eq!(lab.searches(), [[Windows, Linux]]);
        assert_eq!(game.platforms_pending_search(), pending);
    }

    let lab = Lab::new(game_without_linux().await, PlatformRunner::default()).await;
    let game = perform_update_game(&lab.state, GAME_ID, None, false, Some(&url("b")), None)
        .await
        .unwrap();
    assert!(game.platform_repos.iter().all(|p| !p.search_pending));
}

#[tokio::test]
async fn a_search_for_one_platform_also_limits_the_refused_projects() {
    let mut game = game_without_linux().await;
    let refused = game.candidates.iter().find(|c| c.matches_url(&url("b"))).unwrap().clone();
    for i in 0..25 {
        let mut old = refused.clone();
        old.repo.url = url(&format!("old-{i}"));
        // "b" can still be used for Windows, so it does not count
        old.platform_verdicts.retain(|v| v.is_refused());
        game.candidates.push(old);
    }
    let lab = Lab::with_ai(game, PlatformRunner::default(), FakeAiProvider::not_found()).await;
    let game = lab.build().await;
    assert_eq!(game.candidates.iter().filter(|c| c.is_only_refused()).count(), 20);
    assert!(verdict_of(&game, "a", Windows).is_viable());
}

/// The project is the right one, and works after an upload. A project that replaces it would stay.
#[tokio::test]
async fn missing_system_data_is_explained_and_the_project_stays() {
    let both = [Windows, Linux];
    let missing = "BUILD_BLOCKED: SYSTEM_DATA: upload the firmware for the Mii data";
    let runner = PlatformRunner::failing(&[(Windows, "a", missing), (Linux, "a", missing)]);
    let game = game_with("a", "a", vec![candidate("a", &both), candidate("b", &both)]);
    let lab = Lab::new(game, runner).await;
    let game = lab.build().await;

    assert_eq!(lab.built(), builds(&[(Windows, "a")]));
    assert_eq!(game.status, GameStatus::Failed);
    let diagnosis = game.error_diagnosis.as_deref().unwrap();
    for text in ["cannot start without data", "upload the firmware for the Mii", "Settings"] {
        assert!(diagnosis.contains(text), "{diagnosis}");
    }
    assert!(both.iter().all(|os| verdict_of(&game, "a", *os).is_viable()));
}

/// Another project of the same game can need the same version, so trying them all would only spend
/// the quota of the AI.
#[tokio::test]
async fn a_dump_of_the_wrong_version_is_explained_without_trying_other_projects() {
    let both = [Windows, Linux];
    let wrong_dump = "WRONG_DUMP: it needs update 1.2.0";
    let runner =
        PlatformRunner::failing(&[(Windows, "a", wrong_dump), (Linux, "a", wrong_dump)]);
    let game = game_with("a", "a", vec![candidate("a", &both), candidate("b", &both)]);
    let lab = Lab::new(game, runner).await;
    let game = lab.build().await;

    assert_eq!(lab.built(), builds(&[(Windows, "a")]));
    assert_eq!(game.status, GameStatus::Failed);
    let diagnosis = game.error_diagnosis.as_deref().unwrap();
    assert!(diagnosis.contains("The uploaded dump is not the one"), "{diagnosis}");
    assert!(diagnosis.contains("it needs update 1.2.0"), "{diagnosis}");
    assert_eq!(project_of(&game, Windows), "owner/a");
    assert_eq!(project_of(&game, Linux), "owner/a");
    assert!(both.iter().all(|os| verdict_of(&game, "a", *os).is_viable()));
}
