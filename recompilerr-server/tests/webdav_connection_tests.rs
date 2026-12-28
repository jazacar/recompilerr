//! A WebDAV storage as a cloud provider: the connection test, the saved connections, what each storage
//! shows, and browsing the account.

#[allow(dead_code)]
mod fakes;

use std::future::Future;
use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use axum::Router;
use futures::StreamExt;
use http_body_util::BodyExt;
use recompilerr_server::api::router::build_router;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::local::database::init_database;
use recompilerr_server::data::model::app_settings::AppSettings;
use recompilerr_server::data::model::cloud_config::CloudConfig;
use recompilerr_server::data::model::cloud_provider_id::CloudProviderId;
use recompilerr_server::data::model::sse_event::SseEvent;
use recompilerr_server::data::repo::artifact_repository_impl::ArtifactRepositoryImpl;
use recompilerr_server::data::repo::game_repository_impl::GameRepositoryImpl;
use recompilerr_server::data::repo::settings_repository::SettingsRepository;
use recompilerr_server::data::repo::settings_repository_impl::SettingsRepositoryImpl;
use recompilerr_server::data::repo::user_repository_impl::UserRepositoryImpl;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::cloud::cloud_storage_registry::CloudStorageRegistry;
use recompilerr_server::engine::cloud::webdav::webdav_provider::WebdavProvider;
use recompilerr_server::engine::cloud::webdav::webdav_timeouts::WebdavTimeouts;
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use serde_json::{json, Value};
use sqlx::SqlitePool;
use tempfile::TempDir;
use tower::ServiceExt;
use tracing_subscriber::fmt::MakeWriter;

use fakes::fake_ai_provider::FakeAiProvider;
use fakes::fake_build_runner::FakeBuildRunner;
use fakes::fake_cloud_provider::FakeCloudStorageProvider;
use fakes::fake_webdav_server::{FakeWebdavServer, Fault, Flavor, PASSWORD, USERNAME};
use fakes::sample_game::sample_game;

const ADMIN_PASSWORD: &str = "SamplePassword123!";
const ID_FILE: &str = "Recompilerr/.recompilerr/storage-id";
const GOOGLE_TOKEN: &str = "sample-google-token";
const STEPS: [&str; 10] = [
    "address", "root_folder", "create_folder", "upload", "stat", "rename", "list", "read", "delete",
    "storage_id",
];

fn timeouts() -> WebdavTimeouts {
    WebdavTimeouts {
        connect: Duration::from_secs(5),
        metadata: Duration::from_secs(5),
        idle: Duration::from_secs(1),
        finish_base: Duration::from_secs(4),
        finish_bytes_per_sec: 1 << 30,
        poll: Duration::from_millis(50),
        retry: Duration::from_millis(10),
    }
}

struct Lab {
    pool: SqlitePool,
    state: AppState,
    app: Router,
    admin: String,
    user: String,
    _tmp: TempDir,
}

impl Lab {
    async fn new() -> Self {
        let webdav = Arc::new(WebdavProvider::new(timeouts()));
        let drive = Arc::new(FakeCloudStorageProvider::new());
        Self::with_registry(CloudStorageRegistry::with_providers(vec![drive, webdav])).await
    }

    async fn with_registry(registry: CloudStorageRegistry) -> Self {
        let tmp = TempDir::new().unwrap();
        let config = Arc::new(ServerConfig::for_temp_dir(tmp.path(), false).unwrap());
        let pool = init_database(&config.db_path()).await.unwrap();
        let state = Self::state_of(config, &pool, registry);
        let app = build_router(state.clone());
        let mut lab = Self { pool, state, app, admin: String::new(), user: String::new(), _tmp: tmp };
        let admin = json!({ "username": "admin", "password": ADMIN_PASSWORD });
        let (_, body) = lab.send(Method::POST, "/api/v1/auth/setup", admin).await;
        lab.admin = body["token"].as_str().unwrap().to_string();
        let user = json!({
            "username": "player", "display_name": "Player", "password": ADMIN_PASSWORD, "role": "USER",
        });
        lab.send(Method::POST, "/api/v1/users", user).await;
        let login = json!({ "username": "player", "password": ADMIN_PASSWORD });
        let (_, body) = lab.send(Method::POST, "/api/v1/auth/login", login).await;
        lab.user = body["token"].as_str().unwrap().to_string();
        lab
    }

    fn state_of(config: Arc<ServerConfig>, pool: &SqlitePool, registry: CloudStorageRegistry) -> AppState {
        AppState::from_parts_with_cloud(
            config,
            Arc::new(UserRepositoryImpl::new(pool.clone())),
            Arc::new(GameRepositoryImpl::new(pool.clone())),
            Arc::new(ArtifactRepositoryImpl::new(pool.clone())),
            Arc::new(SettingsRepositoryImpl::new(pool.clone())),
            Arc::new(ConsoleRegistry::new_default()),
            Arc::new(registry),
            Arc::new(FakeAiProvider::not_found()),
            Arc::new(FakeBuildRunner::succeeding()),
        )
    }

    /// The same database in a server that starts again with these providers.
    fn restart(&mut self, registry: CloudStorageRegistry) {
        self.state = Self::state_of(Arc::clone(&self.state.config), &self.pool, registry);
        self.app = build_router(self.state.clone());
    }

    /// Google Drive, connected before WebDAV.
    async fn with_google() -> Self {
        let lab = Self::new().await;
        let cloud = CloudConfig {
            connected: true,
            account_email: Some("gamer@example.com".to_string()),
            client_id: Some("sample-client".to_string()),
            client_secret_raw: Some("sample-client-secret".to_string()),
            refresh_token_raw: Some(GOOGLE_TOKEN.to_string()),
            zip_password_raw: Some("SampleZip99!".to_string()),
            roms_folder_id: Some("roms-folder".to_string()),
            ..Default::default()
        };
        let settings = AppSettings { cloud, ..Default::default() };
        lab.state.settings_repo.save_settings(&settings).await.unwrap();
        lab
    }

