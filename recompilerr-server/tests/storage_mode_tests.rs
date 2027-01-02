//! Local and cloud games never mix: what each storage mode shows and accepts, and when it can change.

#[allow(dead_code)]
mod fakes;

use std::io::{Cursor, Write};
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, BodyDataStream};
use axum::http::{Method, Request, StatusCode};
use axum::Router;
use chrono::Utc;
use futures::StreamExt;
use http_body_util::BodyExt;
use recompilerr_server::api::router::build_router;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::local::database::init_database;
use recompilerr_server::data::model::app_settings::AppSettings;
use recompilerr_server::data::model::build_artifact::BuildArtifact;
use recompilerr_server::data::model::cloud_config::CloudConfig;
use recompilerr_server::data::model::cloud_provider_id::CloudProviderId;
use recompilerr_server::data::model::game::Game;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::model::sse_event::SseEvent;
use recompilerr_server::data::model::storage_backend_mode::StorageBackendMode;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::data::model::upload_session::UPLOAD_IDLE_LIMIT;
use recompilerr_server::data::repo::artifact_repository_impl::ArtifactRepositoryImpl;
use recompilerr_server::data::repo::game_repository_impl::GameRepositoryImpl;
use recompilerr_server::data::repo::settings_repository_impl::SettingsRepositoryImpl;
use recompilerr_server::data::repo::user_repository_impl::UserRepositoryImpl;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::cloud::cloud_storage_provider::CloudStorageProvider;
use recompilerr_server::engine::cloud::cloud_storage_registry::CloudStorageRegistry;
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use recompilerr_server::engine::storage::cloud_folder::CloudFolder;
use recompilerr_server::engine::storage::storage_scope::StorageScope;
use serde_json::{json, Value};
use sqlx::SqlitePool;
use tempfile::TempDir;
use tokio::sync::Semaphore;
use tokio_stream::wrappers::UnboundedReceiverStream;
use tower::ServiceExt;
use uuid::Uuid;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

use fakes::fake_ai_provider::FakeAiProvider;
use fakes::fake_build_runner::FakeBuildRunner;
use fakes::fake_cloud_provider::FakeCloudStorageProvider;
use fakes::sample_game::sample_game;

const PASSWORD: &str = "SamplePassword123!";
const LOCAL: &str = "local-game";
const CLOUD: &str = "cloud-game";

struct Lab {
    tmp: TempDir,
    pool: SqlitePool,
    state: AppState,
    app: Router,
    drive: Arc<FakeCloudStorageProvider>,
    /// Each build waits for one permit.
    builds: Arc<Semaphore>,
    /// Each search waits for one permit.
    searches: Arc<Semaphore>,
    admin: String,
    user: String,
}

impl Lab {
    /// With a connected cloud provider and a game with one build in each mode.
    async fn new(mode: StorageBackendMode) -> Self {
        let tmp = TempDir::new().unwrap();
        let config = Arc::new(ServerConfig::for_temp_dir(tmp.path(), false).unwrap());
        let pool = init_database(&config.db_path()).await.unwrap();
        let drive = Arc::new(FakeCloudStorageProvider::new());
        let builds = Arc::new(Semaphore::new(0));
        let searches = Arc::new(Semaphore::new(0));
        let state = AppState::from_parts_with_cloud(
            config,
            Arc::new(UserRepositoryImpl::new(pool.clone())),
            Arc::new(GameRepositoryImpl::new(pool.clone())),
            Arc::new(ArtifactRepositoryImpl::new(pool.clone())),
            Arc::new(SettingsRepositoryImpl::new(pool.clone())),
            Arc::new(ConsoleRegistry::new_default()),
            Arc::new(CloudStorageRegistry::with_providers(vec![
                Arc::clone(&drive) as Arc<dyn CloudStorageProvider>
            ])),
            Arc::new(FakeAiProvider::found_when_released(Arc::clone(&searches))),
            Arc::new(FakeBuildRunner::succeeding_when_released(Arc::clone(&builds))),
        );
        let cloud = CloudConfig {
            storage_backend: mode,
            connected: true,
            account_email: Some("admin@example.com".to_string()),
            client_id: Some("fake-client-id".to_string()),
            client_secret_raw: Some("fake-secret".to_string()),
            refresh_token_raw: Some("fake-refresh".to_string()),
            zip_password_raw: Some("SampleZip99!".to_string()),
            ..Default::default()
        };
        let settings = AppSettings { cloud, ..Default::default() };
        state.settings_repo.save_settings(&settings).await.unwrap();

        let app = build_router(state.clone());
        let mut lab = Self {
            tmp,
            pool,
            state,
            app,
            drive,
            builds,
            searches,
            admin: String::new(),
            user: String::new(),
        };
        lab.sign_in().await;

        let rom = lab.tmp.path().join("rom.zip");
        std::fs::write(&rom, sample_zip()).unwrap();
        let build = lab.tmp.path().join("build.zip");
        std::fs::write(&build, b"local build").unwrap();
        lab.add_game(LOCAL, rom.to_str().unwrap(), build.to_str().unwrap()).await;
        lab.drive.seed_file("rom", "rom.zip", "roms", sample_zip());
        lab.drive.seed_file("build", "build.zip", "builds", b"cloud build".to_vec());
        lab.add_game(CLOUD, "cloud://google_drive/rom", "cloud://google_drive/build").await;
        lab
    }

