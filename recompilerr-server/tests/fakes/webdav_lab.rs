use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use axum::Router;
use chrono::{TimeDelta, Utc};
use http_body_util::BodyExt;
use recompilerr_server::api::router::build_router;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::local::database::init_database;
use recompilerr_server::data::model::app_settings::AppSettings;
use recompilerr_server::data::model::cloud_config::CloudConfig;
use recompilerr_server::data::model::cloud_deletion::CloudDeletion;
use recompilerr_server::data::model::game::Game;
use recompilerr_server::data::repo::artifact_repository_impl::ArtifactRepositoryImpl;
use recompilerr_server::data::repo::cloud_deletion_repository_impl::CloudDeletionRepositoryImpl;
use recompilerr_server::data::repo::cloud_import_repository_impl::CloudImportRepositoryImpl;
use recompilerr_server::data::repo::cloud_package_repository_impl::CloudPackageRepositoryImpl;
use recompilerr_server::data::repo::game_repository_impl::GameRepositoryImpl;
use recompilerr_server::data::repo::in_memory_api_token_repository::InMemoryApiTokenRepository;
use recompilerr_server::data::repo::in_memory_disk_usage_repository::InMemoryDiskUsageRepository;
use recompilerr_server::data::repo::in_memory_user_ai_settings_repository::InMemoryUserAiSettingsRepository;
use recompilerr_server::data::repo::settings_repository_impl::SettingsRepositoryImpl;
use recompilerr_server::data::repo::upstream_metadata_repository_impl::InMemoryUpstreamMetadataRepository;
use recompilerr_server::data::repo::user_repository_impl::UserRepositoryImpl;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::builder::build_runner::BuildRunner;
use recompilerr_server::engine::cloud::cloud_storage_registry::CloudStorageRegistry;
use recompilerr_server::engine::cloud::webdav::webdav_provider::WebdavProvider;
use recompilerr_server::engine::cloud::webdav::webdav_timeouts::WebdavTimeouts;
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use recompilerr_server::engine::space::unknown_disks::UnknownDisks;
use recompilerr_server::util::system_cpu_count::SystemCpuCount;
use serde_json::{json, Value};
use sqlx::SqlitePool;
use tempfile::TempDir;
use tower::ServiceExt;

use super::fake_ai_provider::FakeAiProvider;
use super::fake_build_runner::FakeBuildRunner;
use super::fake_cloud_provider::FakeCloudStorageProvider;
use super::fake_webdav_server::{FakeWebdavServer, PASSWORD, USERNAME};
use super::sample_game::sample_game;

const ADMIN_PASSWORD: &str = "SamplePassword123!";
const GOOGLE_TOKEN: &str = "sample-google-token";
pub const ZIP_PASSWORD: &str = "SampleZip99!";

pub fn timeouts() -> WebdavTimeouts {
    WebdavTimeouts {
        connect: Duration::from_secs(5),
        metadata: Duration::from_secs(5),
        idle: Duration::from_secs(1),
        finish_base: Duration::from_secs(4),
        finish_bytes_per_sec: 1 << 30,
        poll: Duration::from_millis(50),
        announce: Duration::from_millis(200),
        client_wait: Duration::from_secs(20),
        retry: Duration::from_millis(10),
    }
}

/// A server with a database, an administrator and a user, which is used through its API.
pub struct WebdavLab {
    pub pool: SqlitePool,
    pub state: AppState,
    pub app: Router,
    pub admin: String,
    pub user: String,
    pub runner: Arc<FakeBuildRunner>,
    _tmp: TempDir,
}

impl WebdavLab {
    pub async fn new() -> Self {
        Self::with_registry(registry()).await
    }

    /// With a new WebDAV storage in use.
    pub async fn with_storage(server: &FakeWebdavServer) -> Self {
        Self::with_storage_and_wait(server, timeouts().client_wait).await
    }

    /// `with_storage`, where the request of an import only waits this long.
    pub async fn with_storage_and_wait(server: &FakeWebdavServer, client_wait: Duration) -> Self {
        Self::with_storage_and_timeouts(server, WebdavTimeouts { client_wait, ..timeouts() }).await
    }