    async fn send_as(&self, token: &str, method: Method, uri: &str, body: Value) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .body(if body.is_null() { Body::empty() } else { Body::from(body.to_string()) })
            .unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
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

    async fn post(&self, uri: &str, body: Value) -> Value {
        let (status, answer) = self.send(Method::POST, uri, body).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {answer}");
        answer
    }

    async fn try_connect(&self, body: Value) -> (StatusCode, Value) {
        self.send(Method::POST, "/api/v1/cloud/webdav/connect", body).await
    }

    async fn connect(&self, body: Value) -> Value {
        self.post("/api/v1/cloud/webdav/connect", body).await
    }

    /// The error of a connection that must not work.
    async fn refused(&self, body: Value) -> (StatusCode, Value) {
        let (status, answer) = self.try_connect(body).await;
        assert!(status.is_client_error(), "{status}: {answer}");
        (status, answer)
    }

    async fn save(&self, body: Value) -> (StatusCode, Value) {
        self.send(Method::PUT, "/api/v1/settings", body).await
    }

    /// Changes the storage as the web does, with one or two of its settings.
    async fn show(&self, body: Value) {
        let (status, answer) = self.save(body).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
    }

    async fn status(&self) -> Value {
        self.get("/api/v1/server/status").await
    }

    async fn add_game(&self, id: &str, rom_path: &str) {
        let mut game = sample_game(id);
        game.rom_path = Some(rom_path.to_string());
        self.state.game_repo.upsert(&game).await.unwrap();
    }

    async fn games(&self) -> Vec<String> {
        let games = self.get("/api/v1/games").await;
        games.as_array().unwrap().iter().map(|game| game["id"].as_str().unwrap().to_string()).collect()
    }

    async fn stored(&self, key: &str) -> Option<String> {
        let query = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?").bind(key);
        query.fetch_optional(&self.pool).await.unwrap()
    }

    async fn browse(&self, query: &[(&str, &str)]) -> Vec<Value> {
        let mut url = reqwest::Url::parse("http://localhost/api/v1/cloud/files").unwrap();
        url.query_pairs_mut().extend_pairs(query);
        let uri = format!("{}?{}", url.path(), url.query().unwrap_or_default());
        self.get(&uri).await.as_array().unwrap().clone()
    }
}

/// What a client sends to connect a server for the first time.
fn first_connection(server: &FakeWebdavServer) -> Value {
    json!({
        "url": server.url, "username": USERNAME, "password": PASSWORD, "create_root_folder": true,
    })
}

fn with(mut body: Value, changes: Value) -> Value {
    let fields = body.as_object_mut().unwrap();
    for (name, value) in changes.as_object().unwrap() {
        fields.insert(name.clone(), value.clone());
    }
    body
}

fn names(files: &[Value]) -> Vec<&str> {
    files.iter().map(|file| file["name"].as_str().unwrap()).collect()
}

fn assert_no_test_files(server: &FakeWebdavServer, case: &str) {
    let paths = server.paths();
    assert!(!paths.iter().any(|path| path.contains("recompilerr-test")), "{case}: {paths:?}");
    assert_eq!(server.trash(), [""; 0], "{case}");
}

#[tokio::test]
async fn test_connect_creates_the_storage_only_when_it_is_allowed() {
    for flavor in Flavor::ALL {
        let lab = Lab::new().await;
        let server = FakeWebdavServer::start(flavor).await;
        server.write("Own files/game.zip", b"own");
        let before = server.paths();
        let request = with(first_connection(&server), json!({ "root_folder": "/Backups/Recompilerr/" }));

        let not_allowed = with(request.clone(), json!({ "create_root_folder": false }));
        let (status, error) = lab.refused(not_allowed).await;
        assert_eq!((status, &error["code"]), (StatusCode::CONFLICT, &json!("cloud_root_folder_missing")));
        assert_eq!(error["params"], json!({ "folder": "/Backups/Recompilerr", "step": "root_folder" }));
        assert_eq!(server.paths(), before);
        assert_eq!(lab.get("/api/v1/cloud/providers").await["webdav"], Value::Null);

        let answer = lab.connect(request.clone()).await;
        assert_eq!(answer["is_new_storage"], true);
        assert_eq!(answer["steps"], json!(STEPS));
        assert_eq!(answer["insecure_http"], true);
        let id_file = "Backups/Recompilerr/.recompilerr/storage-id";
        assert_eq!(server.files(), [id_file, "Own files/game.zip"]);
        assert_no_test_files(&server, "after a new storage");
        let stored_id = String::from_utf8(server.read(id_file).unwrap()).unwrap();
        let cloud = &answer["settings"]["cloud"];
        assert_eq!(cloud["active_provider"], "webdav");
        assert_eq!(cloud["connected"], true);
        assert_eq!(cloud["storage_backend"], "local", "connecting does not change the mode");
        assert_eq!(cloud["account_email"], format!("{USERNAME}@127.0.0.1"));
        assert_eq!(cloud["webdav"]["storage_id"], stored_id);
        assert_eq!(cloud["webdav"]["root_folder"], "/Backups/Recompilerr");

        let again = lab.connect(with(request, json!({ "create_root_folder": false }))).await;
        assert_eq!(again["is_new_storage"], false);
        assert_eq!(again["settings"]["cloud"]["webdav"]["storage_id"], stored_id);
        assert_no_test_files(&server, "after a known storage");

        let tested = lab.post("/api/v1/cloud/test", Value::Null).await;
        assert_eq!(tested["ok"], true, "{tested}");
        assert_eq!(tested["code"], Value::Null);
        assert_no_test_files(&server, "after a test");
    }
}

