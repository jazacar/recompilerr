//! Cancellation of builds, and the warning for builds without output.

#[allow(dead_code)]
mod fakes;

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use axum::Router;
use chrono::Utc;
use http_body_util::BodyExt;
use recompilerr_server::api::router::build_router;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::local::database::init_database;
use recompilerr_server::data::model::blackout_window::BlackoutWindow;
use recompilerr_server::data::model::build_artifact::BuildArtifact;
use recompilerr_server::data::model::build_progress_update::BuildProgressUpdate;
use recompilerr_server::data::model::build_strategy::BuildStrategy;
use recompilerr_server::data::model::console_id::ConsoleId;
use recompilerr_server::data::model::game::Game;
use recompilerr_server::data::model::game_repo_info::GameRepoInfo;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::model::job_log::JobLog;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::data::model::target_os_flags::TargetOsFlags;
use recompilerr_server::data::repo::artifact_repository::ArtifactRepository;
use recompilerr_server::data::repo::artifact_repository_impl::ArtifactRepositoryImpl;
use recompilerr_server::data::repo::game_repository::GameRepository;
use recompilerr_server::data::repo::game_repository_impl::GameRepositoryImpl;
use recompilerr_server::data::repo::settings_repository_impl::SettingsRepositoryImpl;
use recompilerr_server::data::repo::user_repository_impl::UserRepositoryImpl;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::builder::build_runner::{
    BuildOutput, BuildProgress, BuildRequest, BuildRunner, LocalSubprocessRunner,
};
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use recompilerr_server::engine::scheduler::build_progress_writer::BuildProgressWriter;
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::sync::{broadcast, mpsc, Semaphore};
use tower::ServiceExt;

use crate::fakes::fake_ai_provider::FakeAiProvider;
use crate::fakes::fake_artifact_repository::FakeArtifactRepository;
use crate::fakes::fake_build_runner::FakeBuildRunner;
use crate::fakes::fake_game_repository::FakeGameRepository;
use crate::fakes::fake_settings_repository::FakeSettingsRepository;
use crate::fakes::fake_user_repository::FakeUserRepository;

const PASSWORD: &str = "SamplePassword123!";
const COMMIT: &str = "abc1234";

/// A game whose project is already known, so that its job goes straight to the build.
fn sample_game(id: &str) -> Game {
    let now = Utc::now().to_rfc3339();
    Game {
        id: id.to_string(),
        console_id: ConsoleId::Switch,
        title: "Sample Game".to_string(),
        initials: "SG".to_string(),
        title_id: "0100000000010000".to_string(),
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
        repo: Some(GameRepoInfo {
            name: "sample/project".to_string(),
            url: String::new(),
            commit_hash: COMMIT.to_string(),
            version: "v1.0.0".to_string(),
            last_check_at: None,
            next_check_at: None,
        }),
        update_summary: None,
        error_diagnosis: None,
        improvements: vec![],
        strategy: Some(BuildStrategy {
            deps: String::new(),
            command: String::new(),
            packaging: String::new(),
        }),
        candidates: vec![],
        builds: vec![],
        pending_uploads: vec![],
        deleted_builds: vec![],
        logs: vec![],
        platform_repos: vec![],
        last_search_at: None,
        created_at: now.clone(),
        updated_at: now,
    }
}

fn linux_artifact(game_id: &str) -> BuildArtifact {
    BuildArtifact {
        id: format!("art-{}", game_id),
        game_id: game_id.to_string(),
        version: "v1.0.0".to_string(),
        commit_hash: COMMIT.to_string(),
        target_os: TargetOs::Linux,
        gpu_vendor: None,
        file_name: "linux.zip".to_string(),
        file_path: "/nonexistent/linux.zip".to_string(),
        size_bytes: 42,
        sha256: "00".to_string(),
        is_current: true,
        created_at: Utc::now().to_rfc3339(),
        encrypted: false,
        repo_name: None,
        repo_url: None,
    }
}

/// Finishes the Windows build and then waits in the next one until it is cancelled.
struct WindowsOnlyRunner;

