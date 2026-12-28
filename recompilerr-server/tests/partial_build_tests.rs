//! Builds of only some platforms must not touch the builds of the others.

#[allow(dead_code)]
mod fakes;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use chrono::Utc;
use http_body_util::BodyExt;
use recompilerr_server::api::router::build_router;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::local::database::init_database;
use recompilerr_server::data::model::app_settings::AppSettings;
use recompilerr_server::data::model::blackout_window::BlackoutWindow;
use recompilerr_server::data::model::build_artifact::BuildArtifact;
use recompilerr_server::data::model::console_id::ConsoleId;
use recompilerr_server::data::model::game::Game;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::model::recomp_job::RecompJob;
use recompilerr_server::data::model::sse_event::SseEvent;
use recompilerr_server::data::model::target_os::TargetOs::{self, Linux, Steamdeck, Windows};
use recompilerr_server::data::model::target_os_flags::TargetOsFlags;
use recompilerr_server::data::repo::artifact_repository_impl::ArtifactRepositoryImpl;
use recompilerr_server::data::repo::game_repository_impl::GameRepositoryImpl;
use recompilerr_server::data::repo::settings_repository_impl::SettingsRepositoryImpl;
use recompilerr_server::data::repo::user_repository_impl::UserRepositoryImpl;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use recompilerr_server::util::file_storage::sha256_file;
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::sync::Semaphore;
use tower::ServiceExt;

use fakes::fake_ai_provider::FakeAiProvider;
use fakes::fake_build_runner::FakeBuildRunner;

const GAME_ID: &str = "sample";
/// Not the commit that `FakeAiProvider` finds, which the first build uses.
const NEWER: &str = "def5678";

struct Lab {
    state: AppState,
    runner: Arc<FakeBuildRunner>,
}

impl Lab {
    /// With the real database, and without background loops.
    async fn start(dir: &Path, runner: FakeBuildRunner) -> Self {
        let config = ServerConfig::for_temp_dir(dir, false).unwrap();
        let pool = init_database(&config.db_path()).await.unwrap();
        let runner = Arc::new(runner);
        let state = AppState::from_parts(
            Arc::new(config),
            Arc::new(UserRepositoryImpl::new(pool.clone())),
            Arc::new(GameRepositoryImpl::new(pool.clone())),
            Arc::new(ArtifactRepositoryImpl::new(pool.clone())),
            Arc::new(SettingsRepositoryImpl::new(pool)),
            Arc::new(ConsoleRegistry::new_default()),
            Arc::new(FakeAiProvider::found()),
            Arc::clone(&runner) as _,
        );
        Self { state, runner }
    }

    /// A game with a Windows build, and then all the platforms enabled.
    async fn with_windows_build(dir: &Path, runner: FakeBuildRunner) -> Self {
        let lab = Self::start(dir, runner).await;
        lab.state.game_repo.upsert(&new_game()).await.unwrap();
        if let Some(gate) = &lab.runner.gate {
            gate.add_permits(1);
        }
        lab.state
            .scheduler
            .execute_build_job(GAME_ID.to_string())
            .await;
        assert_eq!(lab.game().await.status, GameStatus::Ready);
        assert_eq!(lab.take_requested(), [Windows]);
        lab.save_settings(|_| {}).await;
        lab
    }

    /// Every platform enabled, plus `change`.
    async fn save_settings(&self, change: impl Fn(&mut AppSettings)) {
        let mut settings = AppSettings::default();
        settings.target_os.linux = true;
        settings.target_os.steamdeck = true;
        settings.concurrency = 2;
        change(&mut settings);
        self.state
            .settings_repo
            .save_settings(&settings)
            .await
            .unwrap();
    }

    async fn game(&self) -> Game {
        let found = self.state.game_repo.find_by_id(GAME_ID).await.unwrap();
        found.unwrap()
    }

    async fn set_project_commit(&self, commit: &str) {
        let mut game = self.game().await;
        game.repo.as_mut().unwrap().commit_hash = commit.to_string();
        game.update_summary = Some("New release".to_string());
        self.state.game_repo.upsert(&game).await.unwrap();
    }

    async fn request(&self, targets: &[TargetOs]) -> Game {
        self.state
            .scheduler
            .enqueue_targets(GAME_ID.to_string(), true, targets.to_vec())
            .await
            .unwrap()
    }