#[tokio::test]
async fn test_each_failure_of_the_connection_test_says_what_is_wrong_and_leaves_nothing() {
    type Break = fn(&FakeWebdavServer);
    let cases: &[(&str, Break, &str, &str)] = &[
        ("wrong password", |s| s.reject_everyone(), "cloud_credentials_rejected", "address"),
        ("a web page", |s| s.always_refuse("PROPFIND", 200), "cloud_url_not_webdav", "address"),
        ("no WebDAV", |s| s.always_refuse("PROPFIND", 405), "cloud_url_not_webdav", "address"),
        ("nothing", |s| s.always_refuse("PROPFIND", 404), "cloud_url_not_webdav", "address"),
        ("a redirect", |s| s.always_refuse("PROPFIND", 301), "cloud_redirect_refused", "address"),
        ("a server that is off", |s| s.always_refuse("PROPFIND", 503), "cloud_unreachable", "address"),
        ("a file as root", |s| s.write("Recompilerr", b"x"), "invalid_request", "root_folder"),
        ("read only", |s| s.always_refuse("MKCOL", 403), "cloud_permission_denied", "create_folder"),
        ("rclone, read only", |s| s.always_refuse("MKCOL", 405), "cloud_permission_denied", "create_folder"),
        ("no uploads", |s| s.always_refuse("PUT", 403), "cloud_permission_denied", "upload"),
        ("a full disk", |s| s.always_refuse("PUT", 507), "cloud_storage_full", "upload"),
        ("half a file", |s| s.fail_next("PUT", Fault::Truncate(10)), "cloud_server_unsupported", "stat"),
        ("a proxy with HTTPS", |s| s.always_refuse("MOVE", 502), "cloud_rename_failed", "rename"),
        ("no renames", |s| s.always_refuse("MOVE", 405), "cloud_rename_failed", "rename"),
        ("no changes", |s| s.always_refuse("MOVE", 403), "cloud_permission_denied", "rename"),
        ("no ranges", |s| s.disable_ranges(), "cloud_server_unsupported", "read"),
    ];
    for flavor in Flavor::ALL {
        let lab = Lab::new().await;
        for (case, break_it, code, step) in cases {
            let server = FakeWebdavServer::start(flavor).await;
            break_it(&server);
            let before = server.paths();
            let (status, error) = lab.refused(first_connection(&server)).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{flavor:?}, {case}: {error}");
            assert_eq!((&error["code"], &error["params"]["step"]), (&json!(code), &json!(step)), "{case}");
            assert_eq!(server.paths(), before, "{flavor:?}, {case}");
            let text = error.to_string();
            assert!(!text.contains(PASSWORD) && !text.contains("127.0.0.1"), "{case}: {text}");
            if *code == "cloud_rename_failed" {
                assert!(text.contains("Destination"), "{text}");
            }
            let cloud = &lab.get("/api/v1/settings").await["cloud"];
            assert_eq!(cloud["active_provider"], "google_drive", "{case}");
            assert_eq!(cloud["webdav"], Value::Null, "{case}");
        }
    }
}

#[tokio::test]
async fn test_an_address_without_the_user_of_nextcloud_is_not_sent() {
    let lab = Lab::new().await;
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let (host, _) = server.url.split_once("/remote.php").unwrap();
    for path in ["/remote.php", "/remote.php/dav/", "/remote.php/dav/files", "/cloud/remote.php/dav/files/"] {
        let request = with(first_connection(&server), json!({ "url": format!("{host}{path}") }));
        let (_, error) = lab.refused(request).await;
        assert_eq!(error["code"], "cloud_url_incomplete", "{path}");
        assert_eq!(error["params"]["step"], "address");
    }
    assert!(server.take_requests().is_empty());
}

#[tokio::test]
async fn test_the_files_of_the_test_are_deleted_after_problems() {
    // The server did not delete the folder at first
    let lab = Lab::new().await;
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    server.fail_next("DELETE", Fault::Refuse(423));
    lab.connect(first_connection(&server)).await;
    assert_no_test_files(&server, "a deletion that works later");

    // Answers that are lost, but whose work is done
    server.fail_next("MOVE", Fault::LoseAnswer);
    server.fail_next("DELETE", Fault::LoseAnswer);
    lab.connect(first_connection(&server)).await;
    assert_no_test_files(&server, "answers that are lost");

    // The client goes away in the middle
    server.fail_next("MOVE", Fault::AnswerLate(Duration::from_millis(400)));
    let request = lab.try_connect(first_connection(&server));
    assert!(tokio::time::timeout(Duration::from_millis(200), request).await.is_err());
    assert!(server.paths().iter().any(|path| path.contains("recompilerr-test")));
    wait_until(|| async { !server.paths().iter().any(|path| path.contains("recompilerr-test")) }).await;

    // A server without permission to delete: the test says it
    server.always_refuse("DELETE", 403);
    let (_, error) = lab.refused(first_connection(&server)).await;
    assert_eq!(error["code"], "cloud_permission_denied");
    assert_eq!(error["params"]["step"], "delete");
}

