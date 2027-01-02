//! A game must never stay in a working status without a job behind it.

#[allow(dead_code)]
mod fakes;

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::local::database::init_database;
use recompilerr_server::data::model::app_settings::AppSettings;
use recompilerr_server::data::model::blackout_window::BlackoutWindow;
use recompilerr_server::data::model::build_artifact::BuildArtifact;
use recompilerr_server::data::model::build_strategy::BuildStrategy;
use recompilerr_server::data::model::console_id::ConsoleId;
use recompilerr_server::data::model::game::Game;
use recompilerr_server::data::model::game_repo_info::GameRepoInfo;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::model::platform_repo_assignment::PlatformRepoAssignment;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::data::model::target_os_flags::TargetOsFlags;
use recompilerr_server::data::repo::game_repository::GameRepository;
use recompilerr_server::data::repo::game_repository_impl::GameRepositoryImpl;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::ai::discovery_service::DiscoveryFollowUp;
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use recompilerr_server::engine::scheduler::recomp_scheduler::MAX_JOB_INTERRUPTIONS;
use tempfile::TempDir;
use tokio::sync::Semaphore;

use fakes::fake_ai_provider::FakeAiProvider;
use fakes::fake_artifact_repository::FakeArtifactRepository;
use fakes::fake_build_runner::FakeBuildRunner;
use fakes::fake_game_repository::FakeGameRepository;
use fakes::fake_settings_repository::FakeSettingsRepository;
use fakes::fake_user_repository::FakeUserRepository;

/// The commit that `FakeAiProvider` always finds.
const LATEST: &str = "abc1234";
const OLD_CHECK: &str = "2020-01-01T00:00:00+00:00";

struct Lab {
    state: AppState,
    games: Arc<FakeGameRepository>,
    _tmp: TempDir,
}

impl Lab {
    /// No background loops: queued jobs stay in the queue, where the tests can see them.
    fn new(ai: FakeAiProvider, settings: AppSettings) -> Self {
        let tmp = TempDir::new().unwrap();
        let games = Arc::new(FakeGameRepository::new());
        let state = AppState::from_parts(
            Arc::new(ServerConfig::for_temp_dir(tmp.path(), false).unwrap()),
            Arc::new(FakeUserRepository::new()),
            Arc::clone(&games) as Arc<dyn GameRepository>,
            Arc::new(FakeArtifactRepository::new()),
            Arc::new(FakeSettingsRepository::new(settings)),
            Arc::new(ConsoleRegistry::new_default()),
            Arc::new(ai),
            Arc::new(FakeBuildRunner::succeeding()),
        );
        Self {
            state,
            games,
            _tmp: tmp,
        }
    }

    async fn add(&self, game: Game) {
        self.games.upsert(&game).await.unwrap();
    }

    async fn game(&self, id: &str) -> Game {
        self.games.find_by_id(id).await.unwrap().unwrap()
    }

    async fn search(&self, id: &str, auto_compile_after: bool) -> Game {
        self.state
            .scheduler
            .trigger_discovery(id.to_string(), auto_compile_after)
            .await
            .unwrap()
    }

