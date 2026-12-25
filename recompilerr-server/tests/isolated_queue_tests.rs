//! The queue with a runner that accepts one build at a time and may not be ready.

#[allow(dead_code)]
mod fakes;

use std::sync::Arc;
use std::time::Duration;

use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::model::app_settings::AppSettings;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::repo::game_repository::GameRepository;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::builder::build_runner::BuildRunner;
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use tempfile::TempDir;

use fakes::fake_ai_provider::FakeAiProvider;
use fakes::fake_artifact_repository::FakeArtifactRepository;
use fakes::fake_game_repository::FakeGameRepository;
use fakes::fake_isolated_runner::FakeIsolatedRunner;
use fakes::fake_settings_repository::FakeSettingsRepository;
use fakes::fake_user_repository::FakeUserRepository;
use fakes::sample_game::sample_game;

#[tokio::test]
async fn jobs_stay_queued_until_the_runner_is_ready_and_run_one_by_one() {
    let tmp = TempDir::new().unwrap();
    let games = Arc::new(FakeGameRepository::new());
    for id in ["a", "b"] {
        games.upsert(&sample_game(id)).await.unwrap();
    }
    let runner = Arc::new(FakeIsolatedRunner::not_ready());
    let settings = AppSettings { concurrency: 4, ..Default::default() };
    let state = AppState::from_parts(
        Arc::new(ServerConfig::for_temp_dir(tmp.path(), false).unwrap()),
        Arc::new(FakeUserRepository::new()),
        Arc::clone(&games) as Arc<dyn GameRepository>,
        Arc::new(FakeArtifactRepository::new()),
        Arc::new(FakeSettingsRepository::new(settings)),
        Arc::new(ConsoleRegistry::new_default()),
        Arc::new(FakeAiProvider::found()),
        Arc::clone(&runner) as Arc<dyn BuildRunner>,
    );
    state.scheduler.start_background_loops();
    for id in ["a", "b"] {
        state.scheduler.enqueue_recompile(id.to_string(), true).await.unwrap();
    }
    let status = |id: &'static str| {
        let games = Arc::clone(&games);
        async move { games.find_by_id(id).await.unwrap().unwrap().status }
    };

    tokio::time::sleep(Duration::from_millis(500)).await;
    // Neither game has a project yet, and its search does not start before either
    assert_eq!((status("a").await, status("b").await), (GameStatus::Queued, GameStatus::Queued));
    assert!(runner.calls.lock().unwrap().is_empty());
    // The storage mode cannot change meanwhile, also for the job that already left the queue
    assert_eq!(state.scheduler.queue_len().await, 1);
    assert_eq!(state.scheduler.pending_jobs().await, 2);

    runner.ready.add_permits(1);
    let calls = async |expected: &[&str]| {
        for _ in 0..1000 {
            if *runner.calls.lock().unwrap() == expected {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{:?} instead of {:?}", runner.calls.lock().unwrap(), expected);
    };
    calls(&["build a", "finish a"]).await;
    assert_eq!((status("a").await, status("b").await), (GameStatus::Failed, GameStatus::Queued));

    while state.scheduler.queue_len().await > 0 {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(status("b").await, GameStatus::Queued);
    // A job that waits for the runner can be cancelled, and the runner still hears of its end
    state.scheduler.cancel_build("b").await.unwrap();
    calls(&["build a", "finish a", "finish b"]).await;
    assert_ne!(status("b").await, GameStatus::Queued);
}