async fn wait_until<F: Future<Output = bool>>(mut is_ready: impl FnMut() -> F) {
    for _ in 0..500 {
        if is_ready().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("it never happened");
}

#[tokio::test]
async fn test_the_space_of_the_account_is_unknown_without_a_limit() {
    let lab = Lab::new().await;
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    for (quota, used, limit) in [
        (None, Value::Null, Value::Null),
        (Some(("1000", "-3")), json!(1000), Value::Null),
        (Some(("1000", "500")), json!(1000), json!(1500)),
        (Some(("1000", "0")), json!(1000), json!(1000)),
    ] {
        if let Some((used, available)) = quota {
            server.set_quota(used, available);
        }
        let answer = lab.connect(first_connection(&server)).await;
        assert_eq!(answer["storage_used_bytes"], used, "{quota:?}");
        assert_eq!(answer["storage_limit_bytes"], limit, "{quota:?}");
    }
}

#[tokio::test]
async fn test_the_saved_password_is_only_used_where_it_was_typed() {
    let lab = Lab::new().await;
    let server = FakeWebdavServer::start(Flavor::ModDav).await;
    let other = FakeWebdavServer::start(Flavor::ModDav).await;
    let first = with(first_connection(&server), json!({ "root_folder": "My storage" }));
    lab.connect(first).await;

    // Without the optional fields, the ones of the same server stay
    let same = json!({ "url": server.url, "username": USERNAME });
    let answer = lab.connect(same.clone()).await;
    assert_eq!(answer["settings"]["cloud"]["webdav"]["root_folder"], "/My storage");
    assert_eq!(answer["is_new_storage"], false);
    let empty = with(same.clone(), json!({ "password": "", "root_folder": " " }));
    assert_eq!(lab.connect(empty).await["is_new_storage"], false);

    server.take_requests();
    let https = server.url.replace("http://", "https://");
    for change in [
        json!({ "url": other.url }),
        json!({ "url": https }),
        json!({ "url": server.url.replace("127.0.0.1", "localhost") }),
        json!({ "username": "another-user" }),
    ] {
        let (status, error) = lab.refused(with(same.clone(), change.clone())).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(error["code"], "cloud_password_required", "{change}");
    }
    assert!(other.take_requests().is_empty() && server.take_requests().is_empty());

    // A new server starts without the folder of the other one
    let answer = lab.connect(first_connection(&other)).await;
    assert_eq!(answer["settings"]["cloud"]["webdav"]["root_folder"], "/Recompilerr");
}

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Log {
    type Writer = Self;

    fn make_writer(&'a self) -> Self {
        self.clone()
    }
}

#[tokio::test]
async fn test_the_password_never_leaves_the_server() {
    // Also of the other tests of this file: with one for each thread, `tracing` can lose lines
    let log = Log::default();
    let subscriber = tracing_subscriber::fmt().with_writer(log.clone());
    let subscriber = subscriber.with_max_level(tracing::Level::TRACE).finish();
    tracing::subscriber::set_global_default(subscriber).unwrap();

    let lab = Lab::new().await;
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let mut texts = vec![lab.connect(first_connection(&server)).await.to_string()];
    server.always_refuse("MOVE", 502);
    server.always_refuse("DELETE", 403);
    texts.push(lab.refused(first_connection(&server)).await.1.to_string());
    texts.push(lab.post("/api/v1/cloud/test", Value::Null).await.to_string());
    for uri in ["/api/v1/settings", "/api/v1/cloud/providers", "/api/v1/server/status"] {
        texts.push(lab.get(uri).await.to_string());
    }
    let settings = lab.state.settings_repo.get_settings().await.unwrap();
    texts.push(format!("{settings:?}"));
    texts.push(lab.stored("app_settings").await.unwrap());
    let log = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    assert!(log.contains("connected provider=webdav") && log.contains("was not deleted"), "{log}");
    let mut own_lines = log.lines().filter(|line| line.contains("recompilerr_server"));
    assert!(own_lines.all(|line| !line.contains(USERNAME) && !line.contains("/remote.php")), "{log}");
    texts.push(log);
    for text in texts {
        assert!(!text.contains(PASSWORD));
    }
    assert_eq!(lab.stored("cloud_webdav_password").await.as_deref(), Some(PASSWORD));
    assert!(settings.cloud.secrets().contains(&Some(PASSWORD)), "the build logs hide it");

    // The address and the user are only for administrators
    let (_, seen) = lab.send_as(&lab.user, Method::GET, "/api/v1/cloud/providers", Value::Null).await;
    assert_eq!(seen["active_provider"], "webdav");
    assert!(!seen.to_string().contains(USERNAME) && !seen.to_string().contains("127.0.0.1"), "{seen}");
    let (status, _) = lab
        .send_as(&lab.user, Method::POST, "/api/v1/cloud/webdav/connect", first_connection(&server))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn test_google_drive_and_webdav_keep_their_connections() {
    let lab = Lab::with_google().await;
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    lab.connect(first_connection(&server)).await;
    let provider = |status: &Value, id: &str| {
        let providers = status["providers"].as_array().unwrap();
        providers.iter().find(|provider| provider["id"] == id).unwrap().clone()
    };
    let status = lab.get("/api/v1/cloud/providers").await;
    let google = provider(&status, "google_drive");
    assert_eq!((&google["connected"], &google["has_connection"]), (&json!(false), &json!(true)));
    assert_eq!(provider(&status, "webdav")["connected"], true);
    assert_eq!(lab.stored("cloud_refresh_token").await.as_deref(), Some(GOOGLE_TOKEN));

    // Back to Google Drive without another sign-in, and nothing of it was lost
    lab.show(json!({ "cloud_active_provider": "google_drive" })).await;
    let cloud = lab.state.settings_repo.get_settings().await.unwrap().cloud;
    assert_eq!(cloud.active_provider, CloudProviderId::GoogleDrive);
    assert!(cloud.connected);
    assert_eq!(cloud.account_email.as_deref(), Some("gamer@example.com"));
    assert_eq!(cloud.refresh_token_raw.as_deref(), Some(GOOGLE_TOKEN));
    assert_eq!(cloud.client_secret_raw.as_deref(), Some("sample-client-secret"));
    assert_eq!(cloud.roms_folder_id.as_deref(), Some("roms-folder"));
    assert_eq!(lab.post("/api/v1/cloud/test", Value::Null).await["email"], "gamer@example.com");

    // The other way round: without Google Drive, WebDAV stays
    lab.post("/api/v1/cloud/disconnect", Value::Null).await;
    assert_eq!(lab.stored("cloud_refresh_token").await, None);
    assert_eq!(provider(&lab.get("/api/v1/cloud/providers").await, "webdav")["has_connection"], true);
    lab.show(json!({ "cloud_active_provider": "webdav", "cloud_storage_backend": "cloud" })).await;
    let status = lab.status().await;
    assert_eq!((&status["active_cloud_provider"], &status["cloud_connected"]), (&json!("webdav"), &json!(true)));
}

#[tokio::test]
async fn test_disconnect_forgets_only_the_password_of_webdav() {
    let lab = Lab::with_google().await;
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let request = with(first_connection(&server), json!({ "root_folder": "My storage" }));
    lab.connect(request).await;
    lab.show(json!({ "cloud_storage_backend": "cloud" })).await;
    let files = server.files();

    let settings = lab.post("/api/v1/cloud/disconnect", Value::Null).await;
    assert_eq!(settings["cloud"]["storage_backend"], "local");
    assert_eq!(settings["cloud"]["active_provider"], "google_drive");
    assert_eq!(settings["cloud"]["connected"], true, "Google Drive was not disconnected");
    assert_eq!(lab.stored("cloud_webdav_password").await, None);
    let webdav = &lab.get("/api/v1/cloud/providers").await["webdav"];
    assert_eq!((&webdav["connected"], &webdav["root_folder"]), (&json!(false), &json!("/My storage")));
    assert_eq!(server.files(), files);

    // It is not connected, also if a client selects it
    let (status, error) =
        lab.save(json!({ "cloud_active_provider": "webdav", "cloud_storage_backend": "cloud" })).await;
    assert_eq!((status, &error["code"]), (StatusCode::BAD_REQUEST, &json!("cloud_not_connected")));
    let same = json!({ "url": server.url, "username": USERNAME });
    assert_eq!(lab.refused(same.clone()).await.1["code"], "cloud_password_required");
    let answer = lab.connect(with(same, json!({ "password": PASSWORD }))).await;
    assert_eq!(answer["is_new_storage"], false);
    assert_eq!(answer["settings"]["cloud"]["webdav"]["storage_id"], webdav["storage_id"]);
}

#[tokio::test]
async fn test_only_a_complete_google_sign_in_replaces_webdav() {
    let lab = Lab::new().await;
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    lab.connect(first_connection(&server)).await;
    lab.show(json!({ "cloud_storage_backend": "cloud" })).await;

    // As the web does it, without the provider
    let start = json!({ "client_id": "sample-client", "client_secret": "sample-secret" });
    let started = lab.post("/api/v1/cloud/oauth/start", start).await;
    assert_eq!(lab.status().await["active_cloud_provider"], "webdav");

    let exchange = json!({ "code": "4/sample", "state": started["state"],
        "redirect_uri": started["redirect_uri"] });
    let settings = lab.post("/api/v1/cloud/oauth/exchange", exchange).await;
    assert_eq!(settings["cloud"]["active_provider"], "google_drive");
    assert_eq!(settings["cloud"]["account_email"], "gamer@example.com");
    // Google Drive needs a ZIP password to store anything, and WebDAV did not
    assert_eq!(settings["cloud"]["storage_backend"], "local");
    lab.show(json!({ "cloud_active_provider": "webdav", "cloud_storage_backend": "cloud" })).await;
    let (status, error) = lab.save(json!({ "cloud_active_provider": "google_drive" })).await;
    assert_eq!((status, &error["code"]), (StatusCode::BAD_REQUEST, &json!("cloud_zip_password_missing")));
}

#[tokio::test]
async fn test_each_storage_shows_only_its_games_and_nothing_is_deleted() {
    let lab = Lab::with_google().await;
    let first = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let second = FakeWebdavServer::start(Flavor::ModDav).await;
    let id_of = |answer: Value| {
        answer["settings"]["cloud"]["webdav"]["storage_id"].as_str().unwrap().to_string()
    };
    let second_id = id_of(lab.connect(first_connection(&second)).await);
    let first_id = id_of(lab.connect(first_connection(&first)).await);
    assert_ne!(first_id, second_id);
    lab.add_game("local-game", "/roms/switch/rom.zip").await;
    lab.add_game("google-game", "cloud://google_drive/rom").await;
    lab.add_game("first-game", &format!("cloud://webdav/{first_id}/roms/rom.zip")).await;
    lab.add_game("second-game", &format!("cloud://webdav/{second_id}/roms/rom.zip")).await;
    for server in [&first, &second] {
        server.write("Recompilerr/roms/rom.zip", b"synthetic rom");
        server.take_requests();
    }

    let google = json!({ "cloud_active_provider": "google_drive", "cloud_storage_backend": "cloud" });
    let webdav = json!({ "cloud_active_provider": "webdav", "cloud_storage_backend": "cloud" });
    for _ in 0..2 {
        lab.show(json!({ "cloud_storage_backend": "local" })).await;
        assert_eq!(lab.games().await, ["local-game"]);
        assert_eq!(lab.status().await["storage_id"], Value::Null);
        lab.show(google.clone()).await;
        assert_eq!(lab.games().await, ["google-game"]);
        lab.show(webdav.clone()).await;
        assert_eq!(lab.games().await, ["first-game"]);
        assert_eq!(lab.status().await["storage_id"], first_id);
        // Straight from one cloud to the other, and back
        lab.show(json!({ "cloud_active_provider": "google_drive" })).await;
        assert_eq!(lab.games().await, ["google-game"]);
        lab.show(json!({ "cloud_active_provider": "webdav" })).await;
        assert_eq!(lab.games().await, ["first-game"]);
    }
    assert!(first.take_requests().is_empty(), "a change of storage has nothing to ask");

    lab.connect(first_connection(&second)).await;
    assert_eq!(lab.games().await, ["second-game"]);
    let (status, _) = lab.send(Method::GET, "/api/v1/games/first-game", Value::Null).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // The same storage in another address
    let moved = first.start_for_same_files().await;
    lab.connect(first_connection(&moved)).await;
    assert_eq!(lab.games().await, ["first-game"]);

    for server in [&first, &second] {
        assert_eq!(server.files(), [ID_FILE, "Recompilerr/roms/rom.zip"]);
    }
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM games").fetch_one(&lab.pool).await.unwrap();
    assert_eq!(count, 4);
}

#[tokio::test]
async fn test_events_tell_two_webdav_storages_apart() {
    let lab = Lab::new().await;
    let first = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let second = FakeWebdavServer::start(Flavor::Nextcloud).await;
    lab.connect(first_connection(&first)).await;
    lab.show(json!({ "cloud_storage_backend": "cloud" })).await;
    let first_id = lab.status().await["storage_id"].as_str().unwrap().to_string();
    lab.add_game("first-game", &format!("cloud://webdav/{first_id}/roms/rom.zip")).await;
    let game = lab.state.game_repo.find_by_id("first-game").await.unwrap().unwrap();

    let request = Request::get(format!("/api/v1/events?token={}", lab.admin)).body(Body::empty());
    let response = lab.app.clone().oneshot(request.unwrap()).await.unwrap();
    let mut events = response.into_body().into_data_stream();
    let mut next = async || {
        let chunk = tokio::time::timeout(Duration::from_secs(5), events.next()).await.unwrap();
        String::from_utf8(chunk.unwrap().unwrap().to_vec()).unwrap()
    };
    let send = || lab.state.sse_tx.send(SseEvent::GameUpdated(Box::new(game.clone()))).unwrap();
    assert!(next().await.contains(&first_id));
    send();
    assert!(next().await.contains("first-game"));

    lab.connect(first_connection(&second)).await;
    let second_id = lab.status().await["storage_id"].as_str().unwrap().to_string();
    let event = next().await;
    assert!(event.contains("server_status") && event.contains(&second_id), "{event}");
    send();
    lab.connect(first_connection(&first)).await;
    let event = next().await;
    assert!(event.contains(&first_id) && !event.contains("first-game"), "a hidden game was sent: {event}");
}

#[tokio::test]
async fn test_a_storage_that_lost_its_id_needs_an_answer() {
    let lab = Lab::new().await;
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let request = first_connection(&server);
    let known_id = lab.connect(request.clone()).await["settings"]["cloud"]["webdav"]["storage_id"].clone();
    let id_of = |server: &FakeWebdavServer| String::from_utf8(server.read(ID_FILE).unwrap()).unwrap();

    // The disk is not mounted: neither the ID nor the folder are there
    server.unmount();
    for allowed in [true, false] {
        let request = with(request.clone(), json!({ "create_root_folder": allowed }));
        let (status, error) = lab.refused(request).await;
        assert_eq!((status, &error["code"]), (StatusCode::CONFLICT, &json!("cloud_storage_id_missing")));
        assert_eq!(error["params"]["storage_id"], known_id);
    }
    let tested = lab.post("/api/v1/cloud/test", Value::Null).await;
    assert_eq!((&tested["ok"], &tested["code"]), (&json!(false), &json!("cloud_storage_id_missing")));
    assert!(server.paths().is_empty(), "nothing is written where a disk should be");

    let restore = with(request.clone(), json!({ "missing_id_action": "restore" }));
    let answer = lab.connect(restore).await;
    assert_eq!(answer["settings"]["cloud"]["webdav"]["storage_id"], known_id);
    assert_eq!(answer["is_new_storage"], false);
    assert_eq!(json!(id_of(&server)), known_id);

    server.remove(ID_FILE);
    let answer = lab.connect(with(request.clone(), json!({ "missing_id_action": "start_new" }))).await;
    assert_eq!(answer["is_new_storage"], true);
    assert_ne!(answer["settings"]["cloud"]["webdav"]["storage_id"], known_id);

    // Another storage in the same place, while it is connected
    server.write(ID_FILE, b"0b8f1f3e-52a7-4c0e-9a56-6b1f6c1d2e3f");
    let tested = lab.post("/api/v1/cloud/test", Value::Null).await;
    assert_eq!((&tested["ok"], &tested["code"]), (&json!(false), &json!("cloud_storage_mismatch")));

    // A server that never had a storage has nothing to restore
    let lab = Lab::new().await;
    let (_, error) = lab.refused(with(request, json!({ "missing_id_action": "restore" }))).await;
    assert_eq!(error["code"], "invalid_request");
}

#[tokio::test]
async fn test_browsing_shows_the_whole_account_and_only_reads_it() {
    let strange = [
        "Sample & más [0100] 100%.zip", "a+b c#d.ZIP", "50%25 off?.zip", "日本語 ~ 'x' ;=@,.zip",
        "back\\slash \"quoted\" <b>.zip",
    ];
    for flavor in Flavor::ALL {
        let lab = Lab::new().await;
        let server = FakeWebdavServer::start(flavor).await;
        for name in strange {
            server.write(&format!("Año 1+1 #2 [50%]/{name}"), b"1234");
        }
        server.write("Año 1+1 #2 [50%]/notes.txt", b"x");
        server.create_folder("Año 1+1 #2 [50%]/zeta.zip folder");
        server.write("readme.md", b"x");
        server.write("Zelda.zip", b"12345");
        server.create_folder("empty");
        lab.connect(first_connection(&server)).await;
        let (status, error) = lab.send(Method::GET, "/api/v1/cloud/files", Value::Null).await;
        assert_eq!((status, &error["code"]), (StatusCode::CONFLICT, &json!("cloud_storage_inactive")));
        lab.show(json!({ "cloud_storage_backend": "cloud" })).await;
        let paths = server.paths();
        server.take_requests();

        let account = lab.browse(&[]).await;
        assert_eq!(names(&account), ["Año 1+1 #2 [50%]", "empty", "Recompilerr", "Zelda.zip"], "{flavor:?}");
        let zelda = &account[3];
        assert_eq!((&zelda["is_folder"], &zelda["size_bytes"]), (&json!(false), &json!(5)));
        assert!(zelda["modified_at"].as_str().unwrap().starts_with("20"));

        let folder = account[0]["id"].as_str().unwrap();
        let files = lab.browse(&[("folder_id", folder)]).await;
        let mut expected = strange.to_vec();
        expected.sort_by_key(|name| name.to_lowercase());
        expected.insert(0, "zeta.zip folder");
        assert_eq!(names(&files), expected, "{flavor:?}");
        for file in &files {
            assert_eq!(file["id"], format!("{folder}/{}", file["name"].as_str().unwrap()));
        }
        assert!(lab.browse(&[("folder_id", "/empty")]).await.is_empty());
        let found = lab.browse(&[("folder_id", folder), ("q", "MÁS")]).await;
        assert_eq!(names(&found), [strange[0]]);

        let requests = server.take_requests();
        assert!(requests.iter().all(|request| request.starts_with("PROPFIND ")), "{requests:?}");
        assert_eq!(requests.len(), 4, "one for each folder");
        assert_eq!(server.paths(), paths);

        for (folder, code) in [("/missing", "cloud_file_not_found"), ("/empty/../..", "invalid_request")] {
            let uri = format!("/api/v1/cloud/files?folder_id={folder}");
            let (status, error) = lab.send(Method::GET, &uri, Value::Null).await;
            assert!(status.is_client_error() && error["code"] == code, "{folder}: {status} {error}");
        }
        let (status, _) = lab.send_as(&lab.user, Method::GET, "/api/v1/cloud/files", Value::Null).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
}

#[tokio::test]
async fn test_browsing_a_folder_with_many_files() {
    let lab = Lab::new().await;
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    for i in 0..10_000 {
        server.write(&format!("Many/Sample game with a long name [{i:05}].zip"), b"x");
    }
    lab.connect(first_connection(&server)).await;
    lab.show(json!({ "cloud_storage_backend": "cloud" })).await;
    server.take_requests();
    let files = lab.browse(&[("folder_id", "/Many")]).await;
    assert_eq!(files.len(), 10_000);
    assert_eq!(files[9_999]["name"], "Sample game with a long name [09999].zip");
    assert_eq!(server.take_requests().len(), 1);
}

#[tokio::test]
async fn test_agents_browse_the_account_too() {
    let lab = Lab::new().await;
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    server.write("Games/Zelda.zip", b"12345");
    lab.connect(first_connection(&server)).await;
    lab.show(json!({ "cloud_storage_backend": "cloud" })).await;
    for (arguments, expected) in [
        (json!({}), vec!["Games", "Recompilerr"]),
        (json!({ "folder_id": "/Games" }), vec!["Zelda.zip"]),
    ] {
        let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "list_cloud_files", "arguments": arguments } });
        let answer = lab.post("/api/v1/mcp", call).await;
        let files = answer["result"]["structuredContent"]["files"].as_array().unwrap().clone();
        assert_eq!(names(&files), expected);
    }
}