#[async_trait]
impl BuildRunner for WindowsOnlyRunner {
    fn mode_name(&self) -> &'static str {
        "local"
    }

    async fn run_build(
        &self,
        req: BuildRequest,
        progress_tx: mpsc::Sender<BuildProgress>,
    ) -> Result<BuildOutput, String> {
        if req.target_os == TargetOs::Windows {
            return FakeBuildRunner::succeeding().run_build(req, progress_tx).await;
        }
        let progress = |line: &str| BuildProgress {
            progress: 60,
            phase_index: 3,
            label: "Compiling".to_string(),
            indeterminate: false,
            log: Some(JobLog::now("info", line)),
        };
        let _ = progress_tx.send(progress("second target started")).await;
        req.cancel.cancelled().await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        // The folder is still there, because the cleanup waits for the build to stop
        std::fs::write(req.work_dir.join(&req.game_id).join("tmp/late"), "x").unwrap();
        let _ = progress_tx.send(progress("last words")).await;
        Err("stopped".to_string())
    }
}

struct Server {
    tmp: TempDir,
    app: Router,
    state: AppState,
    game_repo: Arc<GameRepositoryImpl>,
    admin: String,
}

/// Real SQLite database and scheduler loops, with the given runner.
async fn start_server(runner: Arc<dyn BuildRunner>) -> Server {
    let tmp = TempDir::new().unwrap();
    let config = ServerConfig::for_temp_dir(tmp.path(), false).unwrap();
    let pool = init_database(&config.db_path()).await.unwrap();
    let game_repo = Arc::new(GameRepositoryImpl::new(pool.clone()));
    let state = AppState::from_parts(
        Arc::new(config),
        Arc::new(UserRepositoryImpl::new(pool.clone())),
        Arc::clone(&game_repo) as Arc<dyn GameRepository>,
        Arc::new(ArtifactRepositoryImpl::new(pool.clone())),
        Arc::new(SettingsRepositoryImpl::new(pool)),
        Arc::new(ConsoleRegistry::new_default()),
        Arc::new(FakeAiProvider::found()),
        runner,
    );
    state.scheduler.start_background_loops();
    let app = build_router(state.clone());
    let setup = json!({ "username": "admin", "password": PASSWORD });
    let (_, body) = post(&app, "/api/v1/auth/setup", "", setup).await;
    let admin = body["token"].as_str().unwrap().to_string();
    Server { tmp, app, state, game_repo, admin }
}

