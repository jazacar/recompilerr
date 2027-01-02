//! Complete log of each build: secrets, size, access and removal.

#[allow(dead_code)]
mod fakes;

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use axum::Router;
use chrono::Utc;
use http_body_util::BodyExt;
use recompilerr_server::api::router::build_router;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::model::app_settings::AppSettings;
use recompilerr_server::data::model::build_artifact::BuildArtifact;
use recompilerr_server::data::model::cloud_config::CloudConfig;
use recompilerr_server::data::model::cloud_provider_id::CloudProviderId;
use recompilerr_server::data::model::game::Game;
use recompilerr_server::data::model::storage_backend_mode::StorageBackendMode;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::data::repo::game_repository::GameRepository;
use recompilerr_server::data::repo::settings_repository::SettingsRepository;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::builder::build_log::{BuildLog, PARTS};
use recompilerr_server::engine::builder::build_log_store::BuildLogStore;
use recompilerr_server::engine::builder::build_runner::LocalSubprocessRunner;
use recompilerr_server::engine::cloud::cloud_path::format_cloud_uri;
use recompilerr_server::engine::cloud::cloud_storage_provider::CloudStorageProvider;
use recompilerr_server::engine::cloud::cloud_storage_registry::CloudStorageRegistry;
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use recompilerr_server::util::secret_redactor::SecretRedactor;
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::sync::Semaphore;
use tower::ServiceExt;

use crate::fakes::fake_ai_provider::FakeAiProvider;
use crate::fakes::fake_artifact_repository::FakeArtifactRepository;
use crate::fakes::fake_build_runner::FakeBuildRunner;
use crate::fakes::fake_cloud_provider::FakeCloudStorageProvider;
use crate::fakes::fake_game_repository::FakeGameRepository;
use crate::fakes::fake_settings_repository::FakeSettingsRepository;
use crate::fakes::fake_user_repository::FakeUserRepository;

const PASSWORD: &str = "SamplePassword123!";
const TOKEN: &str = "sample-token-for-tests";
const KEY: &str = "00112233445566778899aabbccddeeff";

#[test]
fn test_secrets_are_redacted() {
    let tmp = TempDir::new().unwrap();
    let console = tmp.path().join("switch");
    std::fs::create_dir_all(&console).unwrap();
    std::fs::write(console.join("prod.keys"), format!("master_00 = {}\nversion = 01\n", KEY)).unwrap();
    let mut redactor = SecretRedactor::new([Some(TOKEN), Some("  "), None, Some("abc")]);
    redactor.add_key_files(tmp.path());

    for secret in [
        format!("curl -H 'Authorization: Bearer {}'", TOKEN),
        format!("dump: {}", KEY.to_uppercase()),
        format!("dump: ffff{}0000", KEY),
        // Cut, or in several lines
        format!("row: {}", &KEY[16..]),
        format!("cut: {}", &KEY.to_uppercase()[4..28]),
        "titlekey (decrypted): 8899aabbccddeeff0011223344556677".to_string(),
    ] {
        let clean = redactor.redact(&secret);
        assert!(clean.contains("[REDACTED]"), "{}", clean);
        let clean = clean.to_lowercase();
        assert!(!clean.contains(TOKEN) && !clean.contains("8899aabb"), "{}", clean);
    }
    for normal in [
        "abc version 01 · compilación número 0100000000010000",
        "HEAD is now at 1234567890abcdef1234567890abcdef12345678 Fix the build",
    ] {
        assert_eq!(redactor.redact(normal), normal);
    }
}

/// Builds do not get an entry with the wrong length, but a tool that read the file elsewhere, or an
/// error of one, could print it.
#[test]
fn a_key_with_a_wrong_length_is_redacted_too() {
    let tmp = TempDir::new().unwrap();
    let console = tmp.path().join("switch");
    std::fs::create_dir_all(&console).unwrap();
    for odd in ["fedcba98765432100123456789abcdef0f", "fedcba98765432100123456789abcde"] {
        std::fs::write(console.join("prod.keys"), format!("master_kek_source_0e = {odd}\n")).unwrap();
        let mut redactor = SecretRedactor::default();
        redactor.add_key_files(tmp.path());
        for text in [format!("({odd}) must be 32 hex digits"), format!("cut: {}", &odd[..20])] {
            let clean = redactor.redact(&text);
            assert!(clean.contains("[REDACTED]") && !clean.contains("fedcba98"), "{clean}");
        }
    }
}