#[tokio::test]
async fn test_games_can_be_deleted_but_not_stored_in_webdav_yet() {
    let lab = Lab::new().await;
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    server.write("Zelda.zip", b"12345");
    let answer = lab.connect(first_connection(&server)).await;
    let id = answer["settings"]["cloud"]["webdav"]["storage_id"].as_str().unwrap();
    lab.show(json!({ "cloud_storage_backend": "cloud" })).await;
    lab.add_game("webdav-game", &format!("cloud://webdav/{id}/roms/rom.zip")).await;
    server.write("Recompilerr/roms/rom.zip", b"rom");
    let paths = server.paths();
    let upload = json!({ "file_name": "sample.zip", "total_bytes": 100, "console_id": "switch",
        "game_name": "Sample", "auto_recompile": false });
    let import = json!({ "file_id": "/Zelda.zip", "file_name": "Zelda.zip", "console_id": "switch",
        "game_name": "Zelda" });
    for (method, uri, body) in [
        (Method::POST, "/api/v1/uploads", upload),
        (Method::POST, "/api/v1/cloud/import-rom", import),
        (Method::POST, "/api/v1/games/webdav-game/export-cloud", Value::Null),
    ] {
        let (status, error) = lab.send(method, uri, body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}: {error}");
        assert_eq!(error["code"], "cloud_provider_not_enabled", "{uri}");
        assert_eq!(error["params"]["provider"], "WebDAV");
    }
    assert_eq!(server.paths(), paths);
    let uploads = std::fs::read_dir(lab.state.config.uploads_dir());
    assert_eq!(uploads.map_or(0, |files| files.count()), 0);

    let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "delete_game", "arguments": { "id": "webdav-game" } } });
    let answer = lab.post("/api/v1/mcp", call).await;
    assert_ne!(answer["result"]["isError"], true, "{answer}");
    assert_eq!(lab.games().await, [""; 0]);
    assert_eq!(server.files(), [ID_FILE, "Zelda.zip"]);
}

