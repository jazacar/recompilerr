//! Behaviour while SQLite is busy or a build prints a lot of output.

#[allow(dead_code)]
mod fakes;

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use axum::response::Response;
use axum::Router;
use chrono::Utc;
use http_body_util::BodyExt;
use recompilerr_server::api::router::build_router;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::local::database::init_database;
use recompilerr_server::data::model::build_progress_update::BuildProgressUpdate;
use recompilerr_server::data::model::console_id::ConsoleId;
use recompilerr_server::data::model::game::Game;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::model::job_log::{JobLog, MAX_GAME_LOGS};
use recompilerr_server::data::model::target_os_flags::TargetOsFlags;
use recompilerr_server::data::repo::artifact_repository_impl::ArtifactRepositoryImpl;
use recompilerr_server::data::repo::game_repository::GameRepository;
use recompilerr_server::data::repo::game_repository_impl::GameRepositoryImpl;
use recompilerr_server::data::repo::settings_repository_impl::SettingsRepositoryImpl;
use recompilerr_server::data::repo::user_repository_impl::UserRepositoryImpl;
use recompilerr_server::di::app_state::AppState;
#[cfg(target_os = "linux")]
use recompilerr_server::engine::builder::build_runner::wrap_cpu_limited_command;
#[cfg(unix)]
use recompilerr_server::engine::builder::build_runner::wrap_cpu_limited_command_with;
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use recompilerr_server::engine::scheduler::build_progress_writer::BuildProgressWriter;
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::sync::{broadcast, mpsc};
use tower::ServiceExt;

use crate::fakes::fake_ai_provider::FakeAiProvider;
use crate::fakes::fake_artifact_repository::FakeArtifactRepository;
use crate::fakes::fake_build_runner::FakeBuildRunner;
use crate::fakes::fake_game_repository::FakeGameRepository;
use crate::fakes::fake_settings_repository::FakeSettingsRepository;
use crate::fakes::fake_user_repository::FakeUserRepository;

const GAME_ID: &str = "sample-game";
const PASSWORD: &str = "SamplePassword123!";

fn sample_game(status: GameStatus) -> Game {
    let now = Utc::now().to_rfc3339();
    Game {
        id: GAME_ID.to_string(),
        console_id: ConsoleId::Switch,
        title: "Sample Game".to_string(),
        initials: "SG".to_string(),
        title_id: "0100000000010000".to_string(),
        cover_url: None,
        cover_path: None,
        rom_path: None,
        rom_file_name: None,
        rom_size_bytes: 0,
        status,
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
        logs: vec![],
        created_at: now.clone(),
        updated_at: now,
    }
}

fn update(progress: u8, line: &str) -> BuildProgressUpdate {
    BuildProgressUpdate {
        progress,
        progress_label: Some(format!("Compiling · {}%", progress)),
        phase_index: 3,
        indeterminate: false,
        last_activity_at: None,
        stalled_since: None,
        new_logs: vec![JobLog::now("info", line)],
    }
}

fn has_line(game: &Game, line: &str) -> bool {
    game.logs.iter().any(|l| l.msg == line)
}

async fn request(
    app: &Router,
    method: Method,
    uri: &str,
    token: Option<&str>,
    body: Value,
) -> Response {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json");
    if let Some(t) = token {
        builder = builder.header("authorization", format!("Bearer {}", t));
    }
    let req = builder.body(Body::from(body.to_string())).unwrap();
    app.clone().oneshot(req).await.unwrap()
}

async fn login(app: &Router) -> Response {
    let body = json!({ "username": "admin", "password": PASSWORD });
    request(app, Method::POST, "/api/v1/auth/login", None, body).await
}