    async fn wait_until(&self, id: &str, ready: impl Fn(&Game) -> bool) -> Game {
        for _ in 0..500 {
            let game = self.game(id).await;
            if ready(&game) {
                return game;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("timed out, game is {:?}", self.game(id).await);
    }

    async fn wait_until_not_searching(&self, id: &str) -> Game {
        self.wait_until(id, |g| g.status != GameStatus::Searching)
            .await
    }

    async fn queue_len(&self) -> usize {
        self.state.scheduler.queue_len().await
    }
}

fn settings(auto_recompile: bool) -> AppSettings {
    AppSettings {
        auto_recompile,
        ..Default::default()
    }
}

fn new_game(id: &str) -> Game {
    let now = Utc::now().to_rfc3339();
    Game {
        id: id.to_string(),
        console_id: ConsoleId::Switch,
        title: "Sample Game".to_string(),
        initials: "SG".to_string(),
        title_id: "0100000000000000".to_string(),
        cover_url: None,
        cover_path: None,
        rom_path: None,
        rom_file_name: None,
        rom_size_bytes: 0,
        rom_encrypted: false,
        status: GameStatus::Uncompiled,
        progress: 0,
        progress_label: None,
        phase_index: 0,
        queue_position: None,
        stalled_since: None,
        build_activity: None,
        has_build: false,
        latest_build_size_bytes: 0,
        latest_build_at: None,
        os_ready: TargetOsFlags::empty(),
        repo: None,
        platform_repos: vec![],
        last_search_at: None,
        update_summary: None,
        error_diagnosis: None,
        improvements: vec![],
        strategy: None,
        candidates: vec![],
        builds: vec![],
        pending_uploads: vec![],
        deleted_builds: vec![],
        logs: vec![],
        created_at: now.clone(),
        updated_at: now,
    }
}

/// A game with a build of `commit`, last checked long ago.
fn built_game(id: &str, commit: &str) -> Game {
    let mut game = new_game(id);
    game.status = GameStatus::Ready;
    game.progress = 100;
    game.phase_index = 5;
    game.has_build = true;
    game.repo = Some(GameRepoInfo {
        name: "nx-static/sample".to_string(),
        url: "https://github.com/nx-static/sample".to_string(),
        commit_hash: commit.to_string(),
        version: "v1.0.0".to_string(),
        last_check_at: Some(OLD_CHECK.to_string()),
        next_check_at: None,
    });
    game.strategy = Some(BuildStrategy {
        deps: String::new(),
        command: "make".to_string(),
        packaging: String::new(),
    });
    game.builds = vec![BuildArtifact {
        id: format!("art-{}", id),
        game_id: id.to_string(),
        version: "v1.0.0".to_string(),
        commit_hash: commit.to_string(),
        target_os: TargetOs::Windows,
        gpu_vendor: None,
        file_name: "sample.zip".to_string(),
        file_path: "sample.zip".to_string(),
        size_bytes: 1,
        sha256: "00".to_string(),
        is_current: true,
        created_at: Utc::now().to_rfc3339(),
        encrypted: false,
        repo_name: None,
        repo_url: None,
    }];
    game
}

fn last_check(game: &Game) -> &str {
    game.repo
        .as_ref()
        .and_then(|r| r.last_check_at.as_deref())
        .unwrap()
}

#[tokio::test]
async fn manual_search_of_a_game_without_builds_ends_uncompiled_with_its_project() {
    let lab = Lab::new(FakeAiProvider::found(), settings(true));
    lab.add(new_game("g")).await;

    assert_eq!(lab.search("g", false).await.status, GameStatus::Searching);

    let game = lab.wait_until_not_searching("g").await;
    assert_eq!(game.status, GameStatus::Uncompiled);
    assert_eq!(game.progress, 0);
    assert!(game.progress_label.is_none());
    assert!(game.repo.is_some() && game.strategy.is_some());
    assert_eq!(lab.queue_len().await, 0);
}

#[tokio::test]
async fn manual_search_of_a_built_game_never_builds_it() {
    for auto_recompile in [false, true] {
        let lab = Lab::new(FakeAiProvider::found(), settings(auto_recompile));
        lab.add(built_game("same", LATEST)).await;
        lab.add(built_game("old", "0000001")).await;
        lab.search("same", false).await;
        lab.search("old", false).await;

        let same = lab.wait_until_not_searching("same").await;
        assert_eq!(same.status, GameStatus::Ready);
        assert_eq!(same.progress, 100);
        let old = lab.wait_until_not_searching("old").await;
        assert_eq!(old.status, GameStatus::UpdateAvailable);

        // The pending update is still there after searching again
        lab.search("old", false).await;
        let old = lab.wait_until_not_searching("old").await;
        assert_eq!(old.status, GameStatus::UpdateAvailable);
        assert_eq!(lab.queue_len().await, 0);
    }
}

#[tokio::test]
async fn upload_with_auto_recompile_queues_the_build_only_if_a_project_is_found() {
    let lab = Lab::new(FakeAiProvider::found(), settings(false));
    lab.add(new_game("g")).await;
    lab.search("g", true).await;
    lab.wait_until("g", |g| g.status == GameStatus::Queued).await;
    assert_eq!(lab.queue_len().await, 1);

    let lab = Lab::new(FakeAiProvider::not_found(), settings(false));
    lab.add(new_game("g")).await;
    lab.search("g", true).await;
    let game = lab.wait_until_not_searching("g").await;
    assert_eq!(game.status, GameStatus::NoProjectFound);
    assert_eq!(lab.queue_len().await, 0);
}

#[tokio::test]
async fn periodic_check_without_changes_keeps_the_game_ready() {
    for ai in [FakeAiProvider::found(), FakeAiProvider::not_found()] {
        let lab = Lab::new(ai, settings(true));
        lab.add(built_game("g", LATEST)).await;
        lab.state.scheduler.run_periodic_check(7).await;

        let game = lab.game("g").await;
        assert_eq!(game.status, GameStatus::Ready);
        assert_ne!(last_check(&game), OLD_CHECK);
        assert_eq!(lab.queue_len().await, 0);
    }
}

#[tokio::test]
async fn periodic_check_with_a_new_commit_follows_auto_recompile() {
    let lab = Lab::new(FakeAiProvider::found(), settings(true));
    lab.add(built_game("g", "0000001")).await;
    lab.state.scheduler.run_periodic_check(7).await;
    assert_eq!(lab.game("g").await.status, GameStatus::Queued);
    assert_eq!(lab.queue_len().await, 1);

    let lab = Lab::new(FakeAiProvider::found(), settings(false));
    lab.add(built_game("g", "0000001")).await;
    lab.state.scheduler.run_periodic_check(7).await;
    assert_eq!(lab.game("g").await.status, GameStatus::UpdateAvailable);
    assert_eq!(lab.queue_len().await, 0);
}

/// A game without a project. Without a date, it was last searched before the date was stored.
fn unknown_game(last_search_at: Option<String>) -> Game {
    Game {
        status: GameStatus::NoProjectFound,
        last_search_at,
        ..new_game("g")
    }
}

fn days_ago(days: i64) -> Option<String> {
    Some((Utc::now() - chrono::Duration::days(days)).to_rfc3339())
}

/// Searches of `FakeAiProvider` that found nothing for the game.
fn searches(game: &Game) -> usize {
    let logs = game.logs.iter();
    logs.filter(|l| l.msg.contains("0 repos found")).count()
}

#[tokio::test]
async fn games_without_a_project_are_searched_again_at_the_interval() {
    let lab = Lab::new(FakeAiProvider::not_found(), settings(true));
    let scheduler = &lab.state.scheduler;

    lab.add(unknown_game(days_ago(6))).await;
    scheduler.run_periodic_check(7).await;
    assert_eq!(searches(&lab.game("g").await), 0);

    // An old date and no date at all: one search, and then not until the next interval
    for last_search_at in [days_ago(8), None] {
        lab.add(unknown_game(last_search_at)).await;
        scheduler.run_periodic_check(7).await;
        scheduler.run_periodic_check(7).await;
        let game = lab.game("g").await;
        assert_eq!(searches(&game), 1);
        assert_eq!(game.status, GameStatus::NoProjectFound);
        assert!(game.last_search_at.is_some());
    }
}

#[tokio::test]
async fn a_search_by_hand_counts_for_the_interval() {
    let lab = Lab::new(FakeAiProvider::not_found(), settings(true));
    lab.add(new_game("g")).await;
    lab.search("g", false).await;
    lab.wait_until_not_searching("g").await;
    lab.state.scheduler.run_periodic_check(7).await;
    assert_eq!(searches(&lab.game("g").await), 1);
}

#[tokio::test]
async fn a_project_that_appears_later_is_found_by_the_periodic_check() {
    let lab = Lab::new(FakeAiProvider::found(), settings(true));
    lab.add(unknown_game(None)).await;
    lab.state.scheduler.run_periodic_check(7).await;
    let game = lab.game("g").await;
    assert!(game.repo.is_some());
    // Only games that already have a build are built automatically
    assert_eq!(game.status, GameStatus::Uncompiled);
    assert_eq!(lab.queue_len().await, 0);
}

#[tokio::test]
async fn a_failed_search_is_tried_again_in_the_next_check() {
    let lab = Lab::new(FakeAiProvider::failing(), settings(true));
    lab.add(unknown_game(None)).await;
    lab.state.scheduler.run_periodic_check(7).await;
    let game = lab.game("g").await;
    assert_eq!(game.status, GameStatus::NoProjectFound);
    assert_eq!(game.last_search_at, None);
}

/// A provider that finds nothing, and waits for a permit before each answer.
fn not_found_when_released(gate: &Arc<Semaphore>) -> FakeAiProvider {
    FakeAiProvider {
        gate: Some(Arc::clone(gate)),
        ..Default::default()
    }
}

/// The periodic check looks for the project of the game once, and not again until the next interval.
async fn assert_searched_once_by_the_periodic_check(lab: &Lab, gate: &Semaphore) {
    gate.add_permits(10);
    let before = searches(&lab.game("g").await);
    for _ in 0..3 {
        lab.state.scheduler.run_periodic_check(7).await;
    }
    let game = lab.game("g").await;
    assert_eq!(searches(&game), before + 1);
    assert_eq!(game.status, GameStatus::NoProjectFound);
    assert_eq!(lab.queue_len().await, 0);
}

#[tokio::test]
async fn cancelling_a_job_keeps_a_game_without_a_project_in_the_periodic_check() {
    for cancel_while_queued in [true, false] {
        for (last_search_at, expected) in [
            (days_ago(8), GameStatus::NoProjectFound),
            (None, GameStatus::Uncompiled), // never searched
        ] {
            let gate = Arc::new(Semaphore::new(0));
            let lab = Lab::new(not_found_when_released(&gate), settings(true));
            let was_searched = last_search_at.is_some();
            lab.add(if was_searched { unknown_game(last_search_at.clone()) } else { new_game("g") })
                .await;

            let scheduler = &lab.state.scheduler;
            let working = if cancel_while_queued {
                GameStatus::Queued
            } else {
                scheduler.start_background_loops();
                GameStatus::Searching
            };
            scheduler.enqueue_recompile("g".to_string(), true).await.unwrap();
            lab.wait_until("g", |g| g.status == working).await;

            let cancelled = scheduler.cancel_build("g").await.unwrap().unwrap();
            assert_eq!(cancelled.status, expected, "from {working:?}");
            assert_eq!(cancelled.last_search_at, last_search_at);
            assert_eq!((cancelled.progress, cancelled.queue_position), (0, None));
            assert_eq!(cancelled.phase_index, u8::from(was_searched));
            assert!(lab.games.list_jobs().await.unwrap().is_empty());

            if was_searched {
                assert_searched_once_by_the_periodic_check(&lab, &gate).await;
            } else {
                scheduler.run_periodic_check(7).await;
                assert_eq!(lab.game("g").await.status, GameStatus::Uncompiled);
            }
        }
    }
}

#[tokio::test]
async fn cancelling_a_job_keeps_a_failed_game_without_a_project_failed() {
    for cancel_while_queued in [true, false] {
        for last_search_at in [None, days_ago(20)] {
            let gate = Arc::new(Semaphore::new(0));
            let lab = Lab::new(not_found_when_released(&gate), settings(true));
            lab.add(Game { last_search_at: last_search_at.clone(), ..failed_game(8) }).await;

            let scheduler = &lab.state.scheduler;
            let working = if cancel_while_queued {
                GameStatus::Queued
            } else {
                scheduler.start_background_loops();
                GameStatus::Searching
            };
            scheduler.enqueue_recompile("g".to_string(), true).await.unwrap();
            lab.wait_until("g", |g| g.status == working).await;

            let cancelled = scheduler.cancel_build("g").await.unwrap().unwrap();
            assert_eq!(cancelled.status, GameStatus::Failed, "from {working:?}");
            assert_eq!(cancelled.error_diagnosis.as_deref(), Some(DIAGNOSIS));
            assert_eq!(cancelled.last_search_at, last_search_at);
            assert_eq!((cancelled.progress, cancelled.queue_position), (0, None));
            assert!(lab.games.list_jobs().await.unwrap().is_empty());

            // Still in the periodic check: not due yet, and searched once when it is
            gate.add_permits(10);
            scheduler.run_periodic_check(7).await;
            assert_eq!(searches(&lab.game("g").await), 0);
            lab.add(Game { updated_at: days_ago(8).unwrap(), ..lab.game("g").await }).await;
            assert_searched_once_by_the_periodic_check(&lab, &gate).await;
            assert_eq!(lab.game("g").await.error_diagnosis, None);
        }
    }
}

#[tokio::test]
async fn a_restart_and_a_cancellation_keep_a_queued_failed_game_failed() {
    let lab = Lab::new(FakeAiProvider::not_found(), settings(true));
    lab.add(failed_game(8)).await;
    let scheduler = &lab.state.scheduler;
    scheduler.enqueue_recompile("g".to_string(), true).await.unwrap();
    scheduler.recover_interrupted_jobs().await.unwrap();
    assert_eq!(lab.game("g").await.status, GameStatus::Queued);
    let cancelled = scheduler.cancel_build("g").await.unwrap().unwrap();
    assert_still_failed(&cancelled, 0);
}

/// Older versions left the diagnosis in games that they took out of `failed`.
#[tokio::test]
async fn only_the_diagnosis_of_a_failed_game_without_a_project_survives_a_cancelled_job() {
    let stale = Game { status: GameStatus::Uncompiled, ..failed_game(8) };
    let with_project = Game { repo: built_game("g", LATEST).repo, ..failed_game(8) };
    for game in [stale, with_project] {
        let lab = Lab::new(FakeAiProvider::not_found(), settings(true));
        lab.add(game).await;
        let scheduler = &lab.state.scheduler;
        scheduler.enqueue_recompile("g".to_string(), true).await.unwrap();
        let cancelled = scheduler.cancel_build("g").await.unwrap().unwrap();
        assert_eq!(cancelled.status, GameStatus::Uncompiled);
        assert_eq!(cancelled.error_diagnosis, None);
    }
}

#[tokio::test]
async fn cancelling_a_recent_search_does_not_bring_the_next_check_forward() {
    let lab = Lab::new(FakeAiProvider::not_found(), settings(true));
    lab.add(unknown_game(days_ago(6))).await;
    let scheduler = &lab.state.scheduler;
    scheduler.enqueue_recompile("g".to_string(), true).await.unwrap();
    scheduler.cancel_build("g").await.unwrap().unwrap();
    scheduler.run_periodic_check(7).await;
    let game = lab.game("g").await;
    assert_eq!((game.status, searches(&game)), (GameStatus::NoProjectFound, 0));
}

/// The status before the restart is only known from the data of the game.
#[tokio::test]
async fn a_restart_keeps_a_game_without_a_project_in_the_periodic_check() {
    for (status, has_job) in [
        (GameStatus::Searching, false),
        (GameStatus::Searching, true),
        (GameStatus::Queued, true),
    ] {
        let gate = Arc::new(Semaphore::new(0));
        let lab = Lab::new(not_found_when_released(&gate), settings(true));
        lab.add(Game {
            last_search_at: days_ago(8),
            ..working_game("g", status, None)
        })
        .await;
        if has_job {
            lab.games.save_job("g", true, None, None, None).await.unwrap();
        }

        let scheduler = &lab.state.scheduler;
        scheduler.recover_interrupted_jobs().await.unwrap();
        if has_job {
            assert_eq!(lab.game("g").await.status, GameStatus::Queued);
            scheduler.cancel_build("g").await.unwrap().unwrap();
        }
        assert_eq!(lab.game("g").await.status, GameStatus::NoProjectFound);
        assert_searched_once_by_the_periodic_check(&lab, &gate).await;
    }
}

/// Runs the real loop, with its hourly waits skipped by the paused clock.
#[tokio::test(start_paused = true)]
async fn manual_frequency_never_searches_by_itself() {
    for (frequency, expected) in [("manual", 0), ("weekly", 1)] {
        let settings = AppSettings {
            check_frequency: frequency.to_string(),
            ..Default::default()
        };
        let lab = Lab::new(FakeAiProvider::not_found(), settings);
        lab.add(unknown_game(None)).await;
        lab.state.scheduler.start_background_loops();
        tokio::time::sleep(Duration::from_secs(48 * 3600)).await;
        assert_eq!(searches(&lab.game("g").await), expected, "{frequency}");
    }
}

const DIAGNOSIS: &str = "The AI did not answer";

/// A game whose search failed as a whole, last changed some days ago.
fn failed_game(days: i64) -> Game {
    Game {
        status: GameStatus::Failed,
        error_diagnosis: Some(DIAGNOSIS.to_string()),
        updated_at: days_ago(days).unwrap(),
        ..new_game("g")
    }
}

fn failed_searches(game: &Game) -> usize {
    let logs = game.logs.iter();
    logs.filter(|l| l.msg.contains("Search failed")).count()
}

fn assert_still_failed(game: &Game, attempts: usize) {
    assert_eq!(failed_searches(game), attempts);
    assert_eq!(game.status, GameStatus::Failed);
    assert_eq!(game.error_diagnosis.as_deref(), Some(DIAGNOSIS));
    assert_eq!(game.last_search_at, None); // only for searches that ended
}

#[tokio::test]
async fn failed_games_without_a_project_are_searched_again_once_per_interval() {
    let lab = Lab::new(FakeAiProvider::failing(), settings(true));
    let scheduler = &lab.state.scheduler;
    lab.add(failed_game(6)).await;
    scheduler.run_periodic_check(7).await;
    assert_still_failed(&lab.game("g").await, 0);

    lab.add(failed_game(8)).await;
    for attempts in 1..=3 {
        for _ in 0..3 {
            scheduler.run_periodic_check(7).await;
        }
        let game = lab.game("g").await;
        assert_still_failed(&game, attempts);
        assert_eq!(game.logs.len(), attempts * 2); // the start and the error of each attempt
        // The next interval
        lab.add(Game { updated_at: days_ago(8).unwrap(), ..game }).await;
    }
    assert_eq!(lab.queue_len().await, 0);
}

#[tokio::test]
async fn a_failed_game_gets_the_status_of_a_search_that_ends() {
    for auto_recompile in [false, true] {
        for (ai, expected) in [
            (FakeAiProvider::not_found(), GameStatus::NoProjectFound),
            (FakeAiProvider::found(), GameStatus::Uncompiled),
        ] {
            let lab = Lab::new(ai, settings(auto_recompile));
            lab.add(failed_game(8)).await;
            for _ in 0..3 {
                lab.state.scheduler.run_periodic_check(7).await;
            }
            let game = lab.game("g").await;
            let was_found = expected == GameStatus::Uncompiled;
            assert_eq!(game.status, expected);
            assert_eq!(game.repo.is_some(), was_found);
            assert_eq!(searches(&game), usize::from(!was_found));
            assert_eq!(game.error_diagnosis, None);
            assert!(game.last_search_at.is_some());
            // Only games that already have a build are built automatically
            assert_eq!(lab.queue_len().await, 0);
        }
    }
}

#[tokio::test]
async fn games_that_failed_with_a_project_or_a_build_are_not_searched_again() {
    let built = built_game("g", LATEST);
    let with_project = Game { repo: built.repo.clone(), ..failed_game(8) };
    let assignment = PlatformRepoAssignment {
        repo: built.repo.clone(),
        ..PlatformRepoAssignment::without_project(TargetOs::Linux)
    };
    let with_platform_project = Game { platform_repos: vec![assignment], ..failed_game(8) };
    let with_build = Game { has_build: true, builds: built.builds, ..failed_game(8) };

    let lab = Lab::new(FakeAiProvider::found(), settings(true));
    for game in [with_project, with_platform_project, with_build] {
        lab.add(game).await;
        lab.state.scheduler.run_periodic_check(7).await;
        let game = lab.game("g").await;
        assert_still_failed(&game, 0);
        assert!(game.logs.is_empty());
    }
}

/// Runs the real loop, with its hourly waits skipped by the paused clock.
#[tokio::test(start_paused = true)]
async fn failed_games_follow_the_check_frequency_and_quiet_hours() {
    let frequency = |value: &str| AppSettings {
        check_frequency: value.to_string(),
        ..Default::default()
    };
    for (settings, attempts) in [(frequency("manual"), 0), (always_quiet(), 0), (frequency("weekly"), 1)] {
        let lab = Lab::new(FakeAiProvider::failing(), settings);
        lab.add(failed_game(8)).await;
        lab.state.scheduler.start_background_loops();
        tokio::time::sleep(Duration::from_secs(48 * 3600)).await;
        assert_still_failed(&lab.game("g").await, attempts);
    }
}

#[tokio::test]
async fn a_restart_does_not_bring_the_next_search_of_a_failed_game_forward() {
    let tmp = TempDir::new().unwrap();
    let start = || async {
        let pool = init_database(&tmp.path().join("test.db")).await.unwrap();
        let state = AppState::from_parts(
            Arc::new(ServerConfig::for_temp_dir(tmp.path(), false).unwrap()),
            Arc::new(FakeUserRepository::new()),
            Arc::new(GameRepositoryImpl::new(pool)),
            Arc::new(FakeArtifactRepository::new()),
            Arc::new(FakeSettingsRepository::new(settings(true))),
            Arc::new(ConsoleRegistry::new_default()),
            Arc::new(FakeAiProvider::failing()),
            Arc::new(FakeBuildRunner::succeeding()),
        );
        state.scheduler.recover_interrupted_jobs().await.unwrap();
        state
    };
    let game = |state: AppState| async move {
        state.game_repo.find_by_id("g").await.unwrap().unwrap()
    };

    let state = start().await;
    state.game_repo.upsert(&failed_game(8)).await.unwrap();
    state.scheduler.run_periodic_check(7).await;
    drop(state);
    let state = start().await;
    state.scheduler.run_periodic_check(7).await;
    assert_still_failed(&game(state.clone()).await, 1);

    // The server stops in the middle of an attempt, which counts too
    state.game_repo.upsert(&failed_game(8)).await.unwrap();
    let follow_up = DiscoveryFollowUp::BuildIfUpdated;
    let (searching, _) = state.discovery_service.begin("g", follow_up).await.unwrap();
    assert_eq!(searching.status, GameStatus::Searching);
    drop(state);
    let state = start().await;
    state.scheduler.run_periodic_check(7).await;
    let interrupted = game(state.clone()).await;
    assert_still_failed(&interrupted, 0);
    assert!(interrupted.logs.last().unwrap().msg.contains("restart"));

    // It is still in the periodic check
    let next_interval = Game { updated_at: days_ago(8).unwrap(), ..interrupted };
    state.game_repo.upsert(&next_interval).await.unwrap();
    state.scheduler.run_periodic_check(7).await;
    assert_still_failed(&game(state).await, 1);
}

#[tokio::test]
async fn failed_discovery_restores_the_previous_status() {
    let lab = Lab::new(FakeAiProvider::failing(), settings(true));
    let mut failed = new_game("failed");
    failed.status = GameStatus::Failed;
    failed.error_diagnosis = Some("previous diagnosis".to_string());
    lab.add(failed).await;
    lab.add(built_game("periodic", LATEST)).await;

    lab.search("failed", true).await;
    let game = lab.wait_until_not_searching("failed").await;
    assert_eq!(game.status, GameStatus::Failed);
    assert_eq!(game.error_diagnosis.as_deref(), Some("previous diagnosis"));
    let last_log = game.logs.last().unwrap();
    assert_eq!(last_log.level, "error");
    assert!(last_log.msg.contains("fake provider is down"));

    lab.state.scheduler.run_periodic_check(7).await;
    assert_eq!(lab.game("periodic").await.status, GameStatus::Ready);
    assert_eq!(lab.queue_len().await, 0);
}

#[tokio::test]
async fn failed_discovery_survives_a_locked_database() {
    let gate = Arc::new(Semaphore::new(0));
    let lab = Lab::new(
        FakeAiProvider::found_when_released(Arc::clone(&gate)),
        settings(false),
    );
    lab.add(new_game("g")).await;
    lab.search("g", false).await;
    // The first failure breaks the discovery, the second one the way back
    lab.games.fail_next_updates(2);
    gate.add_permits(1);

    let game = lab.wait_until_not_searching("g").await;
    assert_eq!(game.status, GameStatus::Uncompiled);
    assert!(game.logs.last().unwrap().msg.contains("locked"));
}

#[tokio::test]
async fn an_update_is_kept_when_no_build_is_marked_as_current() {
    for ai in [FakeAiProvider::found(), FakeAiProvider::not_found()] {
        let lab = Lab::new(ai, settings(false));
        let mut game = built_game("g", "0000001");
        game.builds[0].is_current = false;
        game.repo.as_mut().unwrap().commit_hash = LATEST.to_string();
        lab.add(game).await;
        lab.search("g", false).await;
        let game = lab.wait_until_not_searching("g").await;
        assert_eq!(game.status, GameStatus::UpdateAvailable);
    }
}

#[tokio::test]
async fn search_does_nothing_while_the_game_is_being_worked_on() {
    let lab = Lab::new(FakeAiProvider::found(), settings(false));
    for status in [
        GameStatus::Searching,
        GameStatus::Preparing,
        GameStatus::Queued,
        GameStatus::Recompiling,
    ] {
        let mut game = new_game("g");
        game.status = status;
        lab.add(game).await;
        assert_eq!(lab.search("g", false).await.status, status);
        assert!(lab.game("g").await.logs.is_empty());
    }
}

#[tokio::test]
async fn recompile_during_a_search_keeps_the_job_status() {
    let gate = Arc::new(Semaphore::new(0));
    let lab = Lab::new(
        FakeAiProvider::found_when_released(Arc::clone(&gate)),
        settings(false),
    );
    let discovery = &lab.state.discovery_service;

    // What the job did meanwhile, and what the discovery would have done
    for job_status in [GameStatus::Queued, GameStatus::Ready, GameStatus::Failed] {
        for follow_up in [
            DiscoveryFollowUp::None,
            DiscoveryFollowUp::Build,
            DiscoveryFollowUp::BuildIfUpdated,
        ] {
            lab.add(built_game("g", "0000001")).await;
            let (_, run) = discovery.begin("g", follow_up).await.unwrap();
            let mut game = lab
                .state
                .scheduler
                .enqueue_recompile("g".to_string(), false)
                .await
                .unwrap();
            game.status = job_status;
            lab.add(game).await;
            gate.add_permits(1);

            let outcome = discovery.finish(run.unwrap()).await.unwrap();
            assert!(outcome.found);
            assert!(!outcome.build_requested);
            assert_eq!(lab.game("g").await.status, job_status);
        }
    }
}

#[tokio::test]
async fn recompile_while_a_search_starts_is_not_overwritten() {
    let lab = Lab::new(FakeAiProvider::found(), settings(false));
    lab.add(new_game("g")).await;
    // The search is about to save the game as `searching`
    let gate = Arc::new(Semaphore::new(0));
    *lab.games.next_update_gate.lock().unwrap() = Some(Arc::clone(&gate));

    let release = async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        gate.add_permits(1);
    };
    let recompile = lab
        .state
        .scheduler
        .enqueue_recompile("g".to_string(), false);
    let (_, queued, _) = tokio::join!(lab.search("g", false), recompile, release);
    assert_eq!(queued.unwrap().status, GameStatus::Queued);

    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(lab.game("g").await.status, GameStatus::Queued);
    assert_eq!(lab.queue_len().await, 1);
}

#[tokio::test]
async fn discovery_of_a_running_job_works_from_any_status() {
    for status in [
        GameStatus::Queued,
        GameStatus::Searching,
        GameStatus::Preparing,
        GameStatus::Uncompiled,
        GameStatus::Failed,
    ] {
        let mut game = new_game("g");
        game.status = status;

        let lab = Lab::new(FakeAiProvider::found(), settings(false));
        lab.add(game.clone()).await;
        let outcome = lab
            .state
            .discovery_service
            .run_discovery("g", DiscoveryFollowUp::ContinueJob)
            .await
            .unwrap();
        assert!(outcome.found);
        assert!(!outcome.build_requested); // the job goes on, nothing else to queue
        assert_eq!(lab.game("g").await.status, GameStatus::Preparing);

        // The whole job, from the same status
        lab.add(game).await;
        lab.state.scheduler.execute_build_job("g".to_string()).await;
        assert_eq!(lab.game("g").await.status, GameStatus::Ready);
        assert_eq!(lab.queue_len().await, 0);
    }
}

fn working_game(id: &str, status: GameStatus, queue_position: Option<u32>) -> Game {
    let mut game = new_game(id);
    game.status = status;
    game.progress = 50;
    game.queue_position = queue_position;
    game
}

/// Quiet hours all day long.
fn always_quiet() -> AppSettings {
    let days: Vec<String> = ["MON", "TUE", "WED", "THU", "FRI", "SAT", "SUN"]
        .map(String::from)
        .to_vec();
    let window = |id: &str, start: &str, end: &str| BlackoutWindow {
        id: id.to_string(),
        start: start.to_string(),
        end: end.to_string(),
        days: days.clone(),
    };
    AppSettings {
        quiet_enabled: true,
        quiet_rules: vec![window("am", "00:00", "12:00"), window("pm", "12:00", "00:00")],
        ..Default::default()
    }
}

#[tokio::test]
async fn restart_recovers_games_in_every_working_status() {
    let lab = Lab::new(FakeAiProvider::found(), settings(false));
    // With a stored job, any working status goes back to the queue
    for (id, status) in [
        ("searching", GameStatus::Searching),
        ("preparing", GameStatus::Preparing),
        ("recompiling", GameStatus::Recompiling),
        ("queued", GameStatus::Queued),
    ] {
        lab.add(working_game(id, status, None)).await;
        lab.games.save_job(id, false, None, None, None).await.unwrap();
    }
    // Without one, only builds do: they come from a version without stored jobs
    lab.add(working_game("old-queued-unknown", GameStatus::Queued, None))
        .await;
    lab.add(working_game("old-queued-2", GameStatus::Queued, Some(2)))
        .await;
    lab.add(working_game("old-queued-1", GameStatus::Queued, Some(1)))
        .await;
    lab.add(working_game("old-recompiling", GameStatus::Recompiling, None))
        .await;
    lab.add(working_game("old-searching", GameStatus::Searching, None))
        .await;
    let mut built = built_game("old-preparing", LATEST);
    built.status = GameStatus::Preparing;
    lab.add(built).await;
    let mut found = built_game("old-found", LATEST);
    found.status = GameStatus::Preparing;
    found.has_build = false;
    found.builds.clear();
    lab.add(found).await;
    // A job that ended just before the server stopped
    lab.add(built_game("done", LATEST)).await;
    lab.games.save_job("done", false, None, None, None).await.unwrap();

    lab.state.scheduler.recover_interrupted_jobs().await.unwrap();

    let expected = [
        "searching",
        "preparing",
        "recompiling",
        "queued",
        "old-recompiling",
        "old-queued-1",
        "old-queued-2",
        "old-queued-unknown",
    ];
    for (idx, id) in expected.iter().enumerate() {
        let game = lab.game(id).await;
        assert_eq!(game.status, GameStatus::Queued, "{}", id);
        assert_eq!(game.queue_position, Some(idx as u32 + 1), "{}", id);
        assert!(game.logs.iter().any(|l| l.msg.contains("restart")));
    }
    assert_eq!(lab.queue_len().await, expected.len());
    let jobs = lab.games.list_jobs().await.unwrap();
    let ids: Vec<&str> = jobs.iter().map(|j| j.game_id.as_str()).collect();
    assert_eq!(ids, expected);

    let searching = lab.game("old-searching").await;
    assert_eq!(searching.status, GameStatus::Uncompiled);
    assert!(searching.logs.last().unwrap().msg.contains("restart"));
    assert_eq!(lab.game("old-preparing").await.status, GameStatus::Ready);
    let found = lab.game("old-found").await;
    assert_eq!(found.status, GameStatus::Uncompiled);
    assert!(found.repo.is_some() && found.strategy.is_some());
    assert_eq!(lab.game("done").await.status, GameStatus::Ready);
}

#[tokio::test]
async fn repeated_interruptions_end_in_failed_and_keep_the_previous_build() {
    let lab = Lab::new(FakeAiProvider::found(), settings(false));
    lab.add(built_game("crasher", LATEST)).await;
    lab.add(new_game("waiting")).await;
    for id in ["crasher", "waiting"] {
        lab.state
            .scheduler
            .enqueue_recompile(id.to_string(), false)
            .await
            .unwrap();
    }

    for restart in 1..=MAX_JOB_INTERRUPTIONS {
        lab.games.mark_job_started("crasher").await.unwrap();
        lab.state.scheduler.recover_interrupted_jobs().await.unwrap();
        let expected = if restart < MAX_JOB_INTERRUPTIONS {
            GameStatus::Queued
        } else {
            GameStatus::Failed
        };
        assert_eq!(lab.game("crasher").await.status, expected);
    }

    let game = lab.game("crasher").await;
    assert!(game.error_diagnosis.unwrap().contains("restarted 3 times"));
    assert!(game.has_build);
    assert_eq!(game.builds.len(), 1);
    // The job that only waited is not blamed
    assert_eq!(lab.game("waiting").await.status, GameStatus::Queued);

    // Retrying by hand starts counting again
    lab.state
        .scheduler
        .enqueue_recompile("crasher".to_string(), false)
        .await
        .unwrap();
    let jobs = lab.games.list_jobs().await.unwrap();
    assert!(jobs.iter().all(|j| j.starts == 0));
}

#[tokio::test]
async fn finished_jobs_are_not_recovered() {
    let lab = Lab::new(FakeAiProvider::found(), settings(false));
    lab.add(new_game("g")).await;
    lab.state.scheduler.start_background_loops();
    lab.search("g", true).await;
    lab.wait_until("g", |g| g.status == GameStatus::Ready).await;
    for _ in 0..100 {
        if lab.games.list_jobs().await.unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(lab.games.list_jobs().await.unwrap().is_empty());

    let lab = Lab::new(FakeAiProvider::not_found(), settings(false));
    lab.add(new_game("g")).await;
    lab.search("g", true).await;
    assert_eq!(lab.games.list_jobs().await.unwrap().len(), 1);
    lab.wait_until_not_searching("g").await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(lab.games.list_jobs().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_job_that_cannot_save_its_result_does_not_leave_the_game_working() {
    let lab = Lab::new(FakeAiProvider::found(), settings(false));
    lab.add(new_game("g")).await;
    lab.games.final_saves_broken.store(true, Ordering::SeqCst);
    lab.state.scheduler.start_background_loops();
    lab.state
        .scheduler
        .enqueue_recompile("g".to_string(), false)
        .await
        .unwrap();

    let game = lab.wait_until("g", |g| !g.status.is_working()).await;
    assert_eq!(game.status, GameStatus::Uncompiled);
    let last = &game.logs.last().unwrap().msg;
    assert!(last.contains("ended without saving its result"), "{}", last);
    assert!(lab.games.list_jobs().await.unwrap().is_empty());
}

#[test]
fn only_a_searched_game_without_builds_or_a_project_settles_without_a_project() {
    let settled = |mut game: Game| {
        game.status = GameStatus::Queued;
        game.settle_status(&TargetOsFlags::default());
        (game.status, game.phase_index)
    };
    let searched = unknown_game(days_ago(1));
    assert_eq!(settled(searched), (GameStatus::NoProjectFound, 1));
    assert_eq!(settled(new_game("g")), (GameStatus::Uncompiled, 0));

    let mut with_project = built_game("g", LATEST);
    with_project.last_search_at = days_ago(1);
    assert_eq!(settled(with_project.clone()), (GameStatus::Ready, 5));
    with_project.has_build = false;
    with_project.builds.clear();
    assert_eq!(settled(with_project), (GameStatus::Uncompiled, 2));

    let mut only_built = built_game("g", LATEST);
    only_built.last_search_at = days_ago(1);
    only_built.repo = None;
    assert_eq!(settled(only_built), (GameStatus::Ready, 5));
}

#[tokio::test]
async fn restart_with_sqlite_keeps_the_order_and_respects_quiet_hours() {
    let tmp = TempDir::new().unwrap();
    let start = || AppState::from_config(ServerConfig::for_temp_dir(tmp.path(), true).unwrap());

    let before = start().await.unwrap();
    before
        .settings_repo
        .save_settings(&always_quiet())
        .await
        .unwrap();
    for id in ["b", "a", "c", "deleted", "crasher"] {
        let mut game = working_game(id, GameStatus::Queued, None);
        if id == "b" {
            game.status = GameStatus::Recompiling;
        }
        before.game_repo.upsert(&game).await.unwrap();
        before.game_repo.save_job(id, false, None, None, None).await.unwrap();
    }
    let forced = working_game("forced", GameStatus::Queued, None);
    before.game_repo.upsert(&forced).await.unwrap();
    before.game_repo.save_job("forced", true, None, None, None).await.unwrap();
    before.game_repo.mark_job_started("b").await.unwrap();
    for _ in 0..MAX_JOB_INTERRUPTIONS {
        before.game_repo.mark_job_started("crasher").await.unwrap();
    }
    for (id, status) in [
        ("old-searching", GameStatus::Searching),
        ("old-preparing", GameStatus::Preparing),
    ] {
        let game = working_game(id, status, None);
        before.game_repo.upsert(&game).await.unwrap();
    }
    // Asking again keeps the place in the queue
    before.game_repo.save_job("a", false, None, None, None).await.unwrap();
    before.game_repo.delete("deleted").await.unwrap();
    drop(before);

    let after = start().await.unwrap();
    // Only the forced job runs during quiet hours, although it was the last one in the queue
    for _ in 0..600 {
        if after.game_repo.list_jobs().await.unwrap().len() == 3 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let forced = after.game_repo.find_by_id("forced").await.unwrap().unwrap();
    assert_eq!(forced.status, GameStatus::Ready);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(after.scheduler.active_jobs_count(), 0);
    assert_eq!(after.scheduler.queue_len().await, 3);
    for (idx, id) in ["b", "a", "c"].iter().enumerate() {
        let game = after.game_repo.find_by_id(id).await.unwrap().unwrap();
        assert_eq!(game.status, GameStatus::Queued);
        assert_eq!(game.queue_position, Some(idx as u32 + 1));
        assert!(game.progress_label.unwrap().contains("quiet hours"));
    }
    let crasher = after.game_repo.find_by_id("crasher").await.unwrap().unwrap();
    assert_eq!(crasher.status, GameStatus::Failed);
    for id in ["old-searching", "old-preparing"] {
        let game = after.game_repo.find_by_id(id).await.unwrap().unwrap();
        assert_eq!(game.status, GameStatus::Uncompiled);
    }

    // Once quiet hours are off, the recovered jobs run to the end
    after
        .settings_repo
        .save_settings(&AppSettings::default())
        .await
        .unwrap();
    after.scheduler.notify_settings_changed();
    for _ in 0..600 {
        if after.game_repo.list_jobs().await.unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    for id in ["b", "a", "c"] {
        let game = after.game_repo.find_by_id(id).await.unwrap().unwrap();
        assert_eq!(game.status, GameStatus::Ready);
    }
}