#[tokio::test]
async fn test_the_storage_does_not_change_during_work() {
    let lab = Lab::new().await;
    let first = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let second = FakeWebdavServer::start(Flavor::Nextcloud).await;
    lab.connect(first_connection(&first)).await;
    lab.show(json!({ "cloud_storage_backend": "cloud" })).await;
    let before = lab.status().await["storage_id"].clone();

    let work = lab.state.storage_gate.enter().await.start_work();
    first.take_requests();
    let start_new = json!({ "missing_id_action": "start_new" });
    for request in [first_connection(&second), with(first_connection(&first), start_new)] {
        let (status, error) = lab.refused(request).await;
        assert_eq!((status, &error["code"]), (StatusCode::CONFLICT, &json!("storage_busy_work")));
    }
    assert_eq!((first.take_requests(), second.take_requests()), (vec![], vec![]));
    assert!(second.paths().is_empty());
    assert_eq!(lab.status().await["storage_id"], before);
    // The same storage is not a change
    lab.connect(first_connection(&first)).await;
    // In local mode, no game is shown or hidden
    let local = Lab::new().await;
    let local_work = local.state.storage_gate.enter().await.start_work();
    local.connect(first_connection(&second)).await;
    drop((work, local_work));
    lab.connect(first_connection(&second)).await;
    assert_ne!(lab.status().await["storage_id"], before);
}