    /// Requests the platforms and waits for the job to end. Needs the background loops.
    async fn build(&self, targets: &[TargetOs]) -> Game {
        self.request(targets).await;
        self.wait_until_idle().await
    }

    async fn wait_until_idle(&self) -> Game {
        for _ in 0..500 {
            if self.jobs().await.is_empty() {
                return self.game().await;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("timed out, game is {:?}", self.game().await);
    }

    async fn wait_until_requested(&self, targets: &[TargetOs]) {
        for _ in 0..500 {
            if *self.runner.requested.lock().unwrap() == targets {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("built {:?}", self.runner.requested.lock().unwrap());
    }

    async fn jobs(&self) -> Vec<RecompJob> {
        self.state.game_repo.list_jobs().await.unwrap()
    }

    async fn stored_targets(&self) -> Option<Vec<TargetOs>> {
        let jobs = self.jobs().await;
        assert_eq!(jobs.len(), 1);
        jobs[0].targets.clone()
    }

    /// What a download of this platform would serve.
    async fn current(&self, os: TargetOs) -> Option<BuildArtifact> {
        self.state
            .artifact_repo
            .find_current_for_game_os(GAME_ID, os)
            .await
            .unwrap()
    }

    async fn assert_still_served(&self, build: &BuildArtifact) {
        let current = self.current(build.target_os).await.unwrap();
        assert_eq!(current.id, build.id);
        assert!(current.is_current);
        assert_file_intact(&current);
    }

    fn take_requested(&self) -> Vec<TargetOs> {
        std::mem::take(&mut self.runner.requested.lock().unwrap())
    }
}

fn new_game() -> Game {
    let now = Utc::now().to_rfc3339();
    Game {
        id: GAME_ID.to_string(),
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

fn always_quiet() -> Vec<BlackoutWindow> {
    [("00:00", "12:00"), ("12:00", "00:00")]
        .map(|(start, end)| BlackoutWindow {
            id: start.to_string(),
            start: start.to_string(),
            end: end.to_string(),
            days: ["MON", "TUE", "WED", "THU", "FRI", "SAT", "SUN"]
                .map(String::from)
                .to_vec(),
        })
        .to_vec()
}

fn assert_file_intact(build: &BuildArtifact) {
    let sha256 = sha256_file(Path::new(&build.file_path)).unwrap();
    assert_eq!(sha256, build.sha256);
}

#[tokio::test]
async fn a_partial_build_leaves_the_other_platforms_alone() {
    let tmp = TempDir::new().unwrap();
    let lab = Lab::with_windows_build(tmp.path(), FakeBuildRunner::succeeding()).await;
    lab.save_settings(|s| s.retention = "last1".to_string()).await;
    lab.state.scheduler.start_background_loops();
    let windows = lab.current(Windows).await.unwrap();

    // The second time, retention deletes the first Linux build
    for _ in 0..2 {
        let game = lab.build(&[Linux]).await;
        assert_eq!(game.status, GameStatus::Ready);
        assert!(game.os_ready.windows && game.os_ready.linux && !game.os_ready.steamdeck);
        assert_eq!(game.builds.len(), 2);
    }

    assert_eq!(lab.take_requested(), [Linux, Linux]);
    lab.assert_still_served(&windows).await;
    assert_file_intact(&lab.current(Linux).await.unwrap());
}

#[tokio::test]
async fn a_partial_build_of_a_newer_commit_keeps_the_update_for_the_others() {
    let tmp = TempDir::new().unwrap();
    let lab = Lab::with_windows_build(tmp.path(), FakeBuildRunner::succeeding()).await;
    lab.state.scheduler.start_background_loops();
    let windows = lab.current(Windows).await.unwrap();
    lab.set_project_commit(NEWER).await;

    let game = lab.build(&[Linux]).await;
    assert_eq!(game.status, GameStatus::UpdateAvailable);
    assert_eq!(game.update_summary.as_deref(), Some("New release"));
    assert_eq!(lab.current(Linux).await.unwrap().commit_hash, NEWER);
    lab.assert_still_served(&windows).await;

    let game = lab.build(&[Windows]).await;
    assert_eq!(game.status, GameStatus::Ready);
    assert!(game.update_summary.is_none());
}

#[tokio::test]
async fn a_failed_partial_build_names_the_platform_and_keeps_the_game_usable() {
    let tmp = TempDir::new().unwrap();
    let lab = Lab::with_windows_build(tmp.path(), FakeBuildRunner::succeeding()).await;
    lab.state.scheduler.start_background_loops();
    let windows = lab.current(Windows).await.unwrap();
    *lab.runner.failing_targets.lock().unwrap() = vec![Linux];

    let game = lab.build(&[Linux]).await;
    assert_eq!(game.status, GameStatus::Ready);
    assert!(game.has_build && game.os_ready.windows && !game.os_ready.linux);
    assert!(game.error_diagnosis.unwrap().contains("Linux x86_64"));
    assert!(game
        .logs
        .iter()
        .any(|l| l.level == "error" && l.msg.contains("Linux")));
    lab.assert_still_served(&windows).await;

    let game = lab.build(&[Linux, Steamdeck]).await;
    assert_eq!(game.status, GameStatus::Ready);
    assert!(game.os_ready.windows && !game.os_ready.linux && game.os_ready.steamdeck);
    let diagnosis = game.error_diagnosis.unwrap();
    assert!(diagnosis.contains("Linux x86_64") && !diagnosis.contains("Steam Deck"));

    // A failed full build still ends as failed
    *lab.runner.failing_targets.lock().unwrap() = vec![Windows, Linux, Steamdeck];
    lab.state
        .scheduler
        .enqueue_recompile(GAME_ID.to_string(), true)
        .await
        .unwrap();
    assert_eq!(lab.wait_until_idle().await.status, GameStatus::Failed);
}

#[tokio::test]
async fn requests_for_a_queued_game_are_merged() {
    let tmp = TempDir::new().unwrap();
    let lab = Lab::with_windows_build(tmp.path(), FakeBuildRunner::succeeding()).await;
    let scheduler = &lab.state.scheduler;

    scheduler
        .enqueue_targets(GAME_ID.to_string(), false, vec![Linux])
        .await
        .unwrap();
    assert!(!lab.jobs().await[0].force);
    lab.request(&[Steamdeck, Linux]).await;
    assert_eq!(lab.stored_targets().await, Some(vec![Linux, Steamdeck]));
    assert!(lab.jobs().await[0].force);

    scheduler
        .enqueue_recompile(GAME_ID.to_string(), false)
        .await
        .unwrap();
    assert_eq!(lab.stored_targets().await, None);
    let game = lab.request(&[Linux]).await;
    assert_eq!(lab.stored_targets().await, None);
    assert!(lab.jobs().await[0].force);
    assert_eq!(game.queue_position, Some(1));
    assert_eq!(scheduler.queue_len().await, 1);

    scheduler.start_background_loops();
    lab.wait_until_idle().await;
    assert_eq!(lab.take_requested(), [Windows, Linux, Steamdeck]);
}

#[tokio::test]
async fn a_request_during_a_build_waits_for_it_to_end() {
    let tmp = TempDir::new().unwrap();
    let gate = Arc::new(Semaphore::new(0));
    let runner = FakeBuildRunner::succeeding_when_released(Arc::clone(&gate));
    let lab = Lab::with_windows_build(tmp.path(), runner).await;
    lab.state.scheduler.start_background_loops();

    lab.request(&[Linux]).await;
    lab.wait_until_requested(&[Linux]).await;
    let game = lab.request(&[Steamdeck]).await;
    assert_eq!(game.status, GameStatus::Recompiling);
    // A restart now has to repeat the first one too
    assert_eq!(lab.stored_targets().await, Some(vec![Steamdeck, Linux]));

    // There are two slots, but one game never uses both
    tokio::time::sleep(Duration::from_millis(100)).await;
    lab.wait_until_requested(&[Linux]).await;
    assert_eq!(lab.game().await.status, GameStatus::Recompiling);

    gate.add_permits(1);
    lab.wait_until_requested(&[Linux, Steamdeck]).await;
    assert_eq!(lab.game().await.status, GameStatus::Recompiling);
    assert_eq!(lab.stored_targets().await, Some(vec![Steamdeck]));

    gate.add_permits(1);
    let game = lab.wait_until_idle().await;
    assert_eq!(game.status, GameStatus::Ready);
    assert!(game.os_ready.linux && game.os_ready.steamdeck);
    assert_eq!(lab.take_requested(), [Linux, Steamdeck]);
}

#[tokio::test]
async fn a_game_requested_again_is_queued_when_its_build_ends() {
    let tmp = TempDir::new().unwrap();
    let gate = Arc::new(Semaphore::new(0));
    let runner = FakeBuildRunner::succeeding_when_released(Arc::clone(&gate));
    let lab = Lab::with_windows_build(tmp.path(), runner).await;
    lab.state.scheduler.start_background_loops();

    lab.request(&[Linux]).await;
    lab.wait_until_requested(&[Linux]).await;
    lab.request(&[Steamdeck]).await;
    let mut events = lab.state.sse_tx.subscribe();
    gate.add_permits(2);
    lab.wait_until_idle().await;

    let mut statuses = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let SseEvent::GameUpdated(game) = event {
            statuses.push(game.status);
        }
    }
    assert!(statuses.contains(&GameStatus::Queued), "{:?}", statuses);
    assert_eq!(statuses.last(), Some(&GameStatus::Ready));
}

#[tokio::test]
async fn a_request_that_arrives_while_the_job_closes_stays_queued() {
    let tmp = TempDir::new().unwrap();
    let gate = Arc::new(Semaphore::new(0));
    let runner = FakeBuildRunner::succeeding_when_released(Arc::clone(&gate));
    let lab = Lab::with_windows_build(tmp.path(), runner).await;
    let scheduler = &lab.state.scheduler;
    scheduler.start_background_loops();
    lab.request(&[Steamdeck]).await;
    lab.wait_until_requested(&[Steamdeck]).await;

    // Quiet hours keep the second job in the queue, where its status can be checked
    lab.save_settings(|s| {
        s.quiet_enabled = true;
        s.quiet_rules = always_quiet();
    })
    .await;
    // The request waits for the lock first, and then the job that ends does
    let owners = lab.state.discovery_service.lock_owners().await;
    let request = {
        let scheduler = Arc::clone(scheduler);
        tokio::spawn(async move {
            scheduler
                .enqueue_targets(GAME_ID.to_string(), false, vec![Linux])
                .await
        })
    };
    tokio::time::sleep(Duration::from_millis(50)).await;
    gate.add_permits(1);
    while lab.game().await.status != GameStatus::Ready {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    drop(owners);
    request.await.unwrap().unwrap();
    while scheduler.active_jobs_count() > 0 {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    let game = lab.game().await;
    assert_eq!(game.status, GameStatus::Queued);
    assert!(!game.logs.iter().any(|l| l.msg.contains("ended without")));
    assert_eq!(scheduler.queue_len().await, 1);
    assert_eq!(lab.stored_targets().await, Some(vec![Linux]));
}

#[tokio::test]
async fn an_interrupted_partial_build_is_still_partial_after_a_restart() {
    let tmp = TempDir::new().unwrap();
    let before = Lab::with_windows_build(tmp.path(), FakeBuildRunner::succeeding()).await;
    before.request(&[Linux]).await;
    before.state.game_repo.mark_job_started(GAME_ID).await.unwrap();
    drop(before);

    let after = Lab::start(tmp.path(), FakeBuildRunner::succeeding()).await;
    let scheduler = &after.state.scheduler;
    scheduler.recover_interrupted_jobs().await.unwrap();
    assert_eq!(after.game().await.status, GameStatus::Queued);
    assert_eq!(after.stored_targets().await, Some(vec![Linux]));

    scheduler.start_background_loops();
    let game = after.wait_until_idle().await;
    assert_eq!(game.status, GameStatus::Ready);
    assert!(game.os_ready.windows && game.os_ready.linux);
    assert_eq!(after.take_requested(), [Linux]);
}

#[tokio::test]
async fn a_platform_disabled_while_it_waits_is_not_built() {
    let tmp = TempDir::new().unwrap();
    let lab = Lab::with_windows_build(tmp.path(), FakeBuildRunner::succeeding()).await;
    lab.request(&[Linux]).await;
    lab.save_settings(|s| s.target_os.linux = false).await;
    lab.state.scheduler.start_background_loops();

    let game = lab.wait_until_idle().await;
    assert_eq!(game.status, GameStatus::Ready);
    assert!(game.logs.last().unwrap().msg.contains("no longer enabled"));
    assert!(lab.take_requested().is_empty());
}

#[tokio::test]
async fn automatic_updates_retry_only_the_platform_that_is_behind() {
    let tmp = TempDir::new().unwrap();
    let lab = Lab::with_windows_build(tmp.path(), FakeBuildRunner::succeeding()).await;
    lab.save_settings(|s| {
        s.target_os.steamdeck = false;
        s.auto_recompile = true;
    })
    .await;
    lab.state.scheduler.start_background_loops();
    lab.set_project_commit("0000001").await;
    lab.build(&[Linux]).await;
    lab.take_requested();

    // Linux is one commit behind Windows, as after a new release that only fails for Linux
    let mut game = lab.game().await;
    let repo = game.repo.as_mut().unwrap();
    repo.last_check_at = Some("2020-01-01T00:00:00+00:00".to_string());
    game.status = GameStatus::UpdateAvailable;
    lab.state.game_repo.upsert(&game).await.unwrap();

    lab.state.scheduler.run_periodic_check(7).await;
    let game = lab.wait_until_idle().await;
    assert_eq!(lab.take_requested(), [Linux]);
    assert_eq!(game.status, GameStatus::Ready);
}

async fn send(
    app: &axum::Router,
    method: Method,
    uri: &str,
    token: &str,
    body: Value,
) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {}", token))
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

#[tokio::test]
async fn the_api_validates_the_requested_platforms() {
    let tmp = TempDir::new().unwrap();
    let lab = Lab::with_windows_build(tmp.path(), FakeBuildRunner::succeeding()).await;
    lab.save_settings(|s| s.target_os.steamdeck = false).await;
    let app = build_router(lab.state.clone());
    let account = json!({ "username": "admin", "password": "AdminPassword123!" });
    let (_, setup) = send(&app, Method::POST, "/api/v1/auth/setup", "", account).await;
    let admin = setup["token"].as_str().unwrap();
    let uri = format!("/api/v1/games/{}/recompile", GAME_ID);

    for body in [
        json!({ "targets": [] }),
        json!({ "targets": ["beos"] }),
        json!({ "targets": ["steamdeck"] }),
        json!({ "targets": ["linux", "macos"] }),
        json!({ "targets": "linux" }),
    ] {
        let (status, _) = send(&app, Method::POST, &uri, admin, body.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{}", body);
    }
    assert!(lab.jobs().await.is_empty());

    let user = json!({ "username": "elena", "display_name": "Elena", "password": "UserPassword123!", "role": "USER" });
    let (status, _) = send(&app, Method::POST, "/api/v1/users", admin, user.clone()).await;
    assert_eq!(status, StatusCode::CREATED);
    let (_, login) = send(&app, Method::POST, "/api/v1/auth/login", "", user).await;
    let user_token = login["token"].as_str().unwrap();
    let linux = json!({ "targets": ["linux"], "force": true });
    let (status, _) = send(&app, Method::POST, &uri, user_token, linux.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let missing = json!({ "only_missing": true, "force": true });
    let (status, game) = send(&app, Method::POST, &uri, admin, missing.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(game["status"], "queued");
    assert_eq!(lab.stored_targets().await, Some(vec![Linux]));
    let (status, _) = send(&app, Method::POST, &uri, admin, linux).await;
    assert_eq!(status, StatusCode::OK);

    lab.state.scheduler.start_background_loops();
    lab.wait_until_idle().await;
    let (status, _) = send(&app, Method::POST, &uri, admin, missing.clone()).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(lab.game().await.status, GameStatus::Ready);
    assert_eq!(lab.take_requested(), [Linux]);
    let unknown = "/api/v1/games/unknown/recompile";
    let (status, _) = send(&app, Method::POST, unknown, admin, missing).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (_, server) = send(&app, Method::GET, "/api/v1/server/status", admin, json!({})).await;
    assert_eq!(server["target_os"]["linux"], true);
    assert_eq!(server["target_os"]["steamdeck"], false);
    let (_, openapi) = send(&app, Method::GET, "/api/v1/openapi.json", "", json!({})).await;
    let schemas = &openapi["components"]["schemas"];
    let request = &schemas["RecompileRequest"]["properties"];
    assert!(request["targets"].is_object() && request["only_missing"].is_object());
    assert!(schemas["ServerStatus"]["properties"]["target_os"].is_object());
}
