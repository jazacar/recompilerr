//! A game must never stay in a working status without a job behind it.

#[allow(dead_code)]
mod fakes;

use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::model::app_settings::AppSettings;
use recompilerr_server::data::model::build_artifact::BuildArtifact;
use recompilerr_server::data::model::build_strategy::BuildStrategy;
use recompilerr_server::data::model::console_id::ConsoleId;
use recompilerr_server::data::model::game::Game;
use recompilerr_server::data::model::game_repo_info::GameRepoInfo;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::data::model::target_os_flags::TargetOsFlags;
use recompilerr_server::data::repo::game_repository::GameRepository;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::ai::discovery_service::DiscoveryFollowUp;
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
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
        status: GameStatus::Uncompiled,
        progress: 0,
        progress_label: None,
        phase_index: 0,
        queue_position: None,
        has_build: false,
        latest_build_size_bytes: 0,
        latest_build_at: None,
        os_ready: TargetOsFlags::empty(),
        repo: None,
        update_summary: None,
        error_diagnosis: None,
        improvements: vec![],
        strategy: None,
        builds: vec![],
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
        file_name: "sample.zip".to_string(),
        file_path: "sample.zip".to_string(),
        size_bytes: 1,
        sha256: "00".to_string(),
        is_current: true,
        created_at: Utc::now().to_rfc3339(),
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
    lab.games.fail_next_upserts(2);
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
    // The search has read the game and is about to save it as `searching`
    let gate = Arc::new(Semaphore::new(0));
    *lab.games.searching_gate.lock().unwrap() = Some(Arc::clone(&gate));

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