fn wait_for(what: &str, check: impl Fn() -> bool) {
    let started = Instant::now();
    while !check() {
        assert!(started.elapsed() < Duration::from_secs(10), "timeout waiting for: {}", what);
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn read_parts(dir: &Path) -> String {
    PARTS.iter().filter_map(|part| std::fs::read_to_string(dir.join(part)).ok()).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_a_long_log_keeps_its_start_and_its_end() {
    const PART: u64 = 1000;
    let tmp = TempDir::new().unwrap();
    let log = BuildLog::create(tmp.path(), SecretRedactor::default(), PART);
    for n in 0..1000 {
        log.write("info", &format!("line {}.", n)).await;
    }
    drop(log);
    wait_for("the last line", || read_parts(tmp.path()).contains("line 999."));
    let text = read_parts(tmp.path());
    assert!(text.contains(" line 0.\n"));
    assert_eq!(text.matches("output removed here").count(), 1);
    assert!(!text.contains("line 500."));
    assert!((text.len() as u64) < 3 * PART + 100, "{}", text.len());
    // At least one part before the last line
    for n in 975..1000 {
        assert!(text.contains(&format!("line {}.", n)), "line {}", n);
    }
}

fn build_created_at(time: &str) -> BuildArtifact {
    BuildArtifact {
        id: format!("art-{}", time),
        game_id: "game".to_string(),
        version: "v1.0.0".to_string(),
        commit_hash: "abc1234".to_string(),
        target_os: TargetOs::Linux,
        gpu_vendor: None,
        file_name: "linux.zip".to_string(),
        file_path: "/nonexistent/linux.zip".to_string(),
        size_bytes: 1,
        sha256: "00".to_string(),
        is_current: true,
        created_at: time.to_string(),
        encrypted: false,
        repo_name: None,
        repo_url: None,
    }
}

#[tokio::test]
async fn test_old_logs_are_removed() {
    let tmp = TempDir::new().unwrap();
    let store = BuildLogStore::new(tmp.path().to_path_buf());
    let ids = |store: &BuildLogStore| -> Vec<String> {
        store.list("game").into_iter().map(|log| log.id).collect()
    };
    for day in 1..=4 {
        std::fs::create_dir_all(tmp.path().join(format!("game/2026010{}T100000000Z", day))).unwrap();
    }
    std::fs::create_dir_all(tmp.path().join("game/other")).unwrap();

    // The build of day 2 is the oldest one: only the log of day 1 has no build left
    let builds = ["2026-01-04T10:30:00+00:00", "2026-01-02T10:30:00+00:00"].map(build_created_at);
    store.delete_older_than_builds("game", &[]);
    assert_eq!(ids(&store).len(), 4);
    store.delete_older_than_builds("game", &builds);
    assert_eq!(
        ids(&store),
        ["20260104T100000000Z", "20260103T100000000Z", "20260102T100000000Z"]
    );

    // Failed builds leave no build behind, so there is also a maximum
    for _ in 0..12 {
        store.create("game", SecretRedactor::default());
        tokio::time::sleep(Duration::from_millis(3)).await;
    }
    assert_eq!(ids(&store).len(), 10);
    assert!(!ids(&store).iter().any(|id| id.starts_with("202601")));

    assert!(store.files("game", "../game/20260104T100000000Z").is_empty());
    assert!(store.files("game", "..").is_empty());
}

async fn request(app: &Router, method: Method, uri: &str, token: &str, body: Value) -> (StatusCode, String) {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {}", token))
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

fn json_field(body: &str, field: &str) -> String {
    let body: Value = serde_json::from_str(body).unwrap();
    body[field].as_str().unwrap().to_string()
}

fn sample_game() -> Game {
    let now = Utc::now().to_rfc3339();
    serde_json::from_value(json!({
        "id": "game", "console_id": "switch", "title": "Sample Game", "initials": "SG",
        "title_id": "0100000000010000", "rom_size_bytes": 0, "status": "queued", "progress": 0,
        "phase_index": 0, "has_build": false, "latest_build_size_bytes": 0,
        "os_ready": { "windows": false, "linux": false, "steamdeck": false, "macos": false },
        "repo": {
            "name": "sample/project", "url": "", "commit_hash": "abc1234", "version": "v1.0.0"
        },
        "strategy": { "deps": "", "command": "make", "packaging": "" },
        "improvements": [], "builds": [], "logs": [], "created_at": now, "updated_at": now
    }))
    .unwrap()
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_the_full_log_of_a_build_is_only_for_administrators() {
    let tmp = TempDir::new().unwrap();
    let config = ServerConfig::for_temp_dir(tmp.path(), false).unwrap();
    let logs_dir = config.logs_dir().join("builds/game");
    let work_dir = config.work_dir.join("game");
    std::fs::create_dir_all(&work_dir).unwrap();
    let long_line = "x".repeat(2000);
    // The game keeps only its last lines, and the order between stdout and stderr is not fixed: the
    // error goes to stdout so that it is always one of them
    let script = format!(
        "echo 'token {}' >&2\necho 'cloud client-secret refresh-token zip-password'\nseq -f 'object %g.' 1 1500\necho {}\necho 'error: {} rejected'\nexit 1\n",
        TOKEN, long_line, TOKEN
    );
    std::fs::write(work_dir.join("build.sh"), script).unwrap();
    std::fs::write(work_dir.join("Makefile"), "all:\n\t@sh build.sh\n").unwrap();

    let game_repo = Arc::new(FakeGameRepository::new());
    let settings_repo = Arc::new(FakeSettingsRepository::default());
    let mut settings = settings_repo.get_settings().await.unwrap();
    settings.github_token_raw = Some(TOKEN.to_string());
    settings.cloud.client_secret_raw = Some("client-secret".to_string());
    settings.cloud.refresh_token_raw = Some("refresh-token".to_string());
    settings.cloud.zip_password_raw = Some("zip-password".to_string());
    settings_repo.save_settings(&settings).await.unwrap();
    let state = AppState::from_parts(
        Arc::new(config),
        Arc::new(FakeUserRepository::new()),
        Arc::clone(&game_repo) as Arc<dyn GameRepository>,
        Arc::new(FakeArtifactRepository::new()),
        settings_repo,
        Arc::new(ConsoleRegistry::new_default()),
        Arc::new(FakeAiProvider::found()),
        Arc::new(LocalSubprocessRunner),
    );
    game_repo.upsert(&sample_game()).await.unwrap();
    state.scheduler.execute_build_job("game".to_string()).await;

    let app = build_router(state);
    let credentials = json!({ "username": "admin", "password": PASSWORD });
    let (_, body) = request(&app, Method::POST, "/api/v1/auth/setup", "", credentials).await;
    let admin = json_field(&body, "token");
    let user = json!({ "username": "reader", "display_name": "Reader", "password": PASSWORD, "role": "USER" });
    request(&app, Method::POST, "/api/v1/users", &admin, user).await;
    let credentials = json!({ "username": "reader", "password": PASSWORD });
    let (_, body) = request(&app, Method::POST, "/api/v1/auth/login", "", credentials).await;
    let reader = json_field(&body, "token");

    const LOGS: &str = "/api/v1/games/game/build-logs";
    let (status, body) = request(&app, Method::GET, LOGS, &admin, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    let logs: Vec<Value> = serde_json::from_str(&body).unwrap();
    assert_eq!(logs.len(), 1);
    let log = format!("{}/{}", LOGS, logs[0]["id"].as_str().unwrap());
    for uri in [LOGS, log.as_str()] {
        assert_eq!(request(&app, Method::GET, uri, &reader, Value::Null).await.0, StatusCode::FORBIDDEN);
        assert_eq!(request(&app, Method::GET, uri, "", Value::Null).await.0, StatusCode::UNAUTHORIZED);
    }

    wait_for("the end of the log", || {
        read_parts(&logs_dir.join(logs[0]["id"].as_str().unwrap())).contains("End of the job: failed")
    });
    let (status, text) = request(&app, Method::GET, &log, &admin, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert!(text.contains("object 1.\n") && text.contains("object 1500.\n"), "nothing is missing");
    assert!(text.contains(&long_line), "lines are not cut");
    assert!(text.contains("[Scheduler] Starting build for "));
    assert!(text.contains("token [REDACTED]") && !text.contains(TOKEN));
    assert!(text.contains("cloud [REDACTED] [REDACTED] [REDACTED]"));

    // Neither in what the API returns
    let game = serde_json::to_string(&game_repo.find_by_id("game").await.unwrap().unwrap()).unwrap();
    assert!(game.contains("error: [REDACTED] rejected") && !game.contains(TOKEN));

    let missing = format!("{}/20200101T000000000Z", LOGS);
    assert_eq!(request(&app, Method::GET, &missing, &admin, Value::Null).await.0, StatusCode::NOT_FOUND);
    let unknown = "/api/v1/games/unknown/build-logs";
    assert_eq!(request(&app, Method::GET, unknown, &admin, Value::Null).await.0, StatusCode::NOT_FOUND);

    let (status, _) = request(&app, Method::DELETE, "/api/v1/games/game", &admin, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!logs_dir.exists());
}

#[tokio::test]
async fn test_a_game_deleted_during_its_build_leaves_no_log() {
    let tmp = TempDir::new().unwrap();
    let game_repo = Arc::new(FakeGameRepository::new());
    let drive = Arc::new(FakeCloudStorageProvider::new());
    let cloud = CloudConfig {
        storage_backend: StorageBackendMode::Cloud,
        connected: true,
        client_id: Some("client".to_string()),
        client_secret_raw: Some("client-secret".to_string()),
        refresh_token_raw: Some("refresh-token".to_string()),
        ..Default::default()
    };
    let state = AppState::from_parts_with_cloud(
        Arc::new(ServerConfig::for_temp_dir(tmp.path(), false).unwrap()),
        Arc::new(FakeUserRepository::new()),
        Arc::clone(&game_repo) as Arc<dyn GameRepository>,
        Arc::new(FakeArtifactRepository::new()),
        Arc::new(FakeSettingsRepository::new(AppSettings { cloud, ..Default::default() })),
        Arc::new(ConsoleRegistry::new_default()),
        Arc::new(CloudStorageRegistry::with_providers(vec![
            Arc::clone(&drive) as Arc<dyn CloudStorageProvider>
        ])),
        Arc::new(FakeAiProvider::found()),
        Arc::new(FakeBuildRunner::succeeding()),
    );
    let app = build_router(state.clone());
    let credentials = json!({ "username": "admin", "password": PASSWORD });
    let (_, body) = request(&app, Method::POST, "/api/v1/auth/setup", "", credentials).await;
    let admin = json_field(&body, "token");
    let mut game = sample_game();
    game.rom_path = Some(format_cloud_uri(CloudProviderId::GoogleDrive, "rom"));
    game_repo.upsert(&game).await.unwrap();

    // The job stops just before it downloads the ROM, when it has no log yet
    let gate = Arc::new(Semaphore::new(0));
    *game_repo.next_update_gate.lock().unwrap() = Some(Arc::clone(&gate));
    let scheduler = Arc::clone(&state.scheduler);
    let job = tokio::spawn(async move { scheduler.execute_build_job("game".to_string()).await });
    while game_repo.next_update_gate.lock().unwrap().is_some() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let (status, _) = request(&app, Method::DELETE, "/api/v1/games/game", &admin, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    // As if the download had started before
    drive.seed_file("rom", "rom.zip", "", b"rom".to_vec());
    gate.add_permits(1);
    job.await.unwrap();

    assert!(!state.config.logs_dir().join("builds/game").exists());
}
