//! Changes of a stored game that must leave what others changed alone.

#[allow(dead_code)]
mod fakes;

use std::sync::Arc;
use std::time::Duration;

use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::local::database::init_database;
use recompilerr_server::data::model::app_settings::AppSettings;
use recompilerr_server::data::model::build_activity::BuildActivity;
use recompilerr_server::data::model::coded_error::CodedError;
use recompilerr_server::data::model::error_code::ErrorCode;
use recompilerr_server::data::model::game::Game;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::model::job_log::{JobLog, MAX_GAME_LOGS};
use recompilerr_server::data::model::sse_event::SseEvent;
use recompilerr_server::data::repo::game_repository::GameRepository;
use recompilerr_server::data::repo::game_repository_impl::GameRepositoryImpl;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use recompilerr_server::engine::cover::cover_fetcher::CoverFetcher;
use recompilerr_server::engine::cover::cover_store::{save_cover, CoverSave};
use recompilerr_server::engine::scheduler::job_game::JobGame;
use recompilerr_server::engine::storage::active_games::ActiveGames;
use tempfile::TempDir;
use tokio::sync::{broadcast, Semaphore};
use tokio::task::JoinHandle;

use fakes::fake_ai_provider::FakeAiProvider;
use fakes::fake_artifact_repository::FakeArtifactRepository;
use fakes::fake_build_runner::FakeBuildRunner;
use fakes::fake_game_repository::FakeGameRepository;
use fakes::fake_settings_repository::FakeSettingsRepository;
use fakes::fake_user_repository::FakeUserRepository;
use fakes::sample_game::sample_game;

const GAME_ID: &str = "sample";

/// The real repository and the fake one, each with the sample game.
async fn both_repositories(tmp: &TempDir) -> [Arc<dyn GameRepository>; 2] {
    let pool = init_database(&tmp.path().join("test.db")).await.unwrap();
    let repos: [Arc<dyn GameRepository>; 2] = [
        Arc::new(GameRepositoryImpl::new(pool)),
        Arc::new(FakeGameRepository::new()),
    ];
    for repo in &repos {
        repo.upsert(&sample_game(GAME_ID)).await.unwrap();
    }
    repos
}

fn add_line(game: &mut Game, line: &str) -> bool {
    game.logs.push(JobLog::now("info", line));
    true
}

fn lines(game: &Game) -> Vec<&str> {
    game.logs.iter().map(|l| l.msg.as_str()).collect()
}

#[tokio::test]
async fn an_update_changes_the_stored_game() {
    let tmp = TempDir::new().unwrap();
    for repo in both_repositories(&tmp).await {
        let before = repo.find_by_id(GAME_ID).await.unwrap().unwrap();
        repo.update(GAME_ID, &mut |g| add_line(g, "first")).await.unwrap();
        let returned = repo
            .update(GAME_ID, &mut |game| {
                game.title = "New title".to_string();
                game.cover_path = Some("/covers/a.png".to_string());
                add_line(game, "second")
            })
            .await
            .unwrap()
            .unwrap();
        let stored = repo.find_by_id(GAME_ID).await.unwrap().unwrap();
        for game in [&returned, &stored] {
            assert_eq!(game.title, "New title");
            assert_eq!(lines(game), ["first", "second"]);
            assert_eq!(game.cover_url.as_deref(), Some("/api/v1/games/sample/cover"));
            assert!(game.updated_at > before.updated_at);
        }
        assert_eq!(returned.updated_at, stored.updated_at);
    }
}

#[tokio::test]
async fn an_update_that_returns_false_saves_nothing() {
    let tmp = TempDir::new().unwrap();
    for repo in both_repositories(&tmp).await {
        let before = repo.find_by_id(GAME_ID).await.unwrap().unwrap();
        let returned = repo.update(GAME_ID, &mut |_| false).await.unwrap().unwrap();
        assert_eq!(returned.updated_at, before.updated_at);
        repo.update(GAME_ID, &mut |game| {
            game.title = "Not saved".to_string();
            false
        })
        .await
        .unwrap();
        let stored = repo.find_by_id(GAME_ID).await.unwrap().unwrap();
        assert_eq!(stored.title, before.title);
        assert_eq!(stored.updated_at, before.updated_at);
    }
}