    pub async fn with_storage_and_timeouts(server: &FakeWebdavServer, timeouts: WebdavTimeouts) -> Self {
        let lab = Self::with_registry(registry_with(timeouts)).await;
        lab.connect(first_connection(server)).await;
        lab.show(json!({ "cloud_storage_backend": "cloud" })).await;
        lab
    }

    pub async fn with_registry(registry: CloudStorageRegistry) -> Self {
        Self::with_registry_and_runner(registry, FakeBuildRunner::succeeding()).await
    }

    /// `with_storage`, with this builder of games.
    pub async fn with_storage_and_runner(server: &FakeWebdavServer, runner: FakeBuildRunner) -> Self {
        let lab = Self::with_registry_and_runner(registry(), runner).await;
        lab.connect(first_connection(server)).await;
        lab.show(json!({ "cloud_storage_backend": "cloud" })).await;
        lab
    }

    async fn with_registry_and_runner(registry: CloudStorageRegistry, runner: FakeBuildRunner) -> Self {
        let tmp = TempDir::new().unwrap();
        let config = Arc::new(ServerConfig::for_temp_dir(tmp.path(), false).unwrap());
        let pool = init_database(&config.db_path()).await.unwrap();
        let runner = Arc::new(runner);
        let state = Self::state_of(config, &pool, registry, &runner);
        let app = build_router(state.clone());
        let (admin, user) = (String::new(), String::new());
        let mut lab = Self { pool, state, app, admin, user, runner, _tmp: tmp };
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

    fn state_of(
        config: Arc<ServerConfig>,
        pool: &SqlitePool,
        registry: CloudStorageRegistry,
        runner: &Arc<FakeBuildRunner>,
    ) -> AppState {
        AppState::from_parts_with_disks(
            config,
            Arc::new(UserRepositoryImpl::new(pool.clone())),
            Arc::new(InMemoryUserAiSettingsRepository::new()),
            Arc::new(InMemoryApiTokenRepository::new()),
            Arc::new(GameRepositoryImpl::new(pool.clone())),
            Arc::new(ArtifactRepositoryImpl::new(pool.clone())),
            Arc::new(SettingsRepositoryImpl::new(pool.clone())),
            Arc::new(InMemoryUpstreamMetadataRepository::default()),
            Arc::new(ConsoleRegistry::new_default()),
            Arc::new(registry),
            Arc::new(FakeAiProvider::found()),
            Arc::clone(runner) as Arc<dyn BuildRunner>,
            Arc::new(SystemCpuCount),
            Arc::new(InMemoryDiskUsageRepository::default()),
            Arc::new(CloudDeletionRepositoryImpl::new(pool.clone())),
            Arc::new(CloudImportRepositoryImpl::new(pool.clone())),
            Arc::new(CloudPackageRepositoryImpl::new(pool.clone())),
            Arc::new(UnknownDisks),
        )
    }

    /// The same database in a server that starts again with these providers.
    pub fn restart(&mut self, registry: CloudStorageRegistry) {
        self.state = Self::state_of(Arc::clone(&self.state.config), &self.pool, registry, &self.runner);
        self.app = build_router(self.state.clone());
    }

    /// `restart` for a server whose runtime ended, and its connections with it.
    pub async fn restart_after_a_crash(&mut self) {
        self.pool = init_database(&self.state.config.db_path()).await.unwrap();
        self.restart(registry());
    }

    /// Google Drive, connected before WebDAV.
    pub async fn with_google() -> Self {
        let lab = Self::new().await;
        let cloud = CloudConfig {
            connected: true,
            account_email: Some("gamer@example.com".to_string()),
            client_id: Some("sample-client".to_string()),
            client_secret_raw: Some("sample-client-secret".to_string()),
            refresh_token_raw: Some(GOOGLE_TOKEN.to_string()),
            zip_password_raw: Some(ZIP_PASSWORD.to_string()),
            roms_folder_id: Some("roms-folder".to_string()),
            ..Default::default()
        };
        let settings = AppSettings { cloud, ..Default::default() };
        lab.state.settings_repo.save_settings(&settings).await.unwrap();
        lab
    }

    pub async fn send_as(&self, token: &str, method: Method, uri: &str, body: Value) -> (StatusCode, Value) {
        let body = if body.is_null() { Body::empty() } else { Body::from(body.to_string()) };
        self.send_body(token, method, uri, body).await
    }

    async fn send_body(&self, token: &str, method: Method, uri: &str, body: Body) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .body(body)
            .unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    pub async fn send(&self, method: Method, uri: &str, body: Value) -> (StatusCode, Value) {
        self.send_as(&self.admin, method, uri, body).await
    }

    pub async fn get(&self, uri: &str) -> Value {
        let (status, body) = self.send(Method::GET, uri, Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
        body
    }

    pub async fn post(&self, uri: &str, body: Value) -> Value {
        let (status, answer) = self.send(Method::POST, uri, body).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {answer}");
        answer
    }

    pub async fn try_connect(&self, body: Value) -> (StatusCode, Value) {
        self.send(Method::POST, "/api/v1/cloud/webdav/connect", body).await
    }

    pub async fn connect(&self, body: Value) -> Value {
        self.post("/api/v1/cloud/webdav/connect", body).await
    }

    /// Connects an empty folder although there are games in another storage.
    pub async fn start_new(&self, server: &FakeWebdavServer) -> Value {
        let mut body = first_connection(server);
        body["missing_id_action"] = json!("start_new");
        self.connect(body).await
    }

    /// The error of a connection that must not work.
    pub async fn refused(&self, body: Value) -> (StatusCode, Value) {
        let (status, answer) = self.try_connect(body).await;
        assert!(status.is_client_error(), "{status}: {answer}");
        (status, answer)
    }

    pub async fn save(&self, body: Value) -> (StatusCode, Value) {
        self.send(Method::PUT, "/api/v1/settings", body).await
    }

    /// Changes the storage as the web does, with one or two of its settings.
    pub async fn show(&self, body: Value) {
        let (status, answer) = self.save(body).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
    }

    pub async fn status(&self) -> Value {
        self.get("/api/v1/server/status").await
    }

    pub async fn create_upload(&self, title: &str, total_bytes: u64) -> (StatusCode, Value) {
        let body = json!({
            "file_name": format!("{title}.zip"), "total_bytes": total_bytes, "console_id": "switch",
            "game_name": title, "auto_recompile": false,
        });
        self.send(Method::POST, "/api/v1/uploads", body).await
    }

    /// The address of an upload that has all its content.
    pub async fn send_upload(&self, title: &str, zip: &[u8]) -> String {
        let (status, session) = self.create_upload(title, zip.len() as u64).await;
        assert_eq!(status, StatusCode::CREATED, "{session}");
        let uri = format!("/api/v1/uploads/{}", session["id"].as_str().unwrap());
        assert_eq!(self.send_chunk(&uri, zip).await, StatusCode::OK);
        uri
    }

    pub async fn send_chunk(&self, upload: &str, chunk: &[u8]) -> StatusCode {
        self.send_body(&self.admin, Method::PATCH, upload, Body::from(chunk.to_vec())).await.0
    }

    pub async fn complete(&self, upload: &str) -> (StatusCode, Value) {
        self.send(Method::POST, &format!("{upload}/complete"), Value::Null).await
    }

    pub async fn complete_well(&self, upload: &str) -> Game {
        let (status, game) = self.complete(upload).await;
        assert_eq!(status, StatusCode::CREATED, "{game}");
        self.game(game["id"].as_str().unwrap()).await
    }

    pub async fn upload(&self, title: &str, zip: &[u8]) -> Game {
        self.complete_well(&self.send_upload(title, zip).await).await
    }

    pub async fn game(&self, id: &str) -> Game {
        self.state.game_repo.find_by_id(id).await.unwrap().unwrap()
    }

    pub async fn set_encryption(&self, encrypt_files: bool) {
        self.show(json!({ "cloud_zip_password": ZIP_PASSWORD, "cloud_encrypt_files": encrypt_files })).await;
    }

    pub async fn delete_game(&self, id: &str) {
        let (status, answer) = self.send(Method::DELETE, &format!("/api/v1/games/{id}"), Value::Null).await;
        assert!(status.is_success(), "{answer}");
    }

    /// Imports a file of the WebDAV account.
    pub async fn import(&self, file_id: &str, title: &str) -> (StatusCode, Value) {
        self.send(Method::POST, "/api/v1/cloud/import-rom", import_of(file_id, title)).await
    }

    pub async fn import_well(&self, file_id: &str, title: &str) -> Game {
        let (status, game) = self.import(file_id, title).await;
        assert_eq!(status, StatusCode::CREATED, "{game}");
        self.game(game["id"].as_str().unwrap()).await
    }

    /// The code of an import that must not work.
    pub async fn refused_import(&self, file_id: &str) -> String {
        let (status, error) = self.import(file_id, "Refused").await;
        assert!(!status.is_success(), "{error}");
        error["code"].as_str().unwrap().to_string()
    }

    pub async fn imports(&self) -> Vec<Value> {
        self.get("/api/v1/cloud/imports").await.as_array().unwrap().clone()
    }

    /// The files that nobody uses or that are being stored.
    pub async fn waiting_files(&self) -> Vec<String> {
        let waiting = self.state.cloud_deletions.pending().await.unwrap();
        waiting.into_iter().map(|file| file.uri).collect()
    }

    /// What a server does with the files that a crash left, when it starts.
    pub async fn first_round(&self) {
        let rounds = self.state.cloud_deletions.start().await;
        wait_until("the first round", async || {
            let waiting = self.state.cloud_deletions.pending().await.unwrap();
            let wait = |file: &CloudDeletion| (file.next_attempt_at - Utc::now()).num_minutes();
            waiting.iter().all(|file| (5..30).contains(&wait(file)))
        })
        .await;
        drop(rounds);
    }

    /// The round of so many minutes from now.
    pub async fn round(&self, minutes: i64) {
        self.state.cloud_deletions.retry_due(Utc::now() + TimeDelta::minutes(minutes)).await.unwrap();
    }

    pub fn local_uploads(&self) -> usize {
        std::fs::read_dir(self.state.config.uploads_dir()).map_or(0, |files| files.count())
    }

    pub async fn add_game(&self, id: &str, rom_path: &str) {
        let mut game = sample_game(id);
        game.rom_path = Some(rom_path.to_string());
        self.state.game_repo.upsert(&game).await.unwrap();
    }

    pub async fn games(&self) -> Vec<String> {
        let games = self.get("/api/v1/games").await;
        games.as_array().unwrap().iter().map(|game| game["id"].as_str().unwrap().to_string()).collect()
    }

    pub async fn stored(&self, key: &str) -> Option<String> {
        let query = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?").bind(key);
        query.fetch_optional(&self.pool).await.unwrap()
    }

    pub async fn browse(&self, query: &[(&str, &str)]) -> Vec<Value> {
        let mut url = reqwest::Url::parse("http://localhost/api/v1/cloud/files").unwrap();
        url.query_pairs_mut().extend_pairs(query);
        let uri = format!("{}?{}", url.path(), url.query().unwrap_or_default());
        self.get(&uri).await.as_array().unwrap().clone()
    }
}

fn registry() -> CloudStorageRegistry {
    registry_with(timeouts())
}

fn registry_with(timeouts: WebdavTimeouts) -> CloudStorageRegistry {
    let webdav = Arc::new(WebdavProvider::new(timeouts));
    let drive = Arc::new(FakeCloudStorageProvider::new());
    CloudStorageRegistry::with_providers(vec![drive, webdav])
}

/// What a client sends to connect a server for the first time.
pub fn first_connection(server: &FakeWebdavServer) -> Value {
    json!({
        "url": server.url, "username": USERNAME, "password": PASSWORD, "create_root_folder": true,
    })
}

pub fn import_of(file_id: &str, title: &str) -> Value {
    json!({ "file_id": file_id, "file_name": "Sample Game.zip", "console_id": "switch", "game_name": title })
}

/// The path in the account of the ROM of a game.
pub fn rom_of(game: &Game) -> String {
    path_of(game.rom_path.as_deref().unwrap())
}

/// The path in the account of a file of the storage.
pub fn path_of(uri: &str) -> String {
    let file = uri.strip_prefix("cloud://webdav/").unwrap_or_else(|| panic!("{uri}"));
    let (_, path) = file.split_once('/').unwrap();
    format!("Recompilerr/{path}")
}

pub fn assert_logged(game: &Game, text: &str) {
    assert!(game.logs.iter().any(|line| line.msg.contains(text)), "{:?}", game.logs);
}

pub async fn wait_until(what: &str, mut is_done: impl AsyncFnMut() -> bool) {
    for _ in 0..1000 {
        if is_done().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("waited too long for {what}");
}