    async fn sign_in(&mut self) {
        let admin = json!({ "username": "admin", "password": PASSWORD });
        let (_, body) = self.send(Method::POST, "/api/v1/auth/setup", admin).await;
        self.admin = body["token"].as_str().unwrap().to_string();
        let user = json!({
            "username": "player", "display_name": "Player", "password": PASSWORD, "role": "USER",
        });
        let (status, body) = self.send(Method::POST, "/api/v1/users", user).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        let login = json!({ "username": "player", "password": PASSWORD });
        let (_, body) = self.send(Method::POST, "/api/v1/auth/login", login).await;
        self.user = body["token"].as_str().unwrap().to_string();
    }

    async fn add_game(&self, id: &str, rom_path: &str, build_path: &str) {
        let now = Utc::now().to_rfc3339();
        let mut game = sample_game(id);
        game.rom_path = Some(rom_path.to_string());
        game.status = GameStatus::Ready;
        game.has_build = true;
        self.state.game_repo.upsert(&game).await.unwrap();
        let artifact = BuildArtifact {
            id: format!("art-{id}"),
            game_id: id.to_string(),
            version: "v1".to_string(),
            commit_hash: "abc1234".to_string(),
            target_os: TargetOs::Windows,
            gpu_vendor: None,
            file_name: "build.zip".to_string(),
            file_path: build_path.to_string(),
            size_bytes: 11,
            sha256: "00".to_string(),
            is_current: true,
            created_at: now,
            encrypted: false,
            repo_name: None,
            repo_url: None,
        };
        self.state.artifact_repo.insert_raw(&artifact).await.unwrap();
    }