#[tokio::test]
async fn test_a_connection_that_is_not_saved_works_the_next_time() {
    let lab = Lab::new().await;
    let first = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let second = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let id_of = |server: &FakeWebdavServer| String::from_utf8(server.read(ID_FILE).unwrap()).unwrap();

    // The settings cannot be saved
    let full_disk = "CREATE TRIGGER full_disk BEFORE INSERT ON settings \
        BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END";
    sqlx::query(full_disk).execute(&lab.pool).await.unwrap();
    let (status, _) = lab.try_connect(first_connection(&first)).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(lab.get("/api/v1/cloud/providers").await["webdav"], Value::Null);
    let left_id = id_of(&first);
    sqlx::query("DROP TRIGGER full_disk").execute(&lab.pool).await.unwrap();
    let answer = lab.connect(first_connection(&first)).await;
    assert_eq!(answer["settings"]["cloud"]["webdav"]["storage_id"], left_id);
    assert_eq!(answer["is_new_storage"], true, "the administrator never saw it connected");
    lab.show(json!({ "cloud_storage_backend": "cloud" })).await;

    // Work starts during the connection test
    second.fail_next("MOVE", Fault::AnswerLate(Duration::from_millis(500)));
    let work_later = async {
        wait_until(|| async { !second.paths().is_empty() }).await;
        lab.state.storage_gate.enter().await.start_work()
    };
    let ((status, error), work) = tokio::join!(lab.refused(first_connection(&second)), work_later);
    assert_eq!((status, &error["code"]), (StatusCode::CONFLICT, &json!("storage_busy_work")));
    assert_eq!(lab.status().await["storage_id"], left_id);
    assert_eq!(second.files(), [ID_FILE], "only an empty storage stays");
    drop(work);
    let left_id = id_of(&second);
    let answer = lab.connect(first_connection(&second)).await;
    assert_eq!(answer["is_new_storage"], true);
    assert_eq!(lab.status().await["storage_id"], left_id);

    // Another server of Recompilerr finds a storage in use
    second.write("Recompilerr/roms/rom.zip", b"rom");
    let answer = Lab::new().await.connect(first_connection(&second)).await;
    assert_eq!(answer["is_new_storage"], false);
}