async fn json_body(resp: Response) -> Value {
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

async fn setup_admin(app: &Router) -> String {
    let body = json!({ "username": "admin", "password": PASSWORD });
    let resp = request(app, Method::POST, "/api/v1/auth/setup", None, body).await;
    assert_eq!(resp.status(), StatusCode::CREATED);
    json_body(resp).await["token"].as_str().unwrap().to_string()
}

fn fake_state(tmp: &TempDir, game_repo: &Arc<FakeGameRepository>, runner: FakeBuildRunner) -> AppState {
    AppState::from_parts(
        Arc::new(ServerConfig::for_temp_dir(tmp.path(), false).unwrap()),
        Arc::new(FakeUserRepository::new()),
        Arc::clone(game_repo) as Arc<dyn GameRepository>,
        Arc::new(FakeArtifactRepository::new()),
        Arc::new(FakeSettingsRepository::default()),
        Arc::new(ConsoleRegistry::new_default()),
        Arc::new(FakeAiProvider::found()),
        Arc::new(runner),
    )
}

#[tokio::test]
async fn test_locked_database_allows_login_and_answers_503_to_other_writes() {
    let tmp = TempDir::new().unwrap();
    let config = ServerConfig::for_temp_dir(tmp.path(), true).unwrap();
    let db_path = config.db_path();
    let app = build_router(AppState::from_config(config).await.unwrap());
    let token = setup_admin(&app).await;

    let other_pool = init_database(&db_path).await.unwrap();
    let lock = other_pool.begin_with("BEGIN IMMEDIATE").await.unwrap();

    let started = Instant::now();
    let resp = login(&app).await;
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(started.elapsed() < Duration::from_secs(5), "login waited for the lock");
    assert!(json_body(resp).await["token"].is_string());

    let create_user = json!({ "username": "second", "display_name": "Second", "password": PASSWORD, "role": "USER" });
    let resp = request(&app, Method::POST, "/api/v1/users", Some(&token), create_user.clone()).await;
    assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(resp.headers()["retry-after"], "5");
    let body = json_body(resp).await;
    assert_eq!(body["code"], "database_busy");
    assert!(!body["error"].as_str().unwrap().contains("locked"));

    drop(lock);
    let resp = request(&app, Method::POST, "/api/v1/users", Some(&token), create_user).await;
    assert_eq!(resp.status(), StatusCode::CREATED);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_many_logins_during_a_long_lock_do_not_use_up_the_connections() {
    let tmp = TempDir::new().unwrap();
    let mut config = ServerConfig::for_temp_dir(tmp.path(), true).unwrap();
    // More parallel logins of one user than the login limit admits
    config.login_limits.max_failures = 0;
    let db_path = config.db_path();
    let app = build_router(AppState::from_config(config).await.unwrap());
    let token = setup_admin(&app).await;

    let other_pool = init_database(&db_path).await.unwrap();
    let lock = other_pool.begin_with("BEGIN IMMEDIATE").await.unwrap();

    // More logins than connections in the pool
    let logins: Vec<_> = (0..12)
        .map(|_| {
            let app = app.clone();
            tokio::spawn(async move { login(&app).await.status() })
        })
        .collect();
    for login in logins {
        assert_eq!(login.await.unwrap(), StatusCode::OK);
    }

    let read = request(&app, Method::GET, "/api/v1/games", Some(&token), json!({}));
    let resp = tokio::time::timeout(Duration::from_secs(2), read)
        .await
        .expect("no connection left for reads");
    assert_eq!(resp.status(), StatusCode::OK);
    drop(lock);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_concurrent_logins_while_a_build_prints_thousands_of_lines() {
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
        Arc::new(FakeBuildRunner::printing(3000)),
    );
    let app = build_router(state.clone());
    setup_admin(&app).await;
    game_repo.upsert(&sample_game(GameStatus::Uncompiled)).await.unwrap();

    let scheduler = Arc::clone(&state.scheduler);
    let build = tokio::spawn(async move { scheduler.execute_build_job(GAME_ID.to_string()).await });
    let mut logins = 0;
    while !build.is_finished() || logins == 0 {
        let batch = futures::future::join_all((0..4).map(|_| login(&app))).await;
        assert!(batch.iter().all(|r| r.status() == StatusCode::OK));
        logins += batch.len();
    }
    build.await.unwrap();

    let game = game_repo.find_by_id(GAME_ID).await.unwrap().unwrap();
    assert_eq!(game.status, GameStatus::Ready);
    assert!(has_line(&game, "output line 3000"));
    assert!(game.logs.len() <= MAX_GAME_LOGS);
}

#[tokio::test]
async fn test_build_output_is_grouped_in_few_writes_but_every_line_goes_to_sse() {
    let repo = Arc::new(FakeGameRepository::new());
    repo.upsert(&sample_game(GameStatus::Recompiling)).await.unwrap();
    let (sse_tx, mut sse_rx) = broadcast::channel(4096);
    let (tx, mut rx) = mpsc::channel(256);
    let started = Instant::now();
    tokio::spawn(async move {
        for n in 1..=2000 {
            tx.send(update(50, &format!("line {}", n))).await.unwrap();
        }
    });

    let mut writer = BuildProgressWriter::new(repo.clone(), sse_tx, GAME_ID.to_string(), None);
    while let Some(ev) = writer.next_event(&mut rx).await {
        writer.record(ev).await;
    }
    assert!(writer.finish().await.is_empty());

    let max_writes = started.elapsed().as_secs() as usize + 2;
    let writes = repo.progress_writes.load(Ordering::SeqCst);
    assert!(writes <= max_writes, "{} writes", writes);

    for n in 1..=2000 {
        let event = serde_json::to_value(sse_rx.try_recv().unwrap()).unwrap();
        assert!(event.to_string().contains(&format!("\"line {}\"", n)));
    }
    let game = repo.find_by_id(GAME_ID).await.unwrap().unwrap();
    assert_eq!(game.logs.len(), MAX_GAME_LOGS);
    assert_eq!(game.logs[0].msg, "line 1501");
    assert_eq!(game.logs[MAX_GAME_LOGS - 1].msg, "line 2000");
}

#[tokio::test]
async fn test_progress_reaches_sse_when_the_game_cannot_be_read() {
    let repo = Arc::new(FakeGameRepository::new());
    repo.upsert(&sample_game(GameStatus::Recompiling)).await.unwrap();
    let (sse_tx, mut sse_rx) = broadcast::channel(16);
    let mut writer = BuildProgressWriter::new(repo.clone(), sse_tx, GAME_ID.to_string(), None);

    writer.record(update(10, "first")).await;
    repo.reads_busy.store(true, Ordering::SeqCst);
    writer.record(update(20, "second")).await;
    writer.record(update(30, "third")).await;

    let mut last = String::new();
    for _ in 0..3 {
        last = serde_json::to_string(&sse_rx.try_recv().unwrap()).unwrap();
    }
    for line in ["first", "second", "third"] {
        assert_eq!(last.matches(&format!("\"{}\"", line)).count(), 1, "{}", line);
    }

    // A deleted game is never sent again
    repo.reads_busy.store(false, Ordering::SeqCst);
    repo.delete(GAME_ID).await.unwrap();
    writer.record(update(40, "fourth")).await;
    repo.reads_busy.store(true, Ordering::SeqCst);
    writer.record(update(50, "fifth")).await;
    assert!(sse_rx.try_recv().is_err());
}

#[tokio::test]
async fn test_pending_progress_is_written_when_the_build_goes_quiet() {
    let repo = Arc::new(FakeGameRepository::new());
    repo.upsert(&sample_game(GameStatus::Recompiling)).await.unwrap();
    let (tx, mut rx) = mpsc::channel(8);
    let mut writer = BuildProgressWriter::new(repo.clone(), broadcast::channel(8).0, GAME_ID.to_string(), None);
    for line in ["first", "second"] {
        tx.send(update(40, line)).await.unwrap();
        let ev = writer.next_event(&mut rx).await.unwrap();
        writer.record(ev).await;
    }

    // No more output, but the channel stays open
    let waited = tokio::time::timeout(Duration::from_millis(1500), writer.next_event(&mut rx)).await;
    assert!(waited.is_err());
    let game = repo.find_by_id(GAME_ID).await.unwrap().unwrap();
    assert!(has_line(&game, "second"));
    assert_eq!(game.progress, 40);
}

#[tokio::test]
async fn test_late_progress_write_keeps_newer_changes_and_does_not_restore_deleted_games() {
    let tmp = TempDir::new().unwrap();
    let pool = init_database(&tmp.path().join("test.db")).await.unwrap();
    let repo = Arc::new(GameRepositoryImpl::new(pool));
    repo.upsert(&sample_game(GameStatus::Recompiling)).await.unwrap();
    let new_writer =
        || BuildProgressWriter::new(repo.clone(), broadcast::channel(8).0, GAME_ID.to_string(), None);

    // A user edit and a status change arrive while a progress update waits to be written
    let mut writer = new_writer();
    writer.record(update(70, "late line")).await;
    let mut changed = repo.find_by_id(GAME_ID).await.unwrap().unwrap();
    changed.title = "Renamed".to_string();
    changed.status = GameStatus::Queued;
    changed.queue_position = Some(1);
    changed.progress_label = Some("Queued (#1)".to_string());
    changed.logs.push(JobLog::now("info", "queued again"));
    repo.upsert(&changed).await.unwrap();
    assert!(writer.finish().await.is_empty());

    let stored = repo.find_by_id(GAME_ID).await.unwrap().unwrap();
    assert_eq!(stored.title, "Renamed");
    assert_eq!(stored.status, GameStatus::Queued);
    assert_eq!(stored.queue_position, Some(1));
    assert_eq!(stored.progress, 0);
    assert_eq!(stored.progress_label.as_deref(), Some("Queued (#1)"));
    assert!(has_line(&stored, "queued again") && has_line(&stored, "late line"));

    let mut writer = new_writer();
    writer.record(update(80, "after deletion")).await;
    repo.delete(GAME_ID).await.unwrap();
    assert!(writer.finish().await.is_empty());
    assert!(repo.find_by_id(GAME_ID).await.unwrap().is_none());
}

#[tokio::test]
async fn test_final_status_and_logs_survive_a_busy_database() {
    let tmp = TempDir::new().unwrap();
    let repo = Arc::new(FakeGameRepository::new());
    repo.upsert(&sample_game(GameStatus::Uncompiled)).await.unwrap();
    repo.progress_busy.store(true, Ordering::SeqCst);
    repo.busy_final_saves.store(2, Ordering::SeqCst);
    let state = fake_state(&tmp, &repo, FakeBuildRunner::printing(20));

    state.scheduler.execute_build_job(GAME_ID.to_string()).await;

    let game = repo.find_by_id(GAME_ID).await.unwrap().unwrap();
    assert_eq!(game.status, GameStatus::Ready);
    for n in 1..=20 {
        assert!(has_line(&game, &format!("output line {}", n)));
    }
}

#[cfg(unix)]
#[tokio::test]
async fn test_build_commands_pass_low_disk_priority_and_cpu_affinity_wrappers() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = TempDir::new().unwrap();
    let ionice_log = tmp.path().join("ionice.log");
    let taskset_log = tmp.path().join("taskset.log");
    let fake_ionice = tmp.path().join("ionice");
    let fake_taskset = tmp.path().join("taskset");

    std::fs::write(
        &fake_ionice,
        format!(
            "#!/bin/sh\nprintf '%s %s %s\\n' \"$1\" \"$2\" \"$3\" > '{}'\nshift 3\nexec \"$@\"\n",
            ionice_log.display()
        ),
    )
    .unwrap();
    std::fs::write(
        &fake_taskset,
        format!(
            "#!/bin/sh\nprintf '%s %s\\n' \"$1\" \"$2\" > '{}'\nshift 2\nexec \"$@\"\n",
            taskset_log.display()
        ),
    )
    .unwrap();
    for script in [&fake_ionice, &fake_taskset] {
        std::fs::set_permissions(script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    let args = [
        "-c".to_string(),
        "echo \"$0\"".to_string(),
        "two words".to_string(),
    ];
    let out = wrap_cpu_limited_command_with(
        2,
        "sh",
        &args,
        Some(&fake_ionice),
        Some(&fake_taskset),
    )
    .output()
    .await
    .unwrap();
    assert!(out.status.success(), "{:?}", out);
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "two words");
    assert_eq!(std::fs::read_to_string(&ionice_log).unwrap().trim(), "-t -c 3");
    assert_eq!(std::fs::read_to_string(&taskset_log).unwrap().trim(), "-c 0-1");
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn test_build_commands_run_with_low_disk_priority() {
    assert!(
        std::path::Path::new("/usr/bin/ionice").exists(),
        "/usr/bin/ionice must be installed on Linux to verify idle I/O scheduling"
    );
    let args = ["-c".to_string(), "ionice; echo \"$0\"".to_string(), "two words".to_string()];
    let out = wrap_cpu_limited_command(1, "sh", &args).output().await.unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("idle"), "{}", text);
    assert!(text.contains("two words"), "{}", text);
}

#[tokio::test]
async fn test_scheduler_endpoints_return_503_on_busy_database_and_404_when_missing() {
    let tmp = TempDir::new().unwrap();
    let repo = Arc::new(FakeGameRepository::new());
    repo.upsert(&sample_game(GameStatus::Uncompiled)).await.unwrap();
    let state = fake_state(&tmp, &repo, FakeBuildRunner::succeeding());
    let app = build_router(state);
    let token = setup_admin(&app).await;

    let endpoints = [
        (format!("/api/v1/games/{}/search", GAME_ID), json!({})),
        (format!("/api/v1/games/{}/recompile", GAME_ID), json!({})),
    ];

    // Busy on read (`ActiveGames::require` -> `GameRepository::find_by_id`)
    repo.reads_busy.store(true, Ordering::SeqCst);
    for (uri, body) in &endpoints {
        let resp = request(&app, Method::POST, uri, Some(&token), body.clone()).await;
        assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE, "{}", uri);
        assert_eq!(resp.headers()["retry-after"], "5", "{}", uri);
        let json = json_body(resp).await;
        assert_eq!(json["code"], "database_busy", "{}", uri);
    }
    repo.reads_busy.store(false, Ordering::SeqCst);

    // Busy on write (`DiscoveryService::begin` / `RecompScheduler::push_entered` -> `update`)
    repo.updates_busy.store(true, Ordering::SeqCst);
    for (uri, body) in &endpoints {
        let resp = request(&app, Method::POST, uri, Some(&token), body.clone()).await;
        assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE, "{}", uri);
        assert_eq!(resp.headers()["retry-after"], "5", "{}", uri);
        let json = json_body(resp).await;
        assert_eq!(json["code"], "database_busy", "{}", uri);
    }
    repo.updates_busy.store(false, Ordering::SeqCst);

    // Missing game returns 404 game_not_found on both scheduler routes
    for uri in [
        "/api/v1/games/missing-game/search",
        "/api/v1/games/missing-game/recompile",
    ] {
        let resp = request(&app, Method::POST, uri, Some(&token), json!({})).await;
        assert_eq!(resp.status(), StatusCode::NOT_FOUND, "{}", uri);
        let json = json_body(resp).await;
        assert_eq!(json["code"], "game_not_found", "{}", uri);
    }
}

#[tokio::test]
async fn test_the_date_of_the_last_search_is_stored() {
    let tmp = TempDir::new().unwrap();
    let pool = init_database(&tmp.path().join("test.db")).await.unwrap();
    let repo = GameRepositoryImpl::new(pool);
    let mut game = sample_game(GameStatus::NoProjectFound);
    for last_search_at in [None, Some("2026-01-02T03:04:05+00:00".to_string())] {
        game.last_search_at = last_search_at.clone();
        repo.upsert(&game).await.unwrap();
        let stored = repo.find_by_id(GAME_ID).await.unwrap().unwrap();
        assert_eq!(stored.last_search_at, last_search_at);
    }
}