    async fn raw(&self, token: &str, method: Method, uri: &str, body: Vec<u8>) -> (StatusCode, Vec<u8>) {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .body(Body::from(body))
            .unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, bytes.to_vec())
    }

    async fn send_as(&self, token: &str, method: Method, uri: &str, body: Value) -> (StatusCode, Value) {
        let bytes = if body.is_null() { vec![] } else { body.to_string().into_bytes() };
        let (status, bytes) = self.raw(token, method, uri, bytes).await;
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn send(&self, method: Method, uri: &str, body: Value) -> (StatusCode, Value) {
        self.send_as(&self.admin, method, uri, body).await
    }

    async fn get(&self, uri: &str) -> Value {
        let (status, body) = self.send(Method::GET, uri, Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
        body
    }

    async fn switch_to(&self, mode: &str) -> (StatusCode, Value) {
        let body = json!({ "cloud_storage_backend": mode });
        self.send(Method::PUT, "/api/v1/settings", body).await
    }

    async fn listed_games(&self) -> Vec<String> {
        let games = self.get("/api/v1/games").await;
        let games = games.as_array().unwrap();
        games.iter().map(|g| g["id"].as_str().unwrap().to_string()).collect()
    }

    async fn stored(&self, id: &str) -> Game {
        self.state.game_repo.find_by_id(id).await.unwrap().unwrap()
    }

    async fn wait_for_status(&self, id: &str, status: GameStatus) {
        for _ in 0..500 {
            if self.stored(id).await.status == status {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{id} is {:?}, not {status:?}", self.stored(id).await.status);
    }

    async fn wait_until_idle(&self) {
        for _ in 0..500 {
            if self.state.scheduler.pending_jobs().await == 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the jobs did not end");
    }

    /// Sends the whole ROM, without completing the upload.
    async fn start_upload(&self, name: &str) -> String {
        let rom = sample_zip();
        let body = json!({
            "file_name": "sample.zip", "total_bytes": rom.len(), "console_id": "switch",
            "game_name": name, "auto_recompile": false,
        });
        let (status, session) = self.send(Method::POST, "/api/v1/uploads", body).await;
        assert_eq!(status, StatusCode::CREATED, "{session}");
        let uri = format!("/api/v1/uploads/{}", session["id"].as_str().unwrap());
        let (status, _) = self.raw(&self.admin, Method::PATCH, &uri, rom).await;
        assert_eq!(status, StatusCode::OK);
        uri
    }

    async fn events(&self, token: &str) -> BodyDataStream {
        let request = Request::get(format!("/api/v1/events?token={token}"))
            .body(Body::empty())
            .unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        response.into_body().into_data_stream()
    }
}

/// Type and data of the next event.
async fn next_event(events: &mut BodyDataStream) -> (String, Value) {
    let chunk = tokio::time::timeout(Duration::from_secs(5), events.next()).await;
    let text = String::from_utf8(chunk.unwrap().unwrap().unwrap().to_vec()).unwrap();
    let field = |name: &str| text.lines().find_map(|l| l.strip_prefix(name)).unwrap().trim();
    (field("event:").to_string(), serde_json::from_str(field("data:")).unwrap())
}

fn sample_zip() -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("0100000000010000/exefs/main.nso", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"synthetic test data").unwrap();
    zip.finish().unwrap().into_inner()
}

#[test]
fn test_storage_scope_of_a_game() {
    let scope_of = |rom_path: Option<&str>| {
        let mut game = sample_game("game");
        game.rom_path = rom_path.map(String::from);
        StorageScope::of(&game)
    };
    assert_eq!(scope_of(None), StorageScope::Local);
    assert_eq!(scope_of(Some("/roms/switch/rom.zip")), StorageScope::Local);
    let drive = StorageScope::Cloud(CloudProviderId::GoogleDrive);
    assert_eq!(scope_of(Some("cloud://google_drive/id")), drive);
    let dropbox = scope_of(Some("cloud://dropbox/id"));
    assert_eq!(dropbox, StorageScope::Cloud(CloudProviderId::Dropbox));
    assert_ne!(dropbox, drive);
    let id = Uuid::new_v4();
    let webdav = scope_of(Some(&format!("cloud://webdav/{id}/roms/rom.zip")));
    assert_eq!(webdav, StorageScope::Webdav(id));
    assert_eq!(webdav.cloud_provider(), Some(CloudProviderId::Webdav));
    // It belongs to no storage, so no mode shows it
    let unreadable = scope_of(Some("cloud://webdav/rom.zip"));
    assert_eq!(unreadable, StorageScope::Cloud(CloudProviderId::Webdav));

    let mut cloud = CloudConfig { connected: true, ..Default::default() };
    assert_eq!(StorageScope::active(&cloud), StorageScope::Local);
    cloud.storage_backend = StorageBackendMode::Cloud;
    assert_eq!(StorageScope::active(&cloud), drive);
    cloud.active_provider = CloudProviderId::Dropbox;
    assert_eq!(StorageScope::active(&cloud), dropbox);
}

#[tokio::test]
async fn test_each_mode_shows_and_accepts_only_its_games() {
    use StorageBackendMode::{Cloud, Local};
    for (mode, shown, hidden) in [(Local, LOCAL, CLOUD), (Cloud, CLOUD, LOCAL)] {
        let lab = Lab::new(mode).await;
        // An installation opens in the mode that it had
        lab.state.scheduler.recover_interrupted_jobs().await.unwrap();
        for id in [LOCAL, CLOUD] {
            let cover = lab.tmp.path().join(format!("{id}.jpg"));
            std::fs::write(&cover, b"cover").unwrap();
            lab.state
                .game_repo
                .update(id, &mut |g| {
                    g.cover_path = Some(cover.to_string_lossy().to_string());
                    true
                })
                .await
                .unwrap();
        }

        assert_eq!(lab.listed_games().await, [shown]);
        assert_eq!(lab.get("/api/v1/games?q=game&status=ready").await.as_array().unwrap().len(), 1);
        let consoles = lab.get("/api/v1/consoles").await;
        assert_eq!(consoles[0]["game_count"], 1);

        let before = serde_json::to_value(lab.stored(hidden).await).unwrap();
        let game = |id: &str, path: &str| format!("/api/v1/games/{id}{path}");
        for (method, path, body) in [
            (Method::GET, "", Value::Null),
            (Method::GET, "/cover", Value::Null),
            (Method::GET, "/download", Value::Null),
            (Method::GET, "/build-logs", Value::Null),
            (Method::PATCH, "", json!({ "title": "Other" })),
        ] {
            let (status, _) = lab.send(method.clone(), &game(shown, path), body.clone()).await;
            assert_eq!(status, StatusCode::OK, "{method} {path} in {mode:?}");
            let (status, _) = lab.send(method.clone(), &game(hidden, path), body).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{method} {path} in {mode:?}");
        }
        let artifact = format!("/download?artifact_id=art-{hidden}");
        for (method, path, body) in [
            (Method::GET, artifact.as_str(), Value::Null),
            (Method::GET, "/build-logs/log-1", Value::Null),
            (Method::POST, "/cover", Value::Null),
            (Method::POST, "/cover/fetch", Value::Null),
            (Method::POST, "/search", Value::Null),
            (Method::POST, "/recompile", Value::Null),
            (Method::POST, "/recompile", json!({ "only_missing": true })),
            (Method::POST, "/recompile", json!({ "targets": ["windows"] })),
            (Method::POST, "/cancel", Value::Null),
            (Method::DELETE, "", Value::Null),
        ] {
            let (status, _) = lab.send(method.clone(), &game(hidden, path), body).await;
            let expected = if path == "/cover" { StatusCode::BAD_REQUEST } else { StatusCode::NOT_FOUND };
            assert_eq!(status, expected, "{method} {path} in {mode:?}");
        }
        assert_eq!(serde_json::to_value(lab.stored(hidden).await).unwrap(), before);
        assert!(lab.state.game_repo.list_jobs().await.unwrap().is_empty());
        assert_eq!(lab.drive.files.lock().unwrap().len(), 2);
    }
}

#[tokio::test]
async fn test_a_cover_is_not_uploaded_to_a_hidden_game() {
    let lab = Lab::new(StorageBackendMode::Local).await;
    for (id, expected) in [(LOCAL, StatusCode::OK), (CLOUD, StatusCode::NOT_FOUND)] {
        let body = "--b\r\nContent-Disposition: form-data; name=\"cover\"; filename=\"c.png\"\r\n\
             Content-Type: image/png\r\n\r\npng\r\n--b--\r\n";
        let request = Request::post(format!("/api/v1/games/{id}/cover"))
            .header("authorization", format!("Bearer {}", lab.admin))
            .header("content-type", "multipart/form-data; boundary=b")
            .body(Body::from(body))
            .unwrap();
        assert_eq!(lab.app.clone().oneshot(request).await.unwrap().status(), expected);
    }
    assert!(lab.stored(CLOUD).await.cover_path.is_none());
}

#[tokio::test]
async fn test_a_cover_that_arrives_after_a_switch_is_not_saved() {
    let lab = Lab::new(StorageBackendMode::Local).await;
    let (parts, body) = tokio::sync::mpsc::unbounded_channel::<Result<Vec<u8>, std::io::Error>>();
    let request = Request::post(format!("/api/v1/games/{LOCAL}/cover"))
        .header("authorization", format!("Bearer {}", lab.admin))
        .header("content-type", "multipart/form-data; boundary=b")
        .body(Body::from_stream(UnboundedReceiverStream::new(body)))
        .unwrap();
    let uploading = tokio::spawn(lab.app.clone().oneshot(request));
    let head = "--b\r\nContent-Disposition: form-data; name=\"cover\"; filename=\"c.png\"\r\n\
         Content-Type: image/png\r\n\r\npng";
    parts.send(Ok(head.into())).unwrap();
    // The server is reading the body once it has taken the first part
    tokio::time::sleep(Duration::from_millis(50)).await;

    // A slow client does not block the switch
    let (status, body) = lab.switch_to("cloud").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    parts.send(Ok(b"\r\n--b--\r\n".to_vec())).unwrap();
    drop(parts);
    assert_eq!(uploading.await.unwrap().unwrap().status(), StatusCode::NOT_FOUND);

    // The same for a cover that was being downloaded in the background
    let cover = (b"png".to_vec(), "png", "test");
    let fetcher = &lab.state.cover_fetcher;
    assert!(fetcher.save_fetched_cover(LOCAL, cover.clone(), true).await.is_err());
    assert!(lab.stored(LOCAL).await.cover_path.is_none());
    assert!(fetcher.save_fetched_cover(CLOUD, cover, true).await.is_ok());
}

#[tokio::test]
async fn test_mode_cannot_change_while_a_game_is_deleted() {
    let lab = Lab::new(StorageBackendMode::Cloud).await;
    lab.drive.deletes.forget_permits(Semaphore::MAX_PERMITS);
    let uri = format!("/api/v1/games/{CLOUD}");
    let switch_and_release = async {
        // The build is no longer in the database, and its file is about to be deleted
        while !lab.state.artifact_repo.list_by_game(CLOUD).await.unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let (status, body) = lab.switch_to("local").await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        let (status, body) = lab.send(Method::POST, "/api/v1/cloud/disconnect", Value::Null).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        lab.drive.deletes.add_permits(2);
    };
    let ((status, body), ()) =
        tokio::join!(lab.send(Method::DELETE, &uri, Value::Null), switch_and_release);
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(lab.drive.files.lock().unwrap().is_empty());
    assert!(lab.state.game_repo.find_by_id(CLOUD).await.unwrap().is_none());
    assert_eq!(lab.switch_to("local").await.0, StatusCode::OK);
    assert_eq!(lab.listed_games().await, [LOCAL]);
}

#[tokio::test]
async fn test_switching_changes_nothing_of_the_other_mode() {
    let lab = Lab::new(StorageBackendMode::Local).await;
    let snapshot = || async {
        let games = [lab.stored(LOCAL).await, lab.stored(CLOUD).await];
        serde_json::to_value(games).unwrap()
    };
    let before = snapshot().await;

    let (status, settings) = lab.switch_to("cloud").await;
    assert_eq!(status, StatusCode::OK, "{settings}");
    assert_eq!(settings["cloud"]["storage_backend"], "cloud");
    assert_eq!(lab.listed_games().await, [CLOUD]);
    assert_eq!(lab.switch_to("local").await.0, StatusCode::OK);
    assert_eq!(lab.listed_games().await, [LOCAL]);

    // Disconnecting the provider is one more way to go to local mode
    assert_eq!(lab.switch_to("cloud").await.0, StatusCode::OK);
    let (status, _) = lab.send(Method::POST, "/api/v1/cloud/disconnect", Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(lab.listed_games().await, [LOCAL]);

    assert_eq!(snapshot().await, before);
    assert_eq!(lab.drive.files.lock().unwrap().len(), 2);
    assert!(lab.tmp.path().join("rom.zip").exists());
    assert!(lab.tmp.path().join("build.zip").exists());
}

#[tokio::test]
async fn test_cloud_mode_needs_a_provider_and_a_zip_password() {
    let lab = Lab::new(StorageBackendMode::Local).await;
    lab.send(Method::PUT, "/api/v1/settings", json!({ "cloud_zip_password": "" })).await;
    let (status, body) = lab.switch_to("cloud").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["error"].as_str().unwrap().contains("ZIP password"), "{body}");
    lab.send(Method::POST, "/api/v1/cloud/disconnect", Value::Null).await;
    let (status, body) = lab.switch_to("cloud").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["error"].as_str().unwrap().contains("Connect a cloud provider"), "{body}");
    // In one request with the password, nothing of it is saved
    let both = json!({ "cloud_storage_backend": "cloud", "cloud_zip_password": "Sample99!" });
    let (status, _) = lab.send(Method::PUT, "/api/v1/settings", both).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let settings = lab.get("/api/v1/settings").await;
    assert_eq!(settings["cloud"]["zip_password_set"], false);
    assert_eq!(settings["cloud"]["storage_backend"], "local");
}

#[tokio::test]
async fn test_mode_cannot_change_while_a_build_is_queued_or_running() {
    let lab = Lab::new(StorageBackendMode::Cloud).await;
    let recompile = format!("/api/v1/games/{CLOUD}/recompile");
    let assert_blocked = || async {
        let (status, body) = lab.switch_to("local").await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert!(body["error"].as_str().unwrap().contains("builds are queued or running"));
        let (status, _) = lab.send(Method::POST, "/api/v1/cloud/disconnect", Value::Null).await;
        assert_eq!(status, StatusCode::CONFLICT);
        let cloud = lab.get("/api/v1/settings").await["cloud"].clone();
        assert_eq!(cloud["storage_backend"], "cloud");
        assert_eq!(cloud["connected"], true);
    };

    // The worker has not started yet
    assert_eq!(lab.send(Method::POST, &recompile, Value::Null).await.0, StatusCode::OK);
    assert_eq!(lab.get("/api/v1/server/status").await["queue_count"], 1);
    assert_blocked().await;
    // Other settings can change, also together with the mode that is already active
    let same_mode = json!({ "cloud_storage_backend": "cloud", "retention": "last3" });
    let (status, _) = lab.send(Method::PUT, "/api/v1/settings", same_mode).await;
    assert_eq!(status, StatusCode::OK);

    lab.searches.add_permits(1);
    lab.state.scheduler.start_background_loops();
    lab.wait_for_status(CLOUD, GameStatus::Recompiling).await;
    assert_blocked().await;

    lab.builds.add_permits(1);
    lab.wait_until_idle().await;
    assert_eq!(lab.stored(CLOUD).await.status, GameStatus::Ready);
    let builds = lab.state.artifact_repo.list_by_game(CLOUD).await.unwrap();
    assert_eq!(builds.len(), 2);
    assert!(builds.iter().all(|b| b.file_path.starts_with("cloud://google_drive/")));
    assert_eq!(lab.switch_to("local").await.0, StatusCode::OK);
}

#[tokio::test]
async fn test_mode_cannot_change_during_a_search() {
    let lab = Lab::new(StorageBackendMode::Local).await;
    let search = format!("/api/v1/games/{LOCAL}/search");
    assert_eq!(lab.send(Method::POST, &search, Value::Null).await.0, StatusCode::OK);
    let (status, body) = lab.switch_to("cloud").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body["error"].as_str().unwrap().contains("project search"), "{body}");
    lab.searches.add_permits(1);
    lab.wait_for_status(LOCAL, GameStatus::Ready).await;
    for _ in 0..100 {
        if lab.switch_to("cloud").await.0 == StatusCode::OK {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the mode is still blocked after the search");
}

/// Whoever is first wins: a job never ends in the queue of a mode that is not its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_a_job_and_a_switch_at_the_same_time() {
    let lab = Lab::new(StorageBackendMode::Local).await;
    let recompile = format!("/api/v1/games/{LOCAL}/recompile");
    let (mut queued, mut switched) = (0, 0);
    for round in 0..40 {
        let job = async {
            tokio::time::sleep(Duration::from_micros(round % 8 * 300)).await;
            lab.send(Method::POST, &recompile, Value::Null).await.0
        };
        let (job, (switch, _)) = tokio::join!(job, lab.switch_to("cloud"));
        match (job, switch) {
            (StatusCode::OK, StatusCode::CONFLICT) => queued += 1,
            (StatusCode::NOT_FOUND, StatusCode::OK) => switched += 1,
            other => panic!("round {round}: {other:?}"),
        }
        let pending = lab.state.scheduler.pending_jobs().await;
        assert_eq!(pending, usize::from(job == StatusCode::OK));
        if job == StatusCode::OK {
            let cancel = format!("/api/v1/games/{LOCAL}/cancel");
            assert_eq!(lab.send(Method::POST, &cancel, Value::Null).await.0, StatusCode::OK);
        } else {
            assert_eq!(lab.switch_to("local").await.0, StatusCode::OK);
        }
    }
    println!("{queued} rounds won by the job, {switched} by the switch");
}

#[tokio::test]
async fn test_an_upload_ends_in_the_mode_that_accepted_it() {
    let lab = Lab::new(StorageBackendMode::Local).await;
    let upload = lab.start_upload("Uploaded Game").await;
    let (status, body) = lab.switch_to("cloud").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body["error"].as_str().unwrap().contains("being uploaded"), "{body}");

    // Its client went away, so it does not block the change any more
    for session in lab.state.upload_sessions.write().await.values_mut() {
        session.last_activity -= UPLOAD_IDLE_LIMIT;
    }
    assert_eq!(lab.switch_to("cloud").await.0, StatusCode::OK);
    let complete = format!("{upload}/complete");
    let (status, body) = lab.send(Method::POST, &complete, Value::Null).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(lab.drive.files.lock().unwrap().len(), 2);
    assert_eq!(lab.listed_games().await, [CLOUD]);

    // Nothing was lost: it can still end where it started
    assert_eq!(lab.switch_to("local").await.0, StatusCode::OK);
    let (status, body) = lab.send(Method::POST, &complete, Value::Null).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let game = lab.stored("uploaded-game").await;
    assert_eq!(StorageScope::of(&game), StorageScope::Local);
    assert!(std::path::Path::new(game.rom_path.as_deref().unwrap()).exists());
}

#[tokio::test]
async fn test_cloud_mode_stores_uploads_and_imports_only_in_the_cloud() {
    let lab = Lab::new(StorageBackendMode::Cloud).await;
    let import = json!({ "file_id": "rom", "file_name": "rom.zip", "console_id": "switch",
        "game_name": "Imported Game" });
    let (status, body) = lab.send(Method::POST, "/api/v1/cloud/import-rom", import.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    // A provider that fails does not leave the ROM in local storage, and the upload can go on
    let upload = lab.start_upload("Uploaded Game").await;
    let complete = format!("{upload}/complete");
    lab.drive.fail_uploads(true);
    let (status, _) = lab.send(Method::POST, &complete, Value::Null).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    lab.drive.fail_uploads(false);
    let (status, body) = lab.send(Method::POST, &complete, Value::Null).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    let drive = StorageScope::Cloud(CloudProviderId::GoogleDrive);
    for id in ["imported-game", "uploaded-game"] {
        assert_eq!(StorageScope::of(&lab.stored(id).await), drive);
    }
    let files_in = |dir: &std::path::Path| std::fs::read_dir(dir).map_or(0, |files| files.count());
    assert_eq!(files_in(&lab.state.config.roms_dir), 0);
    assert_eq!(files_in(&lab.state.config.uploads_dir()), 0);

    let export = |id: &str| format!("/api/v1/games/{id}/export-cloud");
    let (status, body) = lab.send(Method::POST, &export(CLOUD), Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = lab.send(Method::POST, &export(LOCAL), Value::Null).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Nothing of the cloud works in local mode
    assert_eq!(lab.switch_to("local").await.0, StatusCode::OK);
    let files = lab.drive.files.lock().unwrap().len();
    for (method, uri, body) in [
        (Method::POST, "/api/v1/cloud/import-rom", import),
        (Method::GET, "/api/v1/cloud/files", Value::Null),
        (Method::POST, export(LOCAL).as_str(), Value::Null),
    ] {
        let (status, body) = lab.send(method, uri, body).await;
        assert_eq!(status, StatusCode::CONFLICT, "{uri}: {body}");
    }
    assert_eq!(lab.drive.files.lock().unwrap().len(), files);
}

#[tokio::test]
async fn test_events_follow_the_storage_mode() {
    let lab = Lab::new(StorageBackendMode::Local).await;
    let mut events = lab.events(&lab.admin).await;
    let (name, status) = next_event(&mut events).await;
    assert_eq!(name, "server_status");
    assert_eq!(status["storage_backend"], "local");
    assert_eq!(status["active_cloud_provider"], Value::Null);
    assert_eq!(status["cloud_connected"], true);

    let send_both = || async {
        for id in [LOCAL, CLOUD] {
            let game = Box::new(lab.stored(id).await);
            lab.state.sse_tx.send(SseEvent::GameUpdated(game.clone())).unwrap();
            lab.state.sse_tx.send(SseEvent::GameDeleted(game)).unwrap();
        }
    };
    send_both().await;
    for expected in ["game_updated", "game_deleted"] {
        let (name, game) = next_event(&mut events).await;
        assert_eq!((name.as_str(), &game["id"]), (expected, &json!(LOCAL)));
    }

    assert_eq!(lab.switch_to("cloud").await.0, StatusCode::OK);
    let (name, status) = next_event(&mut events).await;
    assert_eq!(name, "server_status", "the event of the hidden game was sent: {status}");
    assert_eq!(status["storage_backend"], "cloud");
    assert_eq!(status["active_cloud_provider"], "google_drive");
    send_both().await;
    let (name, game) = next_event(&mut events).await;
    assert_eq!((name.as_str(), &game["id"]), ("game_updated", &json!(CLOUD)));
}

#[tokio::test]
async fn test_regular_users_see_the_mode_but_not_the_folders_or_the_account() {
    let lab = Lab::new(StorageBackendMode::Cloud).await;
    let get = |token: String, uri: &'static str| {
        let lab = &lab;
        async move { lab.send_as(&token, Method::GET, uri, Value::Null).await.1 }
    };
    let as_admin = get(lab.admin.clone(), "/api/v1/server/status").await;
    assert_ne!(as_admin["storage"]["roms_dir"], "");
    let (_, event) = next_event(&mut lab.events(&lab.user).await).await;
    for status in [get(lab.user.clone(), "/api/v1/server/status").await, event] {
        assert_eq!(status["storage_backend"], "cloud");
        assert_eq!(status["cloud_connected"], true);
        for dir in ["data_dir", "roms_dir", "builds_dir", "work_dir"] {
            assert_eq!(status["storage"][dir], "", "{dir}");
        }
    }
    let uri = "/api/v1/cloud/providers";
    let email = "admin@example.com";
    assert!(get(lab.admin.clone(), uri).await.to_string().contains(email));
    let for_user = get(lab.user.clone(), uri).await;
    assert_eq!(for_user["storage_backend"], "cloud");
    assert!(!for_user.to_string().contains(email));
}

/// Versions before the isolation could leave jobs of both modes in the queue.
#[tokio::test]
async fn test_jobs_of_the_other_mode_wait_for_it_after_a_restart() {
    let lab = Lab::new(StorageBackendMode::Local).await;
    for id in [LOCAL, CLOUD] {
        let queued = &mut |game: &mut Game| {
            game.status = GameStatus::Queued;
            true
        };
        lab.state.game_repo.update(id, queued).await.unwrap();
        lab.state.game_repo.save_job(id, true, None, None, None).await.unwrap();
    }
    let hidden = serde_json::to_value(lab.stored(CLOUD).await).unwrap();
    lab.state.scheduler.recover_interrupted_jobs().await.unwrap();
    assert_eq!(lab.state.scheduler.queue_len().await, 1);
    assert_eq!(lab.get("/api/v1/server/status").await["queue_count"], 1);
    assert_eq!(serde_json::to_value(lab.stored(CLOUD).await).unwrap(), hidden);
    assert_eq!(lab.state.game_repo.list_jobs().await.unwrap().len(), 2);

    lab.searches.add_permits(2);
    lab.builds.add_permits(2);
    lab.state.scheduler.start_background_loops();
    lab.wait_until_idle().await;
    assert_eq!(lab.stored(LOCAL).await.status, GameStatus::Ready);
    assert_eq!(lab.stored(CLOUD).await.status, GameStatus::Queued);

    // Now it is its turn
    assert_eq!(lab.switch_to("cloud").await.0, StatusCode::OK);
    lab.wait_for_status(CLOUD, GameStatus::Ready).await;
    lab.wait_until_idle().await;
    assert!(lab.state.game_repo.list_jobs().await.unwrap().is_empty());
    let builds = lab.state.artifact_repo.list_by_game(CLOUD).await.unwrap();
    assert!(builds.iter().all(|b| b.file_path.starts_with("cloud://")));
}

#[tokio::test]
async fn test_periodic_check_skips_the_other_mode() {
    let lab = Lab::new(StorageBackendMode::Cloud).await;
    for id in [LOCAL, CLOUD] {
        let never_searched = &mut |game: &mut Game| {
            game.status = GameStatus::NoProjectFound;
            game.has_build = false;
            true
        };
        lab.state.game_repo.update(id, never_searched).await.unwrap();
    }
    lab.searches.add_permits(2);
    lab.state.scheduler.run_periodic_check(7).await;
    assert!(lab.stored(CLOUD).await.last_search_at.is_some());
    assert!(lab.stored(LOCAL).await.last_search_at.is_none());
    assert_eq!(lab.searches.available_permits(), 1);
}

/// A long operation remembers a folder with the settings that it read at its start.
#[tokio::test]
async fn test_a_late_save_does_not_bring_back_old_settings() {
    let lab = Lab::new(StorageBackendMode::Cloud).await;
    let old = lab.state.settings_repo.get_settings().await.unwrap();
    let creds = lab.state.cloud_registry.credentials_for(&old.cloud).unwrap();
    assert_eq!(lab.switch_to("local").await.0, StatusCode::OK);
    let id = CloudFolder::Roms
        .ensure(lab.drive.as_ref(), &creds, &old.cloud, lab.state.settings_repo.as_ref())
        .await
        .unwrap();
    let settings = lab.state.settings_repo.get_settings().await.unwrap();
    assert_eq!(settings.cloud.storage_backend, StorageBackendMode::Local);
    assert_eq!(settings.cloud.roms_folder_id, Some(id));
}

/// Settings as version 0.0.x stored them.
#[tokio::test]
async fn test_an_existing_installation_keeps_its_mode() {
    let stored = |cloud: Option<Value>| {
        let mut settings = json!({
            "opencode_connected": false, "cpu_assigned": 2, "concurrency": 1,
            "check_frequency": "weekly", "auto_recompile": false, "retention": "last2",
            "quiet_enabled": false, "quiet_rules": [],
            "target_os": { "windows": true, "linux": false, "steamdeck": false, "macos": false },
        });
        if let Some(cloud) = cloud {
            settings["cloud"] = cloud;
        }
        settings.to_string()
    };
    let cloud = json!({ "storage_backend": "cloud", "active_provider": "google_drive",
        "connected": true });
    let local = json!({ "storage_backend": "local", "connected": true });
    let lab = Lab::new(StorageBackendMode::Local).await;
    for (settings, shown) in [
        (stored(None), LOCAL),
        (stored(Some(local)), LOCAL),
        (stored(Some(cloud)), CLOUD),
    ] {
        sqlx::query("UPDATE settings SET value = ? WHERE key = 'app_settings'")
            .bind(settings)
            .execute(&lab.pool)
            .await
            .unwrap();
        assert_eq!(lab.listed_games().await, [shown]);
    }
}