#[tokio::test]
async fn test_webdav_is_only_available_in_the_preview() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let webdav_of = |status: Value| {
        let webdav = status["providers"].as_array().unwrap().last().unwrap().clone();
        assert_eq!(webdav["id"], "webdav");
        (webdav["enabled"].as_bool().unwrap(), webdav["future"].as_bool().unwrap())
    };
    let mut lab = Lab::with_registry(CloudStorageRegistry::new_default().with_webdav_preview(false)).await;
    assert_eq!(webdav_of(lab.get("/api/v1/cloud/providers").await), (false, true));
    let (status, error) = lab.refused(first_connection(&server)).await;
    assert_eq!((status, &error["code"]), (StatusCode::BAD_REQUEST, &json!("cloud_provider_not_enabled")));
    let (_, error) = lab.save(json!({ "cloud_active_provider": "webdav" })).await;
    assert_eq!(error["code"], "cloud_provider_not_enabled");
    assert!(server.take_requests().is_empty());

    lab.restart(CloudStorageRegistry::new_default().with_webdav_preview(true));
    assert_eq!(webdav_of(lab.get("/api/v1/cloud/providers").await), (true, false));
    lab.connect(first_connection(&server)).await;
    lab.show(json!({ "cloud_storage_backend": "cloud" })).await;

    // Without the preview again: it shows no games, and the administrator can leave it
    lab.restart(CloudStorageRegistry::new_default());
    assert!(lab.games().await.is_empty());
    let (_, error) = lab.send(Method::GET, "/api/v1/cloud/files", Value::Null).await;
    assert_eq!(error["code"], "cloud_provider_not_enabled");
    lab.show(json!({ "cloud_storage_backend": "local" })).await;
}

/// An earlier version replaces all the settings with the default ones if it cannot read them.
#[tokio::test]
async fn test_an_earlier_version_can_read_the_settings() {
    let lab = Lab::with_google().await;
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    lab.connect(first_connection(&server)).await;
    lab.show(json!({ "cloud_storage_backend": "cloud" })).await;
    let stored: Value = serde_json::from_str(&lab.stored("app_settings").await.unwrap()).unwrap();
    assert_eq!(stored["cloud"]["active_provider"], "google_drive");
    assert_eq!(stored["cloud"]["connected"], true);
    assert_eq!(stored["cloud"]["account_email"], "gamer@example.com");

    let read = SettingsRepositoryImpl::new(lab.pool.clone()).get_settings().await.unwrap().cloud;
    assert_eq!(read.active_provider, CloudProviderId::Webdav);
    assert_eq!(read.account_email, Some(format!("{USERNAME}@127.0.0.1")));

    // Without WebDAV, the text is the same as before
    lab.show(json!({ "cloud_active_provider": "google_drive" })).await;
    let stored: Value = serde_json::from_str(&lab.stored("app_settings").await.unwrap()).unwrap();
    assert_eq!(stored["is_webdav_active"], Value::Null);
}