#[tokio::test]
async fn an_update_never_creates_a_game() {
    let tmp = TempDir::new().unwrap();
    for repo in both_repositories(&tmp).await {
        repo.delete(GAME_ID).await.unwrap();
        let result = repo.update(GAME_ID, &mut |_| panic!("no game to change")).await;
        assert!(result.unwrap().is_none());
        assert!(repo.find_by_id(GAME_ID).await.unwrap().is_none());
    }
}

#[tokio::test]
async fn a_deletion_returns_the_game_as_it_was() {
    let tmp = TempDir::new().unwrap();
    for repo in both_repositories(&tmp).await {
        repo.update(GAME_ID, &mut |game| {
            game.cover_path = Some("/covers/latest.png".to_string());
            true
        })
        .await
        .unwrap();
        let deleted = repo.delete(GAME_ID).await.unwrap().unwrap();
        assert_eq!(deleted.id, GAME_ID);
        assert_eq!(deleted.cover_path.as_deref(), Some("/covers/latest.png"));
        assert!(repo.find_by_id(GAME_ID).await.unwrap().is_none());
        assert!(repo.delete(GAME_ID).await.unwrap().is_none());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn updates_at_the_same_time_are_all_saved() {
    let tmp = TempDir::new().unwrap();
    for repo in both_repositories(&tmp).await {
        let tasks: Vec<_> = (0..40)
            .map(|n| {
                let repo = Arc::clone(&repo);
                tokio::spawn(async move {
                    let line = format!("line {n}");
                    repo.update(GAME_ID, &mut |g| add_line(g, &line)).await.unwrap();
                })
            })
            .collect();
        for task in tasks {
            task.await.unwrap();
        }
        let game = repo.find_by_id(GAME_ID).await.unwrap().unwrap();
        assert_eq!(game.logs.len(), 40);
    }
}

#[tokio::test]
async fn a_job_adds_its_lines_to_those_of_others() {
    let tmp = TempDir::new().unwrap();
    for repo in both_repositories(&tmp).await {
        let mut job = JobGame::new(repo.find_by_id(GAME_ID).await.unwrap().unwrap());
        job.log("info", "job 1");
        repo.update(GAME_ID, &mut |g| add_line(g, "other")).await.unwrap();
        job.log("info", "job 2");
        job.reload(repo.find_by_id(GAME_ID).await.unwrap().unwrap());
        assert_eq!(lines(&job), ["other", "job 1", "job 2"]);
        repo.update(GAME_ID, &mut |g| add_line(g, "late")).await.unwrap();

        for new_line in [None, Some("job 3")] {
            if let Some(line) = new_line {
                job.log("info", line);
            }
            let stored = repo
                .update(GAME_ID, &mut |stored| {
                    job.apply_to(stored);
                    true
                })
                .await
                .unwrap();
            job.saved(stored.unwrap());
        }
        let stored = repo.find_by_id(GAME_ID).await.unwrap().unwrap();
        assert_eq!(lines(&stored), ["other", "late", "job 1", "job 2", "job 3"]);
        assert_eq!(lines(&job), lines(&stored));
    }
}

#[tokio::test]
async fn a_job_clears_the_warning_about_a_stalled_build() {
    let tmp = TempDir::new().unwrap();
    for repo in both_repositories(&tmp).await {
        let stalled = repo
            .update(GAME_ID, &mut |game| {
                game.status = GameStatus::Recompiling;
                game.stalled_since = Some("2026-01-01T00:00:00Z".to_string());
                true
            })
            .await
            .unwrap()
            .unwrap();
        let read = repo.find_by_id(GAME_ID).await.unwrap().unwrap();
        assert_eq!(read.stalled_since, stalled.stalled_since);
        let mut job = JobGame::new(stalled);
        job.stalled_since = None;
        repo.update(GAME_ID, &mut |stored| {
            job.apply_to(stored);
            true
        })
        .await
        .unwrap();
        let read = repo.find_by_id(GAME_ID).await.unwrap().unwrap();
        assert_eq!((read.status, read.stalled_since), (GameStatus::Recompiling, None));
    }
}

#[test]
fn a_job_keeps_only_the_newest_lines() {
    let mut stored = sample_game(GAME_ID);
    let mut job = JobGame::new(stored.clone());
    for n in 0..MAX_GAME_LOGS + 5 {
        job.log("info", format!("line {n}"));
    }
    add_line(&mut stored, "other");
    job.apply_to(&mut stored);
    assert_eq!(lines(&stored), lines(&job));
    assert_eq!(stored.logs.len(), MAX_GAME_LOGS);
    assert_eq!(stored.logs[0].msg, "line 5");
}

#[tokio::test]
async fn a_cover_file_lives_as_long_as_the_game_points_to_it() {
    let tmp = TempDir::new().unwrap();
    for (n, repo) in both_repositories(&tmp).await.into_iter().enumerate() {
        let dir = tmp.path().join(format!("covers-{n}"));
        let save = async |bytes: &[u8], overwrite| {
            save_cover(repo.as_ref(), &dir, GAME_ID, "png", bytes, overwrite).await.unwrap()
        };
        let files = || std::fs::read_dir(&dir).unwrap().count();

        let CoverSave::Saved(uploaded) = save(b"uploaded", false).await else {
            panic!("not saved");
        };
        assert!(uploaded.cover_url.unwrap().contains("/cover?v="));
        // Found online, but there is one already
        let CoverSave::Kept(kept) = save(b"online", false).await else {
            panic!("not kept");
        };
        assert_eq!(kept.cover_path, uploaded.cover_path);
        assert_eq!(std::fs::read(kept.cover_path.unwrap()).unwrap(), b"uploaded");
        assert_eq!(files(), 1);

        let CoverSave::Saved(replaced) = save(b"newer", true).await else {
            panic!("not saved");
        };
        assert_eq!(std::fs::read(replaced.cover_path.unwrap()).unwrap(), b"newer");
        assert_eq!(files(), 1);

        repo.delete(GAME_ID).await.unwrap();
        assert!(matches!(save(b"late", true).await, CoverSave::NoGame));
        assert_eq!(files(), 1);
    }
}

#[tokio::test]
async fn a_failed_save_of_a_cover_keeps_the_current_one() {
    let tmp = TempDir::new().unwrap();
    let repo = FakeGameRepository::new();
    repo.upsert(&sample_game(GAME_ID)).await.unwrap();
    let first = save_cover(&repo, tmp.path(), GAME_ID, "png", b"first", true).await;
    repo.fail_next_updates(1);
    let second = save_cover(&repo, tmp.path(), GAME_ID, "png", b"second", true).await;
    assert!(second.is_err());
    let CoverSave::Saved(first) = first.unwrap() else {
        panic!("not saved");
    };
    let path = first.cover_path.unwrap();
    assert_eq!(std::fs::read(path).unwrap(), b"first");
    assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 1);
}

#[tokio::test]
async fn a_cover_found_online_is_announced_only_if_it_is_saved() {
    let tmp = TempDir::new().unwrap();
    let repo = Arc::new(FakeGameRepository::new());
    repo.upsert(&sample_game(GAME_ID)).await.unwrap();
    let config = Arc::new(ServerConfig::for_temp_dir(tmp.path(), true).unwrap());
    let (sse_tx, mut events) = broadcast::channel(8);
    let active_games = Arc::new(ActiveGames::new(
        Arc::clone(&repo) as Arc<dyn GameRepository>,
        Arc::new(FakeSettingsRepository::default()),
    ));
    let fetcher = CoverFetcher::new(config, repo, active_games, Arc::default(), sse_tx);
    let save = async |bytes: &[u8], overwrite| {
        let cover = (bytes.to_vec(), "png", "test");
        fetcher.save_fetched_cover(GAME_ID, cover, overwrite).await.unwrap()
    };

    let first = save(b"first", false).await;
    assert!(matches!(events.try_recv(), Ok(SseEvent::GameUpdated(_))));
    assert_eq!(save(b"second", false).await.cover_path, first.cover_path);
    assert!(events.try_recv().is_err());
    save(b"third", true).await;
    assert!(matches!(events.try_recv(), Ok(SseEvent::GameUpdated(_))));
}

/// A request of a build that waits, for one permit of `gate`, to save the game as queued.
struct WaitingRequest {
    state: AppState,
    games: Arc<FakeGameRepository>,
    gate: Arc<Semaphore>,
    request: JoinHandle<Result<Game, CodedError>>,
}

impl WaitingRequest {
    async fn new(tmp: &TempDir) -> Self {
        let games = Arc::new(FakeGameRepository::new());
        let state = AppState::from_parts(
            Arc::new(ServerConfig::for_temp_dir(tmp.path(), true).unwrap()),
            Arc::new(FakeUserRepository::new()),
            Arc::clone(&games) as _,
            Arc::new(FakeArtifactRepository::new()),
            Arc::new(FakeSettingsRepository::new(AppSettings::default())),
            Arc::new(ConsoleRegistry::new_default()),
            Arc::new(FakeAiProvider::found()),
            Arc::new(FakeBuildRunner::succeeding()),
        );
        games.upsert(&sample_game(GAME_ID)).await.unwrap();
        let gate = Arc::new(Semaphore::new(0));
        *games.next_update_gate.lock().unwrap() = Some(Arc::clone(&gate));
        let scheduler = Arc::clone(&state.scheduler);
        let request = tokio::spawn(async move {
            scheduler.enqueue_recompile(GAME_ID.to_string(), true).await
        });
        while games.next_update_gate.lock().unwrap().is_some() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        Self { state, games, gate, request }
    }
}

#[tokio::test]
async fn a_game_deleted_while_it_is_queued_leaves_no_job() {
    let tmp = TempDir::new().unwrap();
    let WaitingRequest { state, games, gate, request } = WaitingRequest::new(&tmp).await;
    games.delete(GAME_ID).await.unwrap();
    gate.add_permits(1);

    let error = request.await.unwrap().unwrap_err();
    assert_eq!(error.code, ErrorCode::GameNotFound, "{error}");
    assert!(games.find_by_id(GAME_ID).await.unwrap().is_none());
    assert_eq!(state.scheduler.queue_len().await, 0);
    assert!(games.list_jobs().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_job_does_not_start_before_its_game_is_saved_as_queued() {
    let tmp = TempDir::new().unwrap();
    let WaitingRequest { state, gate, request, .. } = WaitingRequest::new(&tmp).await;
    state.scheduler.start_background_loops();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(state.scheduler.active_jobs_count(), 0);

    gate.add_permits(1);
    assert_eq!(request.await.unwrap().unwrap().status, GameStatus::Queued);
}

#[tokio::test]
async fn a_job_stores_the_activity_of_its_build() {
    let tmp = TempDir::new().unwrap();
    for repo in both_repositories(&tmp).await {
        let mut job = JobGame::new(repo.find_by_id(GAME_ID).await.unwrap().unwrap());
        job.status = GameStatus::Recompiling;
        job.build_activity = Some(BuildActivity::starting_now());
        for activity in [job.build_activity.clone(), None] {
            job.build_activity = activity.clone();
            repo.update(GAME_ID, &mut |stored| {
                job.apply_to(stored);
                true
            })
            .await
            .unwrap();
            let read = repo.find_by_id(GAME_ID).await.unwrap().unwrap();
            assert_eq!(read.build_activity, activity);
        }
    }
}

#[test]
fn raw_output_does_not_push_out_the_unsaved_steps_of_a_job() {
    let mut stored = sample_game(GAME_ID);
    stored.logs = vec![JobLog::now("info", "stored step")];
    let mut job = JobGame::new(stored.clone());
    job.log("info", "unsaved step");
    job.add_logs((0..MAX_GAME_LOGS * 2).map(|n| JobLog::output("info", format!("output {n}"))));

    job.apply_to(&mut stored);
    assert_eq!(stored.logs.len(), MAX_GAME_LOGS);
    assert_eq!(lines(&stored)[..2], ["stored step", "unsaved step"]);
    assert_eq!(lines(&job), lines(&stored));
}