async fn post(app: &Router, uri: &str, token: &str, body: Value) -> (StatusCode, Value) {
    let req = Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {}", token))
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

impl Server {
    async fn cancel(&self, id: &str, token: &str) -> (StatusCode, Value) {
        post(&self.app, &format!("/api/v1/games/{}/cancel", id), token, json!({})).await
    }

    async fn enqueue(&self, id: &str) {
        let scheduler = &self.state.scheduler;
        scheduler.enqueue_recompile(id.to_string(), true).await.unwrap();
    }

    async fn game(&self, id: &str) -> Game {
        self.game_repo.find_by_id(id).await.unwrap().unwrap()
    }
}

async fn wait_for<F: std::future::Future<Output = bool>>(what: &str, check: impl Fn() -> F) {
    let started = Instant::now();
    while !check().await {
        assert!(started.elapsed() < Duration::from_secs(25), "timeout waiting for: {}", what);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn has_line(game: &Game, text: &str) -> bool {
    game.logs.iter().any(|l| l.msg.contains(text))
}

/// Processes of `sleep <seconds>`: each test uses its own number.
#[cfg(target_os = "linux")]
fn sleeping_processes(seconds: &str) -> usize {
    std::fs::read_dir("/proc")
        .unwrap()
        .flatten()
        .filter_map(|e| std::fs::read(e.path().join("cmdline")).ok())
        .filter(|cmd| {
            let cmd = String::from_utf8_lossy(cmd);
            let args: Vec<&str> = cmd.split('\0').collect();
            args[0].rsplit('/').next() == Some("sleep") && args.get(1) == Some(&seconds)
        })
        .count()
}

/// A time to sleep that no other run of these tests has, because `sleeping_processes` counts those of
/// the whole machine. `number` is a digit.
#[cfg(target_os = "linux")]
fn own_seconds(number: u8) -> String {
    format!("{}{number}", 1_000_000 + std::process::id())
}

/// Silent processes in the ways a build agent can start them: a child of make, one in another
/// session, one whose parent ended, one without the environment, and one that ignores TERM.
#[cfg(target_os = "linux")]
fn write_silent_project(server: &Server, id: &str, seconds: &str) {
    let dir = server.tmp.path().join("work").join(id);
    std::fs::create_dir_all(&dir).unwrap();
    let script = format!(
        "sleep {s} &\nsetsid sleep {s} &\n(setsid sleep {s} &)\nenv -i /bin/sleep {s} &\n\
         sh -c 'trap \"\" TERM; sleep {s} & wait; wait'\n",
        s = seconds
    );
    std::fs::write(dir.join("build.sh"), script).unwrap();
    std::fs::write(dir.join("Makefile"), "all:\n\t@sh build.sh\n").unwrap();
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_cancelling_stops_every_process_and_frees_the_queue() {
    let first_seconds = &own_seconds(1);
    let second_seconds = &own_seconds(2);
    let server = start_server(Arc::new(LocalSubprocessRunner)).await;
    write_silent_project(&server, "first", first_seconds);
    write_silent_project(&server, "second", second_seconds);
    server.game_repo.upsert(&sample_game("first")).await.unwrap();
    server.game_repo.upsert(&sample_game("second")).await.unwrap();
    let artifacts = &server.state.artifact_repo;
    artifacts.insert_and_mark_current(&linux_artifact("first")).await.unwrap();

    server.enqueue("first").await;
    wait_for("the processes of the build", || async { sleeping_processes(first_seconds) >= 5 }).await;
    server.enqueue("second").await;

    let user = json!({ "username": "reader", "display_name": "Reader", "password": PASSWORD, "role": "USER" });
    post(&server.app, "/api/v1/users", &server.admin, user).await;
    let credentials = json!({ "username": "reader", "password": PASSWORD });
    let (_, login) = post(&server.app, "/api/v1/auth/login", "", credentials).await;
    let (status, _) = server.cancel("first", login["token"].as_str().unwrap()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(server.game("first").await.status, GameStatus::Recompiling);

    let (status, body) = server.cancel("first", &server.admin).await;
    assert_eq!(status, StatusCode::OK, "{}", body);
    // It had a Linux build, which stays available
    assert_eq!(body["status"], "ready");
    assert_eq!(body["os_ready"]["linux"], true);
    assert_eq!(artifacts.list_by_game("first").await.unwrap().len(), 1);

    wait_for("the processes to stop", || async { sleeping_processes(first_seconds) == 0 }).await;
    wait_for("the next job", || async { sleeping_processes(second_seconds) >= 5 }).await;
    let first = server.game("first").await;
    assert_eq!(first.status, GameStatus::Ready);
    assert!(has_line(&first, "Build cancelled by an administrator"));
    assert!(!has_line(&first, "[Build"), "cancelling is not a build error");

    let (status, body) = server.cancel("second", &server.admin).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "uncompiled");
    wait_for("an idle scheduler", || async {
        server.state.scheduler.active_jobs_count() == 0 && sleeping_processes(second_seconds) == 0
    })
    .await;

    // Nothing left to cancel
    assert_eq!(server.cancel("second", &server.admin).await.0, StatusCode::CONFLICT);
    assert_eq!(server.cancel("unknown", &server.admin).await.0, StatusCode::NOT_FOUND);
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_a_cancelled_build_does_not_come_back_after_a_restart() {
    let seconds = &own_seconds(3);
    let server = start_server(Arc::new(LocalSubprocessRunner)).await;
    write_silent_project(&server, "game", seconds);
    server.game_repo.upsert(&sample_game("game")).await.unwrap();
    server.game_repo.upsert(&sample_game("waiting")).await.unwrap();
    server.enqueue("game").await;
    wait_for("the processes of the build", || async { sleeping_processes(seconds) >= 5 }).await;
    server.enqueue("waiting").await;
    assert_eq!(server.game_repo.list_jobs().await.unwrap().len(), 2);

    for id in ["waiting", "game"] {
        assert_eq!(server.cancel(id, &server.admin).await.0, StatusCode::OK);
    }
    // The processes are still stopping: the server could restart now
    assert!(sleeping_processes(seconds) > 0);
    assert!(server.game_repo.list_jobs().await.unwrap().is_empty());
    let restarted = AppState::from_parts(
        Arc::clone(&server.state.config),
        Arc::clone(&server.state.user_repo),
        Arc::clone(&server.state.game_repo),
        Arc::clone(&server.state.artifact_repo),
        Arc::clone(&server.state.settings_repo),
        Arc::new(ConsoleRegistry::new_default()),
        Arc::new(FakeAiProvider::found()),
        Arc::new(FakeBuildRunner::succeeding()),
    );
    restarted.scheduler.recover_interrupted_jobs().await.unwrap();
    assert_eq!(restarted.scheduler.queue_len().await, 0);

    // A new request waits for the old processes, starts from zero, and can be cancelled too
    server.enqueue("game").await;
    let jobs = server.game_repo.list_jobs().await.unwrap();
    assert_eq!((jobs.len(), jobs[0].starts), (1, 0));
    assert_eq!(server.game("game").await.status, GameStatus::Queued);
    let (status, body) = server.cancel("game", &server.admin).await;
    assert_eq!((status, &body["status"]), (StatusCode::OK, &json!("uncompiled")));

    wait_for("the end of the job", || async {
        server.state.scheduler.active_jobs_count() == 0
    })
    .await;
    assert_eq!(sleeping_processes(seconds), 0);
    assert!(server.game_repo.list_jobs().await.unwrap().is_empty());
    for id in ["game", "waiting"] {
        let game = server.game(id).await;
        assert_eq!(game.status, GameStatus::Uncompiled);
        assert!(!has_line(&game, "restart") && !has_line(&game, "without saving"));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_cancelling_keeps_finished_platforms_and_ignores_late_progress() {
    let server = start_server(Arc::new(WindowsOnlyRunner)).await;
    let mut settings = server.state.settings_repo.get_settings().await.unwrap();
    settings.target_os.linux = true;
    server.state.settings_repo.save_settings(&settings).await.unwrap();
    server.game_repo.upsert(&sample_game("game")).await.unwrap();
    server.game_repo.upsert(&sample_game("waiting")).await.unwrap();
    server.enqueue("game").await;
    wait_for("the second target", || async {
        has_line(&server.game("game").await, "second target started")
    })
    .await;

    // A queued job never starts
    server.enqueue("waiting").await;
    let (status, body) = server.cancel("waiting", &server.admin).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "uncompiled");
    assert_eq!(body["queue_position"], Value::Null);
    assert_eq!(server.state.scheduler.queue_len().await, 0);

    let (status, body) = server.cancel("game", &server.admin).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "ready");
    wait_for("the end of the job", || async {
        server.state.scheduler.active_jobs_count() == 0
    })
    .await;

    let game = server.game("game").await;
    assert!(has_line(&game, "last words"));
    assert_eq!((game.status, game.progress), (GameStatus::Ready, 100));
    assert_eq!(game.progress_label, None);
    assert!(game.has_build && game.os_ready.windows && !game.os_ready.linux);
    assert!(game.latest_build_at.is_some());
    assert_eq!(server.game("waiting").await.status, GameStatus::Uncompiled);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_cancelling_a_partial_build_cancels_the_waiting_request_too() {
    let server = start_server(Arc::new(WindowsOnlyRunner)).await;
    let scheduler = &server.state.scheduler;
    let is_idle = || async { scheduler.active_jobs_count() == 0 };
    server.game_repo.upsert(&sample_game("game")).await.unwrap();
    server.enqueue("game").await;
    wait_for("the Windows build", || async {
        server.game("game").await.status == GameStatus::Ready && is_idle().await
    })
    .await;

    // The project has a newer commit, and two more platforms are requested one after the other
    let mut settings = server.state.settings_repo.get_settings().await.unwrap();
    settings.target_os.linux = true;
    settings.target_os.steamdeck = true;
    server.state.settings_repo.save_settings(&settings).await.unwrap();
    let mut game = server.game("game").await;
    game.repo.as_mut().unwrap().commit_hash = "def5678".to_string();
    server.game_repo.upsert(&game).await.unwrap();
    let request = |os| scheduler.enqueue_targets("game".to_string(), true, vec![os]);
    request(TargetOs::Linux).await.unwrap();
    wait_for("the Linux build", || async {
        has_line(&server.game("game").await, "second target started")
    })
    .await;
    request(TargetOs::Steamdeck).await.unwrap();
    assert_eq!(scheduler.queue_len().await, 1);

    let (status, body) = server.cancel("game", &server.admin).await;
    assert_eq!((status, &body["status"]), (StatusCode::OK, &json!("update_available")));
    assert_eq!(scheduler.queue_len().await, 0);
    assert!(server.game_repo.list_jobs().await.unwrap().is_empty());
    assert_eq!(server.cancel("game", &server.admin).await.0, StatusCode::CONFLICT);

    wait_for("the end of the job", is_idle).await;
    let game = server.game("game").await;
    assert_eq!(game.status, GameStatus::UpdateAvailable);
    let cancelled = game.logs.iter().filter(|l| l.msg.contains("cancelled by"));
    let cancelled: Vec<_> = cancelled.map(|l| l.msg.as_str()).collect();
    assert_eq!(cancelled.len(), 1);
    assert!(cancelled[0].contains("together with the one that was waiting"));
    assert!(!has_line(&game, "without saving"));
    assert!(game.os_ready.windows && !game.os_ready.linux && !game.os_ready.steamdeck);
    assert_eq!((game.builds.len(), game.builds[0].is_current), (1, true));

    // Cleaned after the build stopped, and free for the next one
    let folder = server.tmp.path().join("work/game");
    assert!(folder.is_dir() && !folder.join("tmp").exists() && !folder.join("rom").exists());
    request(TargetOs::Windows).await.unwrap();
    wait_for("the next build", || async {
        server.game("game").await.builds.len() == 2 && is_idle().await
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_cancelling_a_build_that_waits_for_quiet_hours() {
    let server = start_server(Arc::new(FakeBuildRunner::succeeding())).await;
    let days = ["MON", "TUE", "WED", "THU", "FRI", "SAT", "SUN"].map(String::from);
    let mut settings = server.state.settings_repo.get_settings().await.unwrap();
    settings.quiet_enabled = true;
    settings.quiet_rules = [("00:00", "12:00"), ("12:00", "00:00")]
        .map(|(start, end)| BlackoutWindow {
            id: start.to_string(),
            start: start.to_string(),
            end: end.to_string(),
            days: days.to_vec(),
        })
        .to_vec();
    server.state.settings_repo.save_settings(&settings).await.unwrap();
    server.game_repo.upsert(&sample_game("game")).await.unwrap();
    let scheduler = &server.state.scheduler;
    let queued = scheduler.enqueue_recompile("game".to_string(), false).await.unwrap();
    assert!(queued.progress_label.unwrap().contains("quiet hours"));

    let (status, body) = server.cancel("game", &server.admin).await;
    assert_eq!((status, &body["status"]), (StatusCode::OK, &json!("uncompiled")));
    assert_eq!(body["progress_label"], Value::Null);
    assert_eq!(scheduler.queue_len().await, 0);
    assert!(server.game_repo.list_jobs().await.unwrap().is_empty());
    assert!(has_line(&server.game("game").await, "Build cancelled by an administrator."));
}

struct FakeLab {
    _tmp: TempDir,
    state: AppState,
    game_repo: Arc<FakeGameRepository>,
}

/// Fake repositories and simulated builds, without scheduler loops.
fn start_fake_lab() -> FakeLab {
    let tmp = TempDir::new().unwrap();
    let game_repo = Arc::new(FakeGameRepository::new());
    let state = AppState::from_parts(
        Arc::new(ServerConfig::for_temp_dir(tmp.path(), true).unwrap()),
        Arc::new(FakeUserRepository::new()),
        Arc::clone(&game_repo) as Arc<dyn GameRepository>,
        Arc::new(FakeArtifactRepository::new()),
        Arc::new(FakeSettingsRepository::default()),
        Arc::new(ConsoleRegistry::new_default()),
        Arc::new(FakeAiProvider::found()),
        Arc::new(FakeBuildRunner::succeeding()),
    );
    FakeLab { _tmp: tmp, state, game_repo }
}

#[tokio::test]
async fn test_a_save_in_flight_cannot_undo_the_cancellation() {
    let lab = start_fake_lab();
    let (game_repo, scheduler) = (&lab.game_repo, &lab.state.scheduler);
    game_repo.upsert(&sample_game("game")).await.unwrap();
    let gate = Arc::new(Semaphore::new(0));
    *game_repo.recompiling_gate.lock().unwrap() = Some(Arc::clone(&gate));
    let sched = Arc::clone(scheduler);
    let job = tokio::spawn(async move { sched.execute_build_job("game".to_string()).await });
    wait_for("the save of the job", || async {
        game_repo.paused_saves.load(Ordering::SeqCst) == 1
    })
    .await;

    let sched = Arc::clone(scheduler);
    let cancelling = tokio::spawn(async move { sched.cancel_build("game").await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    gate.add_permits(100);
    let cancelled = cancelling.await.unwrap().unwrap().unwrap();
    assert_eq!(cancelled.status, GameStatus::Uncompiled);
    job.await.unwrap();

    let saved = game_repo.saved_statuses.lock().unwrap().clone();
    assert_eq!(saved, [GameStatus::Recompiling, GameStatus::Uncompiled]);
}

#[tokio::test]
async fn test_an_edit_during_a_cancelled_save_is_kept() {
    let lab = start_fake_lab();
    let (game_repo, scheduler) = (&lab.game_repo, &lab.state.scheduler);
    game_repo.upsert(&sample_game("game")).await.unwrap();
    let gate = Arc::new(Semaphore::new(0));
    *game_repo.recompiling_gate.lock().unwrap() = Some(Arc::clone(&gate));
    let sched = Arc::clone(scheduler);
    let job = tokio::spawn(async move { sched.execute_build_job("game".to_string()).await });
    wait_for("the save of the job", || async {
        game_repo.paused_saves.load(Ordering::SeqCst) == 1
    })
    .await;

    let sched = Arc::clone(scheduler);
    let cancelling = tokio::spawn(async move { sched.cancel_build("game").await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut edit = |game: &mut Game| {
        game.title = "New title".to_string();
        game.logs.push(JobLog::now("info", "line of the edit"));
        true
    };
    game_repo.update("game", &mut edit).await.unwrap();
    gate.add_permits(1);
    let cancelled = cancelling.await.unwrap().unwrap().unwrap();
    job.await.unwrap();

    let stored = game_repo.find_by_id("game").await.unwrap().unwrap();
    for game in [cancelled, stored] {
        assert_eq!(game.status, GameStatus::Uncompiled);
        assert_eq!(game.title, "New title");
        for line in ["line of the edit", "Allocated", "Build cancelled by an administrator."] {
            assert!(has_line(&game, line), "{line}");
        }
    }
    assert_eq!(game_repo.paused_saves.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn test_cancelling_between_the_search_and_its_build() {
    let lab = start_fake_lab();
    let (game_repo, scheduler) = (&lab.game_repo, &lab.state.scheduler);
    let mut game = sample_game("game");
    game.strategy = None;
    game_repo.upsert(&game).await.unwrap();

    // The lock is given in order: first the search stores `preparing`, and then comes the
    // cancellation, before the search can queue the build
    scheduler.trigger_discovery("game".to_string(), true).await.unwrap();
    let owners = lab.state.discovery_service.lock_owners().await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let sched = Arc::clone(scheduler);
    let cancelling = tokio::spawn(async move { sched.cancel_build("game").await });
    tokio::time::sleep(Duration::from_millis(50)).await;
    drop(owners);
    assert!(cancelling.await.unwrap().unwrap().is_some());

    tokio::time::sleep(Duration::from_millis(100)).await;
    let game = game_repo.find_by_id("game").await.unwrap().unwrap();
    assert!(game.strategy.is_some(), "the search had ended");
    assert_eq!(game.status, GameStatus::Uncompiled);
    assert!(has_line(&game, "Build cancelled by an administrator."));
    assert_eq!(scheduler.queue_len().await, 0);
    assert!(game_repo.list_jobs().await.unwrap().is_empty());
}

#[tokio::test]
async fn test_cancelled_job_leaves_its_working_status_when_the_database_is_busy() {
    let tmp = TempDir::new().unwrap();
    let game_repo = Arc::new(FakeGameRepository::new());
    let artifact_repo = Arc::new(FakeArtifactRepository::new());
    artifact_repo.insert_raw(&linux_artifact("game")).await.unwrap();
    let state = AppState::from_parts(
        Arc::new(ServerConfig::for_temp_dir(tmp.path(), true).unwrap()),
        Arc::new(FakeUserRepository::new()),
        Arc::clone(&game_repo) as Arc<dyn GameRepository>,
        artifact_repo,
        Arc::new(FakeSettingsRepository::default()),
        Arc::new(ConsoleRegistry::new_default()),
        Arc::new(FakeAiProvider::found()),
        Arc::new(LocalSubprocessRunner),
    );
    game_repo.upsert(&sample_game("game")).await.unwrap();
    let scheduler = Arc::clone(&state.scheduler);
    let job = tokio::spawn(async move { scheduler.execute_build_job("game".to_string()).await });
    wait_for("the build", || async {
        game_repo.find_by_id("game").await.unwrap().unwrap().status == GameStatus::Recompiling
    })
    .await;

    game_repo.busy_final_saves.store(2, Ordering::SeqCst);
    let cancelled = state.scheduler.cancel_build("game").await.unwrap().unwrap();
    assert_eq!(cancelled.status, GameStatus::Ready);
    job.await.unwrap();
    let game = game_repo.find_by_id("game").await.unwrap().unwrap();
    assert_eq!(game.status, GameStatus::Ready);
    assert!(state.scheduler.cancel_build("game").await.unwrap().is_none());
}

#[tokio::test]
async fn test_silent_build_shows_a_warning_until_it_prints_again() {
    let tmp = TempDir::new().unwrap();
    let pool = init_database(&tmp.path().join("test.db")).await.unwrap();
    let repo = Arc::new(GameRepositoryImpl::new(pool));
    let mut game = sample_game("game");
    game.status = GameStatus::Recompiling;
    repo.upsert(&game).await.unwrap();
    let update = |line: &str| BuildProgressUpdate {
        progress: 40,
        progress_label: Some("Compiling sample".to_string()),
        phase_index: 3,
        indeterminate: false,
        last_activity_at: None,
        stalled_since: None,
        new_logs: vec![JobLog::now("info", line)],
    };
    let warnings = |game: &Game| game.logs.iter().filter(|l| l.level == "warn").count();

    let (tx, mut rx) = mpsc::channel::<BuildProgressUpdate>(8);
    let (sse_tx, mut sse_rx) = broadcast::channel(8);
    let stall_warning = Some(Duration::from_millis(200));
    let mut writer =
        BuildProgressWriter::new(repo.clone(), sse_tx, "game".to_string(), stall_warning);
    writer.record(update("before")).await;
    let silence = tokio::time::timeout(Duration::from_secs(2), writer.next_event(&mut rx)).await;
    assert!(silence.is_err());

    let stalled = repo.find_by_id("game").await.unwrap().unwrap();
    assert!(stalled.stalled_since.is_some());
    assert_eq!((stalled.status, stalled.progress), (GameStatus::Recompiling, 40));
    assert_eq!(warnings(&stalled), 1, "one warning per silence");
    assert!(has_line(&stalled, "Current step: Compiling sample"));
    let _ = sse_rx.try_recv().unwrap();
    let event = serde_json::to_value(sse_rx.try_recv().unwrap()).unwrap();
    assert!(event.to_string().contains("\"stalled_since\":\"20"));

    tx.send(update("after")).await.unwrap();
    let event = writer.next_event(&mut rx).await.unwrap();
    writer.record(event).await;
    writer.finish().await;
    let resumed = repo.find_by_id("game").await.unwrap().unwrap();
    assert_eq!(resumed.stalled_since, None);
    assert_eq!(warnings(&resumed), 1);
}
