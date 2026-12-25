//! A wake-up sent while the worker is checking the queue must not be lost.
//!
//! Each test stalls the worker after it has read that quiet hours are on, and turns them off
//! meanwhile. That check then skips the job, so only the wake-up can start it before the timer.
//! The clock is paused: it only advances when every task is waiting.

#[allow(dead_code)]
mod fakes;

use std::sync::Arc;
use std::time::Duration;

use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::model::app_settings::AppSettings;
use recompilerr_server::data::model::blackout_window::BlackoutWindow;
use recompilerr_server::data::repo::game_repository::GameRepository;
use recompilerr_server::data::repo::settings_repository::SettingsRepository;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::builder::build_runner::BuildRunner;
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use tempfile::TempDir;
use tokio::sync::Semaphore;
use tokio::time::Instant;

use fakes::fake_ai_provider::FakeAiProvider;
use fakes::fake_artifact_repository::FakeArtifactRepository;
use fakes::fake_build_runner::FakeBuildRunner;
use fakes::fake_game_repository::FakeGameRepository;
use fakes::fake_settings_repository::{FakeSettingsRepository, StalledRead};
use fakes::fake_user_repository::FakeUserRepository;
use fakes::sample_game::sample_game;

struct Lab {
    state: AppState,
    settings: Arc<FakeSettingsRepository>,
    /// Each build waits for one permit.
    builds: Arc<Semaphore>,
    runner: Arc<FakeBuildRunner>,
    _tmp: TempDir,
}

impl Lab {
    /// Quiet hours are on, and the background loops are not started.
    async fn new(game_ids: &[&str]) -> Self {
        let tmp = TempDir::new().unwrap();
        let games = Arc::new(FakeGameRepository::new());
        for id in game_ids {
            games.upsert(&sample_game(id)).await.unwrap();
        }
        let settings = Arc::new(FakeSettingsRepository::new(always_quiet()));
        let builds = Arc::new(Semaphore::new(0));
        let runner = Arc::new(FakeBuildRunner::succeeding_when_released(Arc::clone(
            &builds,
        )));
        let state = AppState::from_parts(
            Arc::new(ServerConfig::for_temp_dir(tmp.path(), false).unwrap()),
            Arc::new(FakeUserRepository::new()),
            games,
            Arc::new(FakeArtifactRepository::new()),
            Arc::clone(&settings) as Arc<dyn SettingsRepository>,
            Arc::new(ConsoleRegistry::new_default()),
            Arc::new(FakeAiProvider::found()),
            Arc::clone(&runner) as Arc<dyn BuildRunner>,
        );
        Self {
            state,
            settings,
            builds,
            runner,
            _tmp: tmp,
        }
    }

    async fn enqueue(&self, id: &str, force: bool) {
        self.state
            .scheduler
            .enqueue_recompile(id.to_string(), force)
            .await
            .unwrap();
    }

    /// Without telling the scheduler.
    async fn end_quiet_hours(&self) {
        self.settings
            .save_settings(&AppSettings::default())
            .await
            .unwrap();
    }

    async fn assert_starts_without_the_timer(&self, worker: &StalledRead) {
        assert_eq!(self.state.scheduler.queue_len().await, 1);
        // The log of a build is written in a blocking task, and the paused clock does not advance
        // while one is running: a build that never ends would hang the test
        self.builds.add_permits(100);
        let released_at = Instant::now();
        worker.release.add_permits(1);
        while self.state.scheduler.queue_len().await > 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let waited = released_at.elapsed();
        assert!(waited < Duration::from_secs(1), "waited {:?}", waited);
    }
}

/// Quiet hours all day long.
fn always_quiet() -> AppSettings {
    let window = |id: &str, start: &str, end: &str| BlackoutWindow {
        id: id.to_string(),
        start: start.to_string(),
        end: end.to_string(),
        days: ["MON", "TUE", "WED", "THU", "FRI", "SAT", "SUN"]
            .map(String::from)
            .to_vec(),
    };
    AppSettings {
        quiet_enabled: true,
        quiet_rules: vec![window("am", "00:00", "12:00"), window("pm", "12:00", "00:00")],
        ..Default::default()
    }
}

async fn wait_for(signal: &Semaphore) {
    signal.acquire().await.unwrap().forget();
}

#[tokio::test(start_paused = true)]
async fn a_job_queued_during_a_queue_check_starts_without_the_timer() {
    let lab = Lab::new(&["g"]).await;
    let worker = lab.settings.stall_next_read();
    lab.state.scheduler.start_background_loops();
    wait_for(&worker.started).await;

    lab.end_quiet_hours().await;
    lab.enqueue("g", false).await;
    lab.assert_starts_without_the_timer(&worker).await;
}

#[tokio::test(start_paused = true)]
async fn settings_changed_during_a_queue_check_apply_without_the_timer() {
    let lab = Lab::new(&["g"]).await;
    // Queued before the worker exists, and its wake-up is used up by the first check
    lab.enqueue("g", false).await;
    lab.state.scheduler.start_background_loops();
    tokio::time::sleep(Duration::from_millis(1)).await;
    let worker = lab.settings.stall_next_read();
    lab.state.scheduler.notify_settings_changed();
    wait_for(&worker.started).await;

    lab.end_quiet_hours().await;
    lab.state.scheduler.notify_settings_changed();
    lab.assert_starts_without_the_timer(&worker).await;
}

#[tokio::test(start_paused = true)]
async fn a_job_that_ends_during_a_queue_check_lets_the_next_one_start_without_the_timer() {
    let lab = Lab::new(&["running", "next"]).await;
    let scheduler = &lab.state.scheduler;
    scheduler.start_background_loops();
    lab.enqueue("running", true).await;
    lab.enqueue("next", false).await;
    // The clock cannot be used while the build waits for its permit, because its log is open
    while lab.runner.requested.lock().unwrap().is_empty() {
        tokio::task::yield_now().await;
    }
    // Every other task runs once per yield: more than enough for the worker to become idle
    for _ in 0..100 {
        tokio::task::yield_now().await;
    }
    let worker = lab.settings.stall_next_read();
    scheduler.notify_settings_changed();
    wait_for(&worker.started).await;

    lab.end_quiet_hours().await;
    lab.builds.add_permits(100);
    while scheduler.active_jobs_count() > 0 {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    // The job sends its wake-up a bit after it stops counting as active
    tokio::time::sleep(Duration::from_millis(1)).await;
    lab.assert_starts_without_the_timer(&worker).await;
}
