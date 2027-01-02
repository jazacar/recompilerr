//! Resilience tests for chunked ROM uploads: detached cancellation-safe finalization, idempotent
//! concurrent `/complete` calls, incremental SHA-256 handling, cloud/local failure rollback,
//! unconfirmed commit reconciliation, abandoned upload sweeping, and startup cleanup of leftover `*.part` staging files.

#[allow(dead_code)]
mod fakes;

use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use chrono::{TimeDelta, Utc};
use recompilerr_server::api::handlers::upload_handler::{reap_uploads, sweep_expired_uploads};
use recompilerr_server::api::router::build_router;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::local::database::init_database;
use recompilerr_server::data::model::app_settings::AppSettings;
use recompilerr_server::data::model::build_progress_update::BuildProgressUpdate;
use recompilerr_server::data::model::cloud_config::CloudConfig;
use recompilerr_server::data::model::console_id::ConsoleId;
use recompilerr_server::data::model::game::Game;
use recompilerr_server::data::model::gpu_vendor::GpuVendor;
use recompilerr_server::data::model::recomp_job::RecompJob;
use recompilerr_server::data::model::storage_backend_mode::StorageBackendMode;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::data::model::trash_use::TrashUse;
use recompilerr_server::data::model::upload_session::{
    IncrementalSha256, UploadFinalizationState, UploadSession, UPLOAD_ABANDONED_TTL,
    UPLOAD_COMPLETED_CACHE_TTL, UPLOAD_IDLE_LIMIT,
};
use recompilerr_server::data::repo::artifact_repository_impl::ArtifactRepositoryImpl;
use recompilerr_server::data::repo::game_repository::{GameChange, GameRepository};
use recompilerr_server::data::repo::repo_error::RepoError;
use recompilerr_server::data::repo::settings_repository_impl::SettingsRepositoryImpl;
use recompilerr_server::data::repo::user_repository_impl::UserRepositoryImpl;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::builder::work_cleaner::clean_on_startup;
use recompilerr_server::engine::cloud::cloud_storage_provider::CloudStorageProvider;
use recompilerr_server::engine::cloud::cloud_storage_registry::CloudStorageRegistry;
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use recompilerr_server::engine::storage::storage_scope::StorageScope;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tempfile::TempDir;
use tokio::sync::{watch, Mutex, Semaphore};
use tower::ServiceExt;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

use fakes::fake_ai_provider::FakeAiProvider;
use fakes::fake_build_runner::FakeBuildRunner;
use fakes::fake_cloud_provider::FakeCloudStorageProvider;
use fakes::fake_game_repository::FakeGameRepository;
use fakes::sample_game::sample_game;

const ADMIN_PASSWORD: &str = "SamplePassword123!";
const ZIP_PASSWORD: &str = "SampleZip99!";

/// Wraps `FakeGameRepository` with optional `create` gating and failure injection.
struct InterceptingGameRepo {
    inner: FakeGameRepository,
    create_calls: AtomicUsize,
    entered_create: Semaphore,
    release_create: Semaphore,
    pause_next_create: AtomicBool,
    fail_next_create: AtomicBool,
    commit_then_fail_next_create: AtomicBool,
    create_attempted: AtomicBool,
    fail_find_after_create: AtomicUsize,
    entered_update: Semaphore,
    release_update: Semaphore,
    pause_next_update: AtomicBool,
    fail_next_update: AtomicBool,
    panic_next_update: AtomicBool,
}

impl InterceptingGameRepo {
    fn new() -> Self {
        Self {
            inner: FakeGameRepository::new(),
            create_calls: AtomicUsize::new(0),
            entered_create: Semaphore::new(0),
            release_create: Semaphore::new(0),
            pause_next_create: AtomicBool::new(false),
            fail_next_create: AtomicBool::new(false),
            commit_then_fail_next_create: AtomicBool::new(false),
            create_attempted: AtomicBool::new(false),
            fail_find_after_create: AtomicUsize::new(0),
            entered_update: Semaphore::new(0),
            release_update: Semaphore::new(0),
            pause_next_update: AtomicBool::new(false),
            fail_next_update: AtomicBool::new(false),
            panic_next_update: AtomicBool::new(false),
        }
    }

    fn pause_next_create(&self) {
        self.pause_next_create.store(true, Ordering::SeqCst);
    }

    fn fail_next_create(&self) {
        self.fail_next_create.store(true, Ordering::SeqCst);
    }

    fn commit_then_fail_next_create(&self) {
        self.commit_then_fail_next_create.store(true, Ordering::SeqCst);
    }

    fn fail_next_finds_after_create(&self, count: usize) {
        self.create_attempted.store(false, Ordering::SeqCst);
        self.fail_find_after_create.store(count, Ordering::SeqCst);
    }

    fn release_create(&self) {
        self.release_create.add_permits(1);
    }

    fn create_calls(&self) -> usize {
        self.create_calls.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl GameRepository for InterceptingGameRepo {
    async fn list(
        &self,
        console: Option<ConsoleId>,
        status_filter: Option<&str>,
        query: Option<&str>,
        sort: Option<&str>,
    ) -> Result<Vec<Game>, RepoError> {
        self.inner.list(console, status_filter, query, sort).await
    }

    async fn find_by_id(&self, id: &str) -> Result<Option<Game>, RepoError> {
        if self.create_attempted.load(Ordering::SeqCst) {
            let remaining = self.fail_find_after_create.load(Ordering::SeqCst);
            if remaining > 0
                && self
                    .fail_find_after_create
                    .compare_exchange(remaining, remaining - 1, Ordering::SeqCst, Ordering::SeqCst)
                    .is_ok()
            {
                return Err(RepoError::Busy("simulated lookup lock".to_string()));
            }
        }
        self.inner.find_by_id(id).await
    }

    async fn upsert(&self, game: &Game) -> Result<Game, RepoError> {
        self.inner.upsert(game).await
    }

    async fn create(&self, game: &Game) -> Result<Option<Game>, RepoError> {
        self.create_calls.fetch_add(1, Ordering::SeqCst);
        self.create_attempted.store(true, Ordering::SeqCst);
        if self.pause_next_create.swap(false, Ordering::SeqCst) {
            self.entered_create.add_permits(1);
            self.release_create.acquire().await.unwrap().forget();
        }
        if self.commit_then_fail_next_create.swap(false, Ordering::SeqCst) {
            let _ = self.inner.create(game).await?;
            return Err(RepoError::Busy("simulated post-commit failure".to_string()));
        }
        if self.fail_next_create.swap(false, Ordering::SeqCst) {
            return Err(RepoError::Busy("simulated database lock".to_string()));
        }
        self.inner.create(game).await
    }

    async fn update(
        &self,
        id: &str,
        change: &mut GameChange<'_>,
    ) -> Result<Option<Game>, RepoError> {
        // The first update after an upload is the start of its discovery
        if self.pause_next_update.swap(false, Ordering::SeqCst) {
            self.entered_update.add_permits(1);
            self.release_update.acquire().await.unwrap().forget();
        }
        if self.panic_next_update.swap(false, Ordering::SeqCst) {
            panic!("simulated panic while the discovery starts");
        }
        if self.fail_next_update.swap(false, Ordering::SeqCst) {
            return Err(RepoError::Busy("simulated database lock".to_string()));
        }
        self.inner.update(id, change).await
    }

    async fn delete_build(
        &self,
        id: &str,
        build_id: &str,
        change: &mut GameChange<'_>,
    ) -> Result<Option<Game>, RepoError> {
        self.inner.delete_build(id, build_id, change).await
    }

    async fn append_build_progress(
        &self,
        id: &str,
        update: &BuildProgressUpdate,
    ) -> Result<bool, RepoError> {
        self.inner.append_build_progress(id, update).await
    }

    async fn delete(&self, id: &str) -> Result<Option<Game>, RepoError> {
        self.inner.delete(id).await
    }

    async fn uses_rom(&self, rom_path: &str) -> Result<bool, RepoError> {
        self.inner.uses_rom(rom_path).await
    }

    async fn count_encrypted_games(&self, uri_prefix: &str) -> Result<u64, RepoError> {
        self.inner.count_encrypted_games(uri_prefix).await
    }

    async fn list_jobs(&self) -> Result<Vec<RecompJob>, RepoError> {
        self.inner.list_jobs().await
    }

    async fn save_job(
        &self,
        game_id: &str,
        force: bool,
        targets: Option<&[TargetOs]>,
        gpu_vendor: Option<GpuVendor>,
        requested_by_user_id: Option<&str>,
    ) -> Result<(), RepoError> {
        self.inner
            .save_job(game_id, force, targets, gpu_vendor, requested_by_user_id)
            .await
    }

    async fn mark_job_started(&self, game_id: &str) -> Result<(), RepoError> {
        self.inner.mark_job_started(game_id).await
    }

    async fn delete_job(&self, game_id: &str) -> Result<(), RepoError> {
        self.inner.delete_job(game_id).await
    }
}

struct Lab {
    _tmp: TempDir,
    state: AppState,
    app: Router,
    games: Arc<InterceptingGameRepo>,
    drive: Arc<FakeCloudStorageProvider>,
    admin: String,
}

impl Lab {
    async fn new(mode: StorageBackendMode) -> Self {
        let tmp = TempDir::new().unwrap();
        let config = Arc::new(ServerConfig::for_temp_dir(tmp.path(), true).unwrap());
        let pool = init_database(&config.db_path()).await.unwrap();
        let games = Arc::new(InterceptingGameRepo::new());
        let drive = Arc::new(FakeCloudStorageProvider::new());
        let state = AppState::from_parts_with_cloud(
            config,
            Arc::new(UserRepositoryImpl::new(pool.clone())),
            Arc::clone(&games) as Arc<dyn GameRepository>,
            Arc::new(ArtifactRepositoryImpl::new(pool.clone())),
            Arc::new(SettingsRepositoryImpl::new(pool)),
            Arc::new(ConsoleRegistry::new_default()),
            Arc::new(CloudStorageRegistry::with_providers(vec![
                Arc::clone(&drive) as Arc<dyn CloudStorageProvider>
            ])),
            Arc::new(FakeAiProvider::not_found()),
            Arc::new(FakeBuildRunner::succeeding()),
        );
        let cloud = CloudConfig {
            storage_backend: mode,
            connected: true,
            account_email: Some("admin@example.com".to_string()),
            client_id: Some("fake-client-id".to_string()),
            client_secret_raw: Some("fake-secret".to_string()),
            refresh_token_raw: Some("fake-refresh".to_string()),
            zip_password_raw: Some(ZIP_PASSWORD.to_string()),
            ..Default::default()
        };
        state
            .settings_repo
            .save_settings(&AppSettings {
                cloud,
                ..Default::default()
            })
            .await
            .unwrap();

        let app = build_router(state.clone());
        let mut lab = Self {
            _tmp: tmp,
            state,
            app,
            games,
            drive,
            admin: String::new(),
        };
        let setup = json!({ "username": "admin", "password": ADMIN_PASSWORD });
        let (st, body) = lab.send_json(Method::POST, "/api/v1/auth/setup", setup).await;
        assert_eq!(st, StatusCode::CREATED, "{body}");
        lab.admin = body["token"].as_str().unwrap().to_string();
        lab
    }

    async fn send_json(&self, method: Method, uri: &str, body: Value) -> (StatusCode, Value) {
        let bytes = if body.is_null() {
            Vec::new()
        } else {
            body.to_string().into_bytes()
        };
        self.send_raw(method, uri, "application/json", None, bytes)
            .await
    }

    async fn send_raw(
        &self,
        method: Method,
        uri: &str,
        content_type: &str,
        chunk_offset: Option<u64>,
        body: Vec<u8>,
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", content_type);
        if !self.admin.is_empty() {
            builder = builder.header("authorization", format!("Bearer {}", self.admin));
        }
        if let Some(offset) = chunk_offset {
            builder = builder.header("x-chunk-offset", offset.to_string());
        }
        let req = builder.body(Body::from(body)).unwrap();
        let resp = self.app.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn create_upload(&self, file_name: &str, total_bytes: usize, game_name: &str) -> String {
        self.create_upload_with(file_name, total_bytes, game_name, false).await
    }

    async fn create_upload_with(
        &self,
        file_name: &str,
        total_bytes: usize,
        game_name: &str,
        auto_recompile: bool,
    ) -> String {
        let body = json!({
            "file_name": file_name,
            "total_bytes": total_bytes,
            "console_id": "switch",
            "game_name": game_name,
            "auto_recompile": auto_recompile,
        });
        let (st, resp) = self.send_json(Method::POST, "/api/v1/uploads", body).await;
        assert_eq!(st, StatusCode::CREATED, "{resp}");
        resp["id"].as_str().unwrap().to_string()
    }

    async fn send_chunk(&self, upload_id: &str, offset: u64, data: Vec<u8>) -> StatusCode {
        self.send_raw(
            Method::PATCH,
            &format!("/api/v1/uploads/{upload_id}"),
            "application/octet-stream",
            Some(offset),
            data,
        )
        .await
        .0
    }

    async fn complete(&self, upload_id: &str) -> (StatusCode, Value) {
        let uri = format!("/api/v1/uploads/{upload_id}/complete");
        self.send_json(Method::POST, &uri, Value::Null).await
    }

    async fn cancel(&self, upload_id: &str) -> (StatusCode, Value) {
        let uri = format!("/api/v1/uploads/{upload_id}");
        self.send_json(Method::DELETE, &uri, Value::Null).await
    }

    async fn switch_to(&self, mode: &str) -> StatusCode {
        let body = json!({ "cloud_storage_backend": mode });
        self.send_json(Method::PUT, "/api/v1/settings", body).await.0
    }

    /// An upload that has all its data and is ready for `/complete`.
    async fn full_upload(&self, file_name: &str, title: &str, auto_recompile: bool) -> String {
        let rom = sample_switch_zip("010093801237C000/exefs/main.nso", title.as_bytes());
        let id = self
            .create_upload_with(file_name, rom.len(), title, auto_recompile)
            .await;
        assert_eq!(self.send_chunk(&id, 0, rom).await, StatusCode::OK);
        id
    }

    /// An upload whose `/complete` failed without knowing if the game was saved. The database fails
    /// `more_failures` lookups more after that.
    async fn unconfirmed_upload(
        &self,
        title: &str,
        saved: bool,
        auto_recompile: bool,
        more_failures: usize,
    ) -> String {
        let id = self.full_upload("Unconfirmed.zip", title, auto_recompile).await;
        if saved {
            self.games.commit_then_fail_next_create();
        } else {
            self.games.fail_next_create();
        }
        self.games
            .fail_next_finds_after_create(LOOKUPS_PER_ATTEMPT + more_failures);
        let (status, body) = self.complete(&id).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
        assert!(self.session(&id).await.unwrap().pending_commit.is_some());
        id
    }

    async fn session(&self, upload_id: &str) -> Option<UploadSession> {
        self.state.upload_sessions.read().await.get(upload_id).cloned()
    }

    fn rom_files(&self) -> Vec<String> {
        dir_file_names(&self.state.config.roms_dir.join("switch"))
    }

    fn upload_files(&self) -> Vec<String> {
        dir_file_names(&self.state.config.uploads_dir())
    }
}

/// The first lookup of a game and its 3 retries.
const LOOKUPS_PER_ATTEMPT: usize = 4;

fn ingest_logs(game: &Value) -> String {
    let logs = game["logs"].as_array().unwrap();
    let lines: Vec<_> = logs.iter().map(|l| l["msg"].as_str().unwrap()).collect();
    lines.join("\n")
}

fn sample_switch_zip(entry: &str, payload: &[u8]) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zip = ZipWriter::new(&mut cursor);
        zip.start_file(entry, SimpleFileOptions::default()).unwrap();
        zip.write_all(payload).unwrap();
        zip.finish().unwrap();
    }
    cursor.into_inner()
}

fn dir_file_names(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    names.sort();
    names
}

fn make_session(
    id: &str,
    temp_path: PathBuf,
    last_activity: Instant,
    finalization: UploadFinalizationState,
) -> UploadSession {
    UploadSession {
        id: id.to_string(),
        file_name: format!("{id}.zip"),
        game_name: None,
        console_id: ConsoleId::Switch.into(),
        awaits_console: false,
        uploaded_bytes: 10,
        total_bytes: 10,
        chunk_size: 16,
        auto_recompile: false,
        temp_path: temp_path.to_string_lossy().to_string(),
        created_at: "2026-01-01T00:00:00Z".to_string(),
        storage_scope: StorageScope::Local,
        last_activity,
        chunk_lock: Arc::new(Mutex::new(())),
        incremental_sha256: Some(IncrementalSha256::new()),
        finalization,
        pending_commit: None,
        space: None,
    }
}

#[tokio::test]
async fn test_complete_upload_survives_dropped_http_future() {
    let lab = Lab::new(StorageBackendMode::Local).await;
    let rom = sample_switch_zip("010093801237C000/exefs/main.nso", b"NSO0payload-cancel");
    let upload_id = lab.create_upload("Cancel_Safe.zip", rom.len(), "Cancel Safe").await;
    assert_eq!(lab.send_chunk(&upload_id, 0, rom).await, StatusCode::OK);

    lab.games.pause_next_create();
    let app = lab.app.clone();
    let token = lab.admin.clone();
    let complete_uri = format!("/api/v1/uploads/{upload_id}/complete");
    let req = Request::builder()
        .method(Method::POST)
        .uri(&complete_uri)
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let http_task = tokio::spawn(async move { app.oneshot(req).await });

    // Wait until the detached task is mid-create, then drop the HTTP request future.
    lab.games.entered_create.acquire().await.unwrap().forget();
    http_task.abort();
    let _ = http_task.await;

    {
        let sessions = lab.state.upload_sessions.read().await;
        let session = sessions.get(&upload_id).expect("session must stay alive");
        assert!(matches!(
            session.finalization,
            UploadFinalizationState::Completing(_)
        ));
        assert!(session.is_in_progress(Instant::now()));
    }

    // Mutating, canceling, or switching storage mode must all be rejected while finalizing.
    let (patch_st, patch_body) = lab
        .send_raw(
            Method::PATCH,
            &format!("/api/v1/uploads/{upload_id}"),
            "application/octet-stream",
            Some(0),
            b"x".to_vec(),
        )
        .await;
    assert_eq!(patch_st, StatusCode::CONFLICT, "{patch_body}");
    assert_eq!(patch_body["code"], "upload_already_completing");

    let (del_st, del_body) = lab
        .send_json(
            Method::DELETE,
            &format!("/api/v1/uploads/{upload_id}"),
            Value::Null,
        )
        .await;
    assert_eq!(del_st, StatusCode::CONFLICT, "{del_body}");
    assert_eq!(del_body["code"], "upload_already_completing");

    let (sw_st, sw_body) = lab
        .send_json(
            Method::PUT,
            "/api/v1/settings",
            json!({ "cloud_storage_backend": "cloud" }),
        )
        .await;
    assert_eq!(sw_st, StatusCode::CONFLICT, "{sw_body}");

    // Release finalization and retry `/complete`; it returns 201 Created with the same game.
    lab.games.release_create();
    let (retry_st, game) = lab
        .send_json(Method::POST, &complete_uri, Value::Null)
        .await;
    assert_eq!(retry_st, StatusCode::CREATED, "{game}");
    assert_eq!(game["id"], "cancel-safe");
    assert_eq!(lab.games.create_calls(), 1);
    assert_eq!(
        lab.games.list(None, None, None, None).await.unwrap().len(),
        1
    );

    let stored = lab
        .games
        .find_by_id("cancel-safe")
        .await
        .unwrap()
        .expect("stored game must exist");
    let rom_path = PathBuf::from(stored.rom_path.expect("local game must have rom_path"));
    assert!(rom_path.exists());
    assert!(dir_file_names(&lab.state.config.uploads_dir()).is_empty());
    let switch_files = dir_file_names(&lab.state.config.roms_dir.join("switch"));
    assert_eq!(switch_files.len(), 1);
    assert!(!switch_files[0].ends_with(".part"));

    // Completed cache entries accept no more chunks and never block storage switches.
    {
        let sessions = lab.state.upload_sessions.read().await;
        let session = sessions.get(&upload_id).unwrap();
        assert!(matches!(
            session.finalization,
            UploadFinalizationState::Completed { .. }
        ));
        assert!(!session.is_in_progress(Instant::now()));
    }
    let (patch_done_st, patch_done_body) = lab
        .send_raw(
            Method::PATCH,
            &format!("/api/v1/uploads/{upload_id}"),
            "application/octet-stream",
            Some(0),
            b"x".to_vec(),
        )
        .await;
    assert_eq!(patch_done_st, StatusCode::CONFLICT, "{patch_done_body}");
    assert_eq!(patch_done_body["code"], "upload_already_completed");

    // Once the detached task drops its `StorageWork`, switching storage succeeds.
    let mut switched = false;
    for _ in 0..50 {
        let (st, _) = lab
            .send_json(
                Method::PUT,
                "/api/v1/settings",
                json!({ "cloud_storage_backend": "cloud" }),
            )
            .await;
        if st == StatusCode::OK {
            switched = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(switched, "completed upload must not block storage mode switch");

    // Deleting a completed upload only evicts its cached result; the finalized ROM stays intact.
    let (del_done_st, _) = lab
        .send_json(
            Method::DELETE,
            &format!("/api/v1/uploads/{upload_id}"),
            Value::Null,
        )
        .await;
    assert_eq!(del_done_st, StatusCode::OK);
    assert!(!lab.state.upload_sessions.read().await.contains_key(&upload_id));
    assert!(rom_path.exists());
}

#[tokio::test]
async fn test_concurrent_complete_upload_is_idempotent() {
    let lab = Lab::new(StorageBackendMode::Local).await;
    let rom = sample_switch_zip("010093801237C000/exefs/main.nso", b"NSO0payload-concurrent");
    let upload_id = lab
        .create_upload("Concurrent_Game.zip", rom.len(), "Concurrent Game")
        .await;
    assert_eq!(lab.send_chunk(&upload_id, 0, rom).await, StatusCode::OK);

    lab.games.pause_next_create();
    let complete_uri = format!("/api/v1/uploads/{upload_id}/complete");

    let mut handles = Vec::new();
    for i in 0..3 {
        let app = lab.app.clone();
        let token = lab.admin.clone();
        let uri = complete_uri.clone();
        handles.push(tokio::spawn(async move {
            let req = Request::builder()
                .method(Method::POST)
                .uri(&uri)
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap();
            let resp = app.oneshot(req).await.unwrap();
            let status = resp.status();
            let bytes = resp.into_body().collect().await.unwrap().to_bytes();
            let body: Value = serde_json::from_slice(&bytes).unwrap();
            (i, status, body)
        }));
    }

    lab.games.entered_create.acquire().await.unwrap().forget();
    tokio::time::sleep(Duration::from_millis(50)).await;
    lab.games.release_create();

    let mut game_ids = Vec::new();
    for handle in handles {
        let (_, status, body) = handle.await.unwrap();
        assert_eq!(status, StatusCode::CREATED, "{body}");
        game_ids.push(body["id"].as_str().unwrap().to_string());
    }
    assert_eq!(game_ids, vec!["concurrent-game"; 3]);
    assert_eq!(lab.games.create_calls(), 1);
    assert_eq!(
        lab.games.list(None, None, None, None).await.unwrap().len(),
        1
    );
}

#[tokio::test]
async fn test_incremental_sha256_sequential_vs_rewound_ingest_log() {
    let lab = Lab::new(StorageBackendMode::Local).await;

    // Sequential multi-chunk upload includes the exact SHA-256 prefix.
    let rom_seq = sample_switch_zip("010093801237C000/exefs/main.nso", b"NSO0sequential-data");
    let expected_prefix = hex::encode(Sha256::digest(&rom_seq))[..12].to_string();
    let split = rom_seq.len() / 2;
    let seq_id = lab
        .create_upload("Sequential.zip", rom_seq.len(), "Sequential Game")
        .await;
    assert_eq!(
        lab.send_chunk(&seq_id, 0, rom_seq[..split].to_vec()).await,
        StatusCode::OK
    );
    assert_eq!(
        lab.send_chunk(&seq_id, split as u64, rom_seq[split..].to_vec())
            .await,
        StatusCode::OK
    );
    let (st, seq_game) = lab
        .send_json(
            Method::POST,
            &format!("/api/v1/uploads/{seq_id}/complete"),
            Value::Null,
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{seq_game}");
    let seq_log = seq_game["logs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["msg"].as_str().unwrap())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        seq_log.contains(&format!("SHA-256 {expected_prefix}...")),
        "expected SHA-256 prefix in log, got: {seq_log}"
    );

    // Rewound chunk upload invalidates incremental SHA-256 and omits the snippet from logs.
    let rom_rw = sample_switch_zip("010093801237C001/exefs/main.nso", b"NSO0rewound-data");
    let rw_split = rom_rw.len() / 2;
    let rw_id = lab
        .create_upload("Rewound.zip", rom_rw.len(), "Rewound Game")
        .await;
    assert_eq!(
        lab.send_chunk(&rw_id, 0, rom_rw[..rw_split].to_vec()).await,
        StatusCode::OK
    );
    // Rewind to offset 0 before sending the second half.
    assert_eq!(
        lab.send_chunk(&rw_id, 0, rom_rw[..rw_split].to_vec()).await,
        StatusCode::OK
    );
    assert_eq!(
        lab.send_chunk(&rw_id, rw_split as u64, rom_rw[rw_split..].to_vec())
            .await,
        StatusCode::OK
    );
    let (st, rw_game) = lab
        .send_json(
            Method::POST,
            &format!("/api/v1/uploads/{rw_id}/complete"),
            Value::Null,
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{rw_game}");
    let rw_log = rw_game["logs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["msg"].as_str().unwrap())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(rw_log.contains("[Ingest] Stored Rewound.zip"), "{rw_log}");
    assert!(!rw_log.contains("SHA-256"), "rewound log must omit SHA-256: {rw_log}");
}

#[tokio::test]
async fn test_cloud_upload_failure_leaves_no_encrypted_temp_and_retries_cleanly() {
    let lab = Lab::new(StorageBackendMode::Cloud).await;
    let rom = sample_switch_zip("010093801237C000/exefs/main.nso", b"NSO0cloud-retry");
    let upload_id = lab
        .create_upload("Cloud_Retry.zip", rom.len(), "Cloud Retry")
        .await;
    assert_eq!(lab.send_chunk(&upload_id, 0, rom).await, StatusCode::OK);

    lab.drive.fail_uploads(true);
    let complete_uri = format!("/api/v1/uploads/{upload_id}/complete");
    let (st, body) = lab
        .send_json(Method::POST, &complete_uri, Value::Null)
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["code"], "cloud_provider_error");

    let uploads_after_fail = dir_file_names(&lab.state.config.uploads_dir());
    assert!(
        !uploads_after_fail
            .iter()
            .any(|n| n.starts_with("cloud_upload_enc_")),
        "encrypted temp leaked: {uploads_after_fail:?}"
    );
    assert_eq!(uploads_after_fail, vec![format!("{upload_id}.part")]);
    assert_eq!(
        lab.games.list(None, None, None, None).await.unwrap().len(),
        0
    );

    lab.drive.fail_uploads(false);
    let (retry_st, game) = lab
        .send_json(Method::POST, &complete_uri, Value::Null)
        .await;
    assert_eq!(retry_st, StatusCode::CREATED, "{game}");
    assert_eq!(lab.drive.uploaded_count(), 1);
    assert!(dir_file_names(&lab.state.config.uploads_dir()).is_empty());
    assert!(dir_file_names(&lab.state.config.roms_dir).is_empty());
}

/// Two games with the same title, where the second one is saved after the first one chose its ID.
#[tokio::test]
async fn test_an_upload_never_replaces_a_game_that_took_its_id() {
    for (mode, other_file) in [
        (StorageBackendMode::Local, "Other.zip"),
        (StorageBackendMode::Local, "Same.zip"),
        (StorageBackendMode::Cloud, "Other.zip"),
    ] {
        let lab = Lab::new(mode).await;
        let first = lab.full_upload("Same.zip", "Same Title", false).await;
        let rom = sample_switch_zip("010093801237C000/exefs/main.nso", b"another dump");
        let second = lab.create_upload(other_file, rom.len(), "Same Title").await;
        assert_eq!(lab.send_chunk(&second, 0, rom).await, StatusCode::OK);

        lab.games.pause_next_create();
        let complete_second = async {
            lab.games.entered_create.acquire().await.unwrap().forget();
            let completed = lab.complete(&second).await;
            lab.games.release_create();
            completed
        };
        let (first, second) = tokio::join!(lab.complete(&first), complete_second);
        let ids = [&first, &second].map(|(status, game)| {
            assert_eq!(*status, StatusCode::CREATED, "{game}");
            game["id"].as_str().unwrap().to_string()
        });
        assert!(ids.iter().any(|id| id == "same-title") && ids[0] != ids[1], "{ids:?}");
        assert!(ids.iter().all(|id| id == "same-title" || id.starts_with("same-title-")), "{ids:?}");
        assert_own_roms(&lab, &ids, ["Same Title", "another dump"]).await;
    }
}

/// Also with the same file name, which is the one of the local ROM.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_uploads_that_end_at_once_get_their_own_game() {
    for mode in [StorageBackendMode::Local, StorageBackendMode::Cloud] {
        let lab = Lab::new(mode).await;
        let contents: [String; 8] = std::array::from_fn(|i| format!("dump number {i}"));
        let mut uploads = Vec::new();
        for content in &contents {
            let rom = sample_switch_zip("010093801237C000/exefs/main.nso", content.as_bytes());
            let id = lab.create_upload("Same.zip", rom.len(), "Same Title").await;
            assert_eq!(lab.send_chunk(&id, 0, rom).await, StatusCode::OK);
            uploads.push(id);
        }
        let answers = futures::future::join_all(uploads.iter().map(|id| lab.complete(id))).await;
        let ids: Vec<String> = answers
            .into_iter()
            .map(|(status, game)| {
                assert_eq!(status, StatusCode::CREATED, "{game}");
                game["id"].as_str().unwrap().to_string()
            })
            .collect();
        let ids: [String; 8] = ids.try_into().unwrap();
        assert_own_roms(&lab, &ids, contents.each_ref().map(String::as_str)).await;
    }
}

/// The database fails, and the ID now is of another game: that one is not the result of this upload.
#[tokio::test]
async fn test_a_failed_save_is_not_taken_for_the_game_of_another_upload() {
    let lab = Lab::new(StorageBackendMode::Local).await;
    let upload = lab.full_upload("Own.zip", "Same Title", false).await;
    lab.games.pause_next_create();
    lab.games.fail_next_create();
    let take_id = async {
        lab.games.entered_create.acquire().await.unwrap().forget();
        let other = Game { rom_path: Some("/other.zip".to_string()), ..sample_game("same-title") };
        lab.games.upsert(&other).await.unwrap();
        lab.games.release_create();
    };
    let ((status, body), ()) = tokio::join!(lab.complete(&upload), take_id);
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(lab.rom_files(), [""; 0]);

    let (status, game) = lab.complete(&upload).await;
    assert_eq!(status, StatusCode::CREATED, "{game}");
    assert_own_roms(&lab, &[game["id"].as_str().unwrap().to_string()], ["Same Title"]).await;
}

#[tokio::test]
async fn test_an_import_from_google_drive_finds_its_console_or_stores_nothing() {
    let lab = Lab::new(StorageBackendMode::Cloud).await;
    for (file, entry) in
        [("known", "04000000DEAD0000/exefs/main"), ("unknown", "game.bin"), ("notes", "notes.txt")]
    {
        lab.drive.seed_file(file, &format!("{file}.zip"), "user", sample_switch_zip(entry, b"dump"));
    }
    let files = lab.drive.files.lock().unwrap().len();
    let import = async |file: &str, console: &str| {
        let body = json!({ "file_id": file, "file_name": "dump.zip", "console_id": console });
        lab.send_json(Method::POST, "/api/v1/cloud/import-rom", body).await
    };
    for (file, console, code) in [
        ("unknown", "auto", "console_undetermined"),
        ("notes", "auto", "zip_without_game"),
        ("notes", "switch", "zip_without_game"),
    ] {
        assert_eq!(import(file, console).await.1["code"], code, "{file} {console}");
    }
    assert_eq!((lab.drive.files.lock().unwrap().len(), lab.upload_files().len()), (files, 0));

    let (status, game) = import("known", "auto").await;
    assert_eq!((status, &game["console_id"]), (StatusCode::CREATED, &json!("switch2")), "{game}");
}

#[tokio::test]
async fn test_an_import_from_google_drive_never_replaces_a_game_that_took_its_id() {
    let lab = Lab::new(StorageBackendMode::Cloud).await;
    for (file, content) in [("first", "one dump"), ("second", "another dump")] {
        let rom = sample_switch_zip("010093801237C000/exefs/main.nso", content.as_bytes());
        lab.drive.seed_file(file, &format!("{file}.zip"), "user", rom);
    }
    let import = async |file: &str| {
        let body = json!({
            "file_id": file, "file_name": format!("{file}.zip"), "console_id": "switch", "game_name": "Same Title",
        });
        let (status, game) = lab.send_json(Method::POST, "/api/v1/cloud/import-rom", body).await;
        assert_eq!(status, StatusCode::CREATED, "{game}");
        game["id"].as_str().unwrap().to_string()
    };
    lab.games.pause_next_create();
    let import_second = async {
        lab.games.entered_create.acquire().await.unwrap().forget();
        let id = import("second").await;
        lab.games.release_create();
        id
    };
    let (first, second) = tokio::join!(import("first"), import_second);
    assert_eq!(second, "same-title");
    assert_own_roms(&lab, &[first, second], ["one dump", "another dump"]).await;
}

/// The games are only these, and each one has its own ROM, with its own content.
async fn assert_own_roms<const N: usize>(lab: &Lab, ids: &[String; N], contents: [&str; N]) {
    let mut roms = std::collections::HashSet::new();
    for (id, content) in ids.iter().zip(contents) {
        let game = lab.games.find_by_id(id).await.unwrap().unwrap();
        let rom_path = game.rom_path.unwrap();
        let rom = match rom_path.strip_prefix("cloud://google_drive/") {
            Some(file) => lab.drive.get_bytes(file).unwrap(),
            None => std::fs::read(&rom_path).unwrap(),
        };
        let mut zip = zip::ZipArchive::new(Cursor::new(rom)).unwrap();
        let mut found = String::new();
        let password = game.rom_encrypted.then_some(ZIP_PASSWORD);
        let mut entry = match password {
            Some(password) => zip.by_index_decrypt(0, password.as_bytes()).unwrap(),
            None => zip.by_index(0).unwrap(),
        };
        std::io::Read::read_to_string(&mut entry, &mut found).unwrap();
        assert_eq!(found, content, "{id}");
        assert!(roms.insert(rom_path), "two games have the same ROM");
    }
}

#[tokio::test]
async fn test_local_create_failure_rolls_back_rom_and_allows_retry() {
    let lab = Lab::new(StorageBackendMode::Local).await;
    let rom = sample_switch_zip("010093801237C000/exefs/main.nso", b"NSO0create-rollback");
    let upload_id = lab
        .create_upload("Rollback_Game.zip", rom.len(), "Rollback Game")
        .await;
    assert_eq!(lab.send_chunk(&upload_id, 0, rom).await, StatusCode::OK);

    lab.games.fail_next_create();
    let complete_uri = format!("/api/v1/uploads/{upload_id}/complete");
    let (st, body) = lab
        .send_json(Method::POST, &complete_uri, Value::Null)
        .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(body["code"], "database_busy");

    assert!(dir_file_names(&lab.state.config.roms_dir.join("switch")).is_empty());
    assert_eq!(
        dir_file_names(&lab.state.config.uploads_dir()),
        vec![format!("{upload_id}.part")]
    );
    {
        let sessions = lab.state.upload_sessions.read().await;
        assert!(matches!(
            sessions.get(&upload_id).unwrap().finalization,
            UploadFinalizationState::Idle
        ));
    }

    let (retry_st, game) = lab
        .send_json(Method::POST, &complete_uri, Value::Null)
        .await;
    assert_eq!(retry_st, StatusCode::CREATED, "{game}");
    assert_eq!(
        dir_file_names(&lab.state.config.roms_dir.join("switch")).len(),
        1
    );
    assert!(dir_file_names(&lab.state.config.uploads_dir()).is_empty());
}

#[tokio::test]
async fn test_sweep_expired_uploads_respects_active_and_completing_sessions() {
    let tmp = TempDir::new().unwrap();
    let uploads_dir = tmp.path().join("uploads");
    let roms_dir = tmp.path().join("roms");
    std::fs::create_dir_all(&uploads_dir).unwrap();
    std::fs::create_dir_all(&roms_dir).unwrap();

    let now = Instant::now();
    let old_wall = SystemTime::now() - (UPLOAD_ABANDONED_TTL + Duration::from_secs(60));

    let write_file = |path: &Path, backdate: bool| {
        let mut f = std::fs::File::create(path).unwrap();
        f.write_all(b"data").unwrap();
        if backdate {
            f.set_modified(old_wall).unwrap();
        }
    };

    let active_part = uploads_dir.join("up-active.part");
    let abandoned_part = uploads_dir.join("up-abandoned.part");
    let completing_part = uploads_dir.join("up-completing.part");
    let orphan_enc_old = uploads_dir.join("cloud_upload_enc_dead.zip");
    let orphan_part_old = uploads_dir.join("up-orphan.part");
    let orphan_enc_fresh = uploads_dir.join("cloud_upload_enc_fresh.zip");
    let unrelated_old = uploads_dir.join("other.txt");
    let finalized_rom = roms_dir.join("finalized.zip");

    write_file(&active_part, false);
    write_file(&abandoned_part, false);
    write_file(&completing_part, true);
    write_file(&orphan_enc_old, true);
    write_file(&orphan_part_old, true);
    write_file(&orphan_enc_fresh, false);
    write_file(&unrelated_old, true);
    write_file(&finalized_rom, true);

    let (_tx, rx) = watch::channel(None);
    let sessions = tokio::sync::RwLock::new(std::collections::HashMap::from([
        (
            "up-active".to_string(),
            make_session(
                "up-active",
                active_part.clone(),
                now - Duration::from_secs(5 * 60),
                UploadFinalizationState::Idle,
            ),
        ),
        (
            "up-abandoned".to_string(),
            make_session(
                "up-abandoned",
                abandoned_part.clone(),
                now - (UPLOAD_ABANDONED_TTL + Duration::from_secs(60)),
                UploadFinalizationState::Idle,
            ),
        ),
        (
            "up-completing".to_string(),
            make_session(
                "up-completing",
                completing_part.clone(),
                now - (UPLOAD_ABANDONED_TTL + Duration::from_secs(3600)),
                UploadFinalizationState::Completing(rx),
            ),
        ),
        (
            "up-done-fresh".to_string(),
            make_session(
                "up-done-fresh",
                uploads_dir.join("up-done-fresh.part"),
                now - Duration::from_secs(60),
                UploadFinalizationState::Completed {
                    game: Box::new(sample_game("fresh")),
                    completed_at: now - Duration::from_secs(60),
                },
            ),
        ),
        (
            "up-done-stale".to_string(),
            make_session(
                "up-done-stale",
                finalized_rom.clone(),
                now - (UPLOAD_COMPLETED_CACHE_TTL + Duration::from_secs(60)),
                UploadFinalizationState::Completed {
                    game: Box::new(sample_game("stale")),
                    completed_at: now - (UPLOAD_COMPLETED_CACHE_TTL + Duration::from_secs(60)),
                },
            ),
        ),
    ]));

    sweep_expired_uploads(
        &sessions,
        &uploads_dir,
        now,
        UPLOAD_ABANDONED_TTL,
        UPLOAD_COMPLETED_CACHE_TTL,
    )
    .await;

    let remaining = sessions.read().await;
    assert!(remaining.contains_key("up-active"));
    assert!(remaining.contains_key("up-completing"));
    assert!(remaining.contains_key("up-done-fresh"));
    assert!(!remaining.contains_key("up-abandoned"));
    assert!(!remaining.contains_key("up-done-stale"));
    drop(remaining);

    assert_eq!(
        dir_file_names(&uploads_dir),
        vec![
            "cloud_upload_enc_fresh.zip",
            "other.txt",
            "up-active.part",
            "up-completing.part",
        ]
    );
    assert!(finalized_rom.exists());
}

#[test]
fn test_clean_on_startup_removes_rom_part_files_only() {
    let tmp = TempDir::new().unwrap();
    let config = ServerConfig::for_temp_dir(tmp.path(), false).unwrap();
    let switch_dir = config.roms_dir.join("switch");
    let other_console_dir = config.roms_dir.join("n64");
    std::fs::create_dir_all(&switch_dir).unwrap();
    std::fs::create_dir_all(&other_console_dir).unwrap();
    std::fs::create_dir_all(config.uploads_dir()).unwrap();

    let real_rom = switch_dir.join("game_rom.zip");
    let switch_part = switch_dir.join("game_rom.zip.part");
    let other_part = other_console_dir.join("interrupted.part");
    let enc_temp = config.uploads_dir().join("cloud_upload_enc_old.zip");
    std::fs::write(&real_rom, b"PK").unwrap();
    std::fs::write(&switch_part, b"partial").unwrap();
    std::fs::write(&other_part, b"partial").unwrap();
    std::fs::write(&enc_temp, b"enc").unwrap();

    #[cfg(unix)]
    let external = {
        let external = tmp.path().join("do-not-delete.bin");
        std::fs::write(&external, b"safe").unwrap();
        std::os::unix::fs::symlink(&external, switch_dir.join("link.part")).unwrap();
        external
    };

    clean_on_startup(&config, &[]);

    assert!(real_rom.exists());
    assert!(!switch_part.exists());
    assert!(!other_part.exists());
    assert!(!enc_temp.exists());
    #[cfg(unix)]
    assert!(external.exists());
}

#[tokio::test]
async fn test_upload_chunk_cancellation_keeps_lock_and_digest_consistent() {
    let lab = Lab::new(StorageBackendMode::Local).await;
    // Large enough that the unoptimized debug write + SHA-256 stays in flight briefly.
    let payload = vec![0xABu8; 8 * 1024 * 1024];
    let rom = sample_switch_zip("010093801237C000/exefs/main.nso", &payload);
    let expected_prefix = hex::encode(Sha256::digest(&rom))[..12].to_string();
    let split = rom.len() - 64;
    let upload_id = lab
        .create_upload("Chunk_Cancel.zip", rom.len(), "Chunk Cancel")
        .await;

    let chunk_lock = {
        let sessions = lab.state.upload_sessions.read().await;
        Arc::clone(&sessions.get(&upload_id).unwrap().chunk_lock)
    };

    let app = lab.app.clone();
    let token = lab.admin.clone();
    let patch_uri = format!("/api/v1/uploads/{upload_id}");
    let chunk1 = rom[..split].to_vec();
    let req1 = Request::builder()
        .method(Method::PATCH)
        .uri(&patch_uri)
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/octet-stream")
        .header("x-chunk-offset", "0")
        .body(Body::from(chunk1))
        .unwrap();
    let patch_task = tokio::spawn(async move { app.oneshot(req1).await });

    // Wait until the detached chunk task holds `chunk_lock` (or completes fast on fast storage).
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if chunk_lock.try_lock().is_err() || patch_task.is_finished() {
            break;
        }
        tokio::task::yield_now().await;
    }
    patch_task.abort();
    let _ = patch_task.await;

    // Acquiring `chunk_lock` must wait until the detached write and session update complete.
    let _guard = chunk_lock.lock().await;
    let (uploaded_bytes, has_digest) = {
        let sessions = lab.state.upload_sessions.read().await;
        let session = sessions.get(&upload_id).unwrap();
        (session.uploaded_bytes, session.incremental_sha256.is_some())
    };
    drop(_guard);

    // If the abort raced before the detached task acquired the lock, re-send chunk 1 so the test
    // always verifies the full upload checksum cleanly; once acquired, both fields must be intact.
    if uploaded_bytes == 0 {
        assert_eq!(
            lab.send_chunk(&upload_id, 0, rom[..split].to_vec()).await,
            StatusCode::OK
        );
    } else {
        assert_eq!(uploaded_bytes, split as u64);
        assert!(has_digest, "incremental SHA-256 must survive dropped PATCH future");
    }

    assert_eq!(
        lab.send_chunk(&upload_id, split as u64, rom[split..].to_vec())
            .await,
        StatusCode::OK
    );
    let (st, game) = lab
        .send_json(
            Method::POST,
            &format!("/api/v1/uploads/{upload_id}/complete"),
            Value::Null,
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{game}");
    let logs = game["logs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["msg"].as_str().unwrap())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        logs.contains(&format!("SHA-256 {expected_prefix}...")),
        "expected exact SHA-256 prefix in log, got: {logs}"
    );
}

#[tokio::test]
async fn test_create_error_after_commit_completes_normally() {
    let lab = Lab::new(StorageBackendMode::Local).await;
    let rom = sample_switch_zip("010093801237C000/exefs/main.nso", b"NSO0committed-err");
    let upload_id = lab
        .create_upload("Committed_Err.zip", rom.len(), "Committed Err")
        .await;
    assert_eq!(lab.send_chunk(&upload_id, 0, rom).await, StatusCode::OK);

    lab.games.commit_then_fail_next_create();
    let (st, game) = lab
        .send_json(
            Method::POST,
            &format!("/api/v1/uploads/{upload_id}/complete"),
            Value::Null,
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{game}");
    assert_eq!(game["id"], "committed-err");

    assert!(dir_file_names(&lab.state.config.uploads_dir()).is_empty());
    assert_eq!(
        dir_file_names(&lab.state.config.roms_dir.join("switch")).len(),
        1
    );
    let sessions = lab.state.upload_sessions.read().await;
    let session = sessions.get(&upload_id).unwrap();
    assert!(session.pending_commit.is_none());
    assert!(matches!(
        session.finalization,
        UploadFinalizationState::Completed { .. }
    ));
}

#[tokio::test]
async fn test_ambiguous_create_failure_recovers_when_row_was_persisted() {
    let lab = Lab::new(StorageBackendMode::Local).await;
    let rom = sample_switch_zip("010093801237C000/exefs/main.nso", b"NSO0ambiguous-yes");
    let upload_id = lab
        .create_upload("Ambiguous_Yes.zip", rom.len(), "Ambiguous Yes")
        .await;
    assert_eq!(lab.send_chunk(&upload_id, 0, rom).await, StatusCode::OK);

    lab.games.commit_then_fail_next_create();
    // Initial lookup + 3 retries = 4 failures.
    lab.games.fail_next_finds_after_create(4);

    let complete_uri = format!("/api/v1/uploads/{upload_id}/complete");
    let (st, body) = lab
        .send_json(Method::POST, &complete_uri, Value::Null)
        .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{body}");

    // Staged ROM must stay in place and session must preserve `pending_commit`.
    assert_eq!(
        dir_file_names(&lab.state.config.roms_dir.join("switch")).len(),
        1
    );
    {
        let sessions = lab.state.upload_sessions.read().await;
        let session = sessions.get(&upload_id).unwrap();
        assert!(session.pending_commit.is_some());
        assert!(session.is_in_progress(Instant::now()));
    }

    // Mutating while commit state is unresolved must be rejected.
    let (patch_st, patch_body) = lab
        .send_raw(
            Method::PATCH,
            &format!("/api/v1/uploads/{upload_id}"),
            "application/octet-stream",
            Some(0),
            b"x".to_vec(),
        )
        .await;
    assert_eq!(patch_st, StatusCode::CONFLICT, "{patch_body}");
    assert_eq!(patch_body["code"], "upload_already_completing");

    // Once lookups recover, retrying `/complete` reconciles to 201 Created without re-creating.
    let (retry_st, game) = lab
        .send_json(Method::POST, &complete_uri, Value::Null)
        .await;
    assert_eq!(retry_st, StatusCode::CREATED, "{game}");
    assert_eq!(game["id"], "ambiguous-yes");
    assert_eq!(lab.games.create_calls(), 1);
    assert!(dir_file_names(&lab.state.config.uploads_dir()).is_empty());
    assert_eq!(
        dir_file_names(&lab.state.config.roms_dir.join("switch")).len(),
        1
    );
    let sessions = lab.state.upload_sessions.read().await;
    let session = sessions.get(&upload_id).unwrap();
    assert!(session.pending_commit.is_none());
    assert!(matches!(
        session.finalization,
        UploadFinalizationState::Completed { .. }
    ));
}

#[tokio::test]
async fn test_ambiguous_create_failure_rolls_back_and_retries_when_row_missing() {
    let lab = Lab::new(StorageBackendMode::Local).await;
    let rom = sample_switch_zip("010093801237C000/exefs/main.nso", b"NSO0ambiguous-no");
    let upload_id = lab
        .create_upload("Ambiguous_No.zip", rom.len(), "Ambiguous No")
        .await;
    assert_eq!(lab.send_chunk(&upload_id, 0, rom).await, StatusCode::OK);

    lab.games.fail_next_create();
    // Initial lookup + 3 retries = 4 failures.
    lab.games.fail_next_finds_after_create(4);

    let complete_uri = format!("/api/v1/uploads/{upload_id}/complete");
    let (st, body) = lab
        .send_json(Method::POST, &complete_uri, Value::Null)
        .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{body}");

    // Do not delete a possibly committed ROM while lookup status is ambiguous.
    assert_eq!(
        dir_file_names(&lab.state.config.roms_dir.join("switch")).len(),
        1
    );
    assert!(lab
        .state
        .upload_sessions
        .read()
        .await
        .get(&upload_id)
        .unwrap()
        .pending_commit
        .is_some());

    // Once lookups recover and report `Ok(None)`, retry rolls back and completes cleanly.
    let (retry_st, game) = lab
        .send_json(Method::POST, &complete_uri, Value::Null)
        .await;
    assert_eq!(retry_st, StatusCode::CREATED, "{game}");
    assert_eq!(game["id"], "ambiguous-no");
    assert_eq!(lab.games.create_calls(), 2);
    assert!(dir_file_names(&lab.state.config.uploads_dir()).is_empty());
    assert_eq!(
        dir_file_names(&lab.state.config.roms_dir.join("switch")).len(),
        1
    );
    let sessions = lab.state.upload_sessions.read().await;
    let session = sessions.get(&upload_id).unwrap();
    assert!(session.pending_commit.is_none());
    assert!(matches!(
        session.finalization,
        UploadFinalizationState::Completed { .. }
    ));
}

/// Makes the next writes to a file fail while it exists, and then puts the file back.
struct BrokenFile {
    path: PathBuf,
    backup: PathBuf,
}

impl BrokenFile {
    /// With `full_disk`, the file opens but has no space for the data (Linux only).
    fn new(path: PathBuf, full_disk: bool) -> Self {
        let backup = path.with_extension("backup");
        std::fs::rename(&path, &backup).unwrap();
        #[cfg(target_os = "linux")]
        if full_disk {
            std::os::unix::fs::symlink("/dev/full", &path).unwrap();
        }
        let _ = full_disk;
        Self { path, backup }
    }

    fn repair(self) {
        let _ = std::fs::remove_file(&self.path);
        std::fs::rename(&self.backup, &self.path).unwrap();
    }
}

#[tokio::test]
async fn test_failed_chunk_write_keeps_the_digest_for_the_retry() {
    for full_disk in [false, true] {
        let lab = Lab::new(StorageBackendMode::Local).await;
        let rom = sample_switch_zip("010093801237C000/exefs/main.nso", b"NSO0failed-chunk");
        let expected_prefix = hex::encode(Sha256::digest(&rom))[..12].to_string();
        let split = rom.len() / 2;
        let id = lab.create_upload("Failed_Chunk.zip", rom.len(), "Failed Chunk").await;
        assert_eq!(lab.send_chunk(&id, 0, rom[..split].to_vec()).await, StatusCode::OK);

        let part = PathBuf::from(lab.session(&id).await.unwrap().temp_path);
        let broken = BrokenFile::new(part, full_disk);
        let status = lab.send_chunk(&id, split as u64, rom[split..].to_vec()).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        let session = lab.session(&id).await.unwrap();
        assert_eq!(session.uploaded_bytes, split as u64);
        let digest = session.incremental_sha256.expect("the digest must survive the error");
        assert_eq!(digest.hashed_bytes(), split as u64);

        broken.repair();
        let status = lab.send_chunk(&id, split as u64, rom[split..].to_vec()).await;
        assert_eq!(status, StatusCode::OK);
        let (status, game) = lab.complete(&id).await;
        assert_eq!(status, StatusCode::CREATED, "{game}");
        let logs = ingest_logs(&game);
        assert!(logs.contains(&format!("SHA-256 {expected_prefix}...")), "{logs}");
    }
}

/// The failed write can have replaced some bytes that the digest covers.
#[tokio::test]
async fn test_failed_rewind_drops_the_digest() {
    let lab = Lab::new(StorageBackendMode::Local).await;
    let rom = sample_switch_zip("010093801237C000/exefs/main.nso", b"NSO0failed-rewind");
    let split = rom.len() / 2;
    let id = lab.create_upload("Failed_Rewind.zip", rom.len(), "Failed Rewind").await;
    assert_eq!(lab.send_chunk(&id, 0, rom[..split].to_vec()).await, StatusCode::OK);

    let part = PathBuf::from(lab.session(&id).await.unwrap().temp_path);
    let broken = BrokenFile::new(part, true);
    let status = lab.send_chunk(&id, 0, rom[..split].to_vec()).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    broken.repair();

    let status = lab.send_chunk(&id, split as u64, rom[split..].to_vec()).await;
    assert_eq!(status, StatusCode::OK);
    let (status, game) = lab.complete(&id).await;
    assert_eq!(status, StatusCode::CREATED, "{game}");
    let logs = ingest_logs(&game);
    assert!(!logs.contains("SHA-256"), "{logs}");
}

#[tokio::test]
async fn test_concurrent_complete_during_discovery_gets_the_updated_game() {
    let lab = Arc::new(Lab::new(StorageBackendMode::Local).await);
    let id = lab.full_upload("Discovery.zip", "Discovery Game", true).await;
    let complete = || {
        let (lab, id) = (Arc::clone(&lab), id.clone());
        tokio::spawn(async move { lab.complete(&id).await })
    };

    lab.games.pause_next_update.store(true, Ordering::SeqCst);
    let first = complete();
    lab.games.entered_update.acquire().await.unwrap().forget();
    // The game is committed, but its discovery has not started yet
    let second = complete();
    tokio::time::sleep(Duration::from_millis(100)).await;
    lab.games.release_update.add_permits(1);

    let (status, game) = first.await.unwrap();
    assert_eq!(status, StatusCode::CREATED, "{game}");
    assert_eq!(game["status"], "searching");
    let (status, same_game) = second.await.unwrap();
    assert_eq!(status, StatusCode::CREATED, "{same_game}");
    assert_eq!(same_game, game);
    assert_eq!(lab.complete(&id).await, (StatusCode::CREATED, game));
}

#[tokio::test]
async fn test_discovery_that_cannot_start_does_not_undo_the_upload() {
    for panics in [false, true] {
        let lab = Lab::new(StorageBackendMode::Local).await;
        let id = lab.full_upload("No_Discovery.zip", "No Discovery", true).await;
        let failure = if panics {
            &lab.games.panic_next_update
        } else {
            &lab.games.fail_next_update
        };
        failure.store(true, Ordering::SeqCst);

        let (status, game) = lab.complete(&id).await;
        assert_eq!(status, StatusCode::CREATED, "panics={panics}: {game}");
        assert_eq!(game["id"], "no-discovery");
        assert_eq!(game["status"], "uncompiled");
        let session = lab.session(&id).await.unwrap();
        assert!(matches!(session.finalization, UploadFinalizationState::Completed { .. }));
        assert!(!session.is_in_progress(Instant::now()));
        assert_eq!(lab.complete(&id).await, (StatusCode::CREATED, game));
        assert_eq!(lab.games.create_calls(), 1);
        assert_eq!(lab.rom_files().len(), 1);
        assert!(lab.upload_files().is_empty());
    }
}

#[tokio::test]
async fn test_cancel_of_an_unconfirmed_upload_waits_for_the_database_and_cleans_up() {
    let lab = Lab::new(StorageBackendMode::Local).await;
    let id = lab
        .unconfirmed_upload("Lost Commit", false, false, LOOKUPS_PER_ATTEMPT)
        .await;

    // The database still cannot answer: nothing is lost, and the client can try again
    let (status, body) = lab.cancel(&id).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(body["code"], "database_busy");
    assert!(lab.session(&id).await.unwrap().pending_commit.is_some());
    assert_eq!(lab.rom_files().len(), 1);

    let (status, body) = lab.cancel(&id).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(lab.session(&id).await.is_none());
    assert!(lab.rom_files().is_empty());
    assert!(lab.upload_files().is_empty());
    assert_eq!(lab.switch_to("cloud").await, StatusCode::OK);
}

#[tokio::test]
async fn test_cancel_of_an_unconfirmed_upload_keeps_a_saved_game() {
    let lab = Lab::new(StorageBackendMode::Local).await;
    // `auto_recompile`, which a cancellation must not start
    let id = lab.unconfirmed_upload("Saved Commit", true, true, 0).await;

    let (status, body) = lab.cancel(&id).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "upload_already_completed");
    assert_eq!(lab.rom_files().len(), 1);
    assert!(lab.upload_files().is_empty());
    let session = lab.session(&id).await.unwrap();
    assert!(session.pending_commit.is_none());
    assert!(!session.is_in_progress(Instant::now()));

    let (status, game) = lab.complete(&id).await;
    assert_eq!(status, StatusCode::CREATED, "{game}");
    assert_eq!(game["id"], "saved-commit");
    assert_eq!(game["status"], "uncompiled");
    assert_eq!(lab.games.create_calls(), 1);
    assert_eq!(lab.switch_to("cloud").await, StatusCode::OK);
}

#[tokio::test]
async fn test_cancel_of_an_unconfirmed_cloud_upload_deletes_its_file() {
    let lab = Lab::new(StorageBackendMode::Cloud).await;
    let id = lab.unconfirmed_upload("Lost In The Cloud", false, false, 0).await;
    assert_eq!(lab.drive.uploaded_count(), 1);
    assert_eq!(lab.cancel(&id).await.0, StatusCode::OK);
    assert_eq!(lab.drive.uploaded_count(), 0);
    assert!(lab.upload_files().is_empty());

    let id = lab.unconfirmed_upload("Saved In The Cloud", true, false, 0).await;
    let (status, body) = lab.cancel(&id).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(lab.drive.uploaded_count(), 1);
}

#[tokio::test]
async fn test_the_cloud_file_of_a_lost_upload_is_deleted_later_after_a_failure() {
    let lab = Lab::new(StorageBackendMode::Cloud).await;
    lab.drive.fail_deletes(true);
    // The database says that the game was not saved, and then it does not know
    let id = lab.full_upload("Lost.zip", "Certainly Lost", false).await;
    lab.games.fail_next_create();
    assert_eq!(lab.complete(&id).await.0, StatusCode::SERVICE_UNAVAILABLE);
    let id = lab.unconfirmed_upload("Perhaps Lost", false, false, 0).await;
    assert_eq!(lab.cancel(&id).await.0, StatusCode::OK);
    assert_eq!(lab.drive.uploaded_count(), 2);

    let deletions = &lab.state.cloud_deletions;
    let waiting = deletions.pending().await.unwrap();
    assert_eq!(waiting.len(), 2);
    assert!(waiting.iter().all(|file| file.trash == TrashUse::Skip));
    lab.drive.fail_deletes(false);
    deletions.retry_due(Utc::now() + TimeDelta::minutes(2)).await.unwrap();
    assert_eq!(deletions.pending().await.unwrap(), []);
    assert_eq!(lab.drive.uploaded_count(), 0);
}

#[tokio::test]
async fn test_reaper_completes_a_saved_upload_whose_client_left() {
    let lab = Lab::new(StorageBackendMode::Local).await;
    let id = lab
        .unconfirmed_upload("Reaped Saved", true, true, LOOKUPS_PER_ATTEMPT)
        .await;

    // The database cannot answer, so not even an expired upload is touched
    reap_uploads(&lab.state, Instant::now() + UPLOAD_ABANDONED_TTL).await;
    assert!(lab.session(&id).await.unwrap().pending_commit.is_some());
    assert_eq!(lab.rom_files().len(), 1);
    assert_eq!(lab.switch_to("cloud").await, StatusCode::CONFLICT);

    reap_uploads(&lab.state, Instant::now()).await;
    let session = lab.session(&id).await.unwrap();
    assert!(session.pending_commit.is_none());
    let UploadFinalizationState::Completed { game, .. } = session.finalization else {
        panic!("the saved game must complete its upload");
    };
    // The user asked for it when the upload ended
    assert_eq!(game.status.as_str(), "searching");
    assert_eq!(lab.rom_files().len(), 1);
    assert!(lab.upload_files().is_empty());

    let mut switched = false;
    for _ in 0..100 {
        // The discovery must end before
        switched = lab.switch_to("cloud").await == StatusCode::OK;
        if switched {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(switched, "a settled upload must not block the storage mode");
}

#[tokio::test]
async fn test_reaper_expires_a_lost_upload_whose_client_left() {
    let lab = Lab::new(StorageBackendMode::Local).await;
    let id = lab.unconfirmed_upload("Reaped Lost", false, false, 0).await;

    reap_uploads(&lab.state, Instant::now()).await;
    let session = lab.session(&id).await.expect("its client can still come back");
    assert!(session.pending_commit.is_none());
    assert!(!session.is_in_progress(Instant::now() + UPLOAD_IDLE_LIMIT));
    assert!(lab.rom_files().is_empty());
    assert_eq!(lab.upload_files(), vec![format!("{id}.part")]);

    reap_uploads(&lab.state, Instant::now() + UPLOAD_ABANDONED_TTL).await;
    assert!(lab.session(&id).await.is_none());
    assert!(lab.upload_files().is_empty());
    assert_eq!(lab.switch_to("cloud").await, StatusCode::OK);
}

/// Whoever is first wins, and the library never has a game without its ROM.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_cancel_reaper_and_complete_at_the_same_time() {
    let lab = Lab::new(StorageBackendMode::Local).await;
    for round in 0..60u64 {
        let saved = round % 2 == 0;
        let title = format!("Raced Game {round}");
        let id = lab.unconfirmed_upload(&title, saved, false, 0).await;
        let delay = |step: u64| tokio::time::sleep(Duration::from_micros(step * 200));

        let ((completed, body), (canceled, _), ()) = tokio::join!(
            async {
                delay(round % 5).await;
                lab.complete(&id).await
            },
            async {
                delay(round % 3).await;
                lab.cancel(&id).await
            },
            async {
                delay(round % 4).await;
                reap_uploads(&lab.state, Instant::now()).await;
            }
        );

        let slug = Game::slugify(&title);
        let in_library = lab.games.find_by_id(&slug).await.unwrap().is_some();
        let roms = lab.rom_files();
        let roms = roms.iter().filter(|name| name.starts_with(&format!("{slug}_"))).count();
        let context = format!("round {round}: complete={completed} cancel={canceled} {body}");
        assert_eq!(in_library, saved || completed == StatusCode::CREATED, "{context}");
        assert_eq!(roms, usize::from(in_library), "{context}");
        assert!(lab.upload_files().is_empty(), "{context}");
        // A DELETE answered 200 for a saved game found its upload already completed and forgot it,
        // so a later `/complete` can answer 404. Otherwise `/complete` always gets the game.
        if saved && canceled != StatusCode::OK {
            assert_eq!(completed, StatusCode::CREATED, "{context}");
        }
        if !in_library {
            assert_eq!(completed, StatusCode::NOT_FOUND, "{context}");
            assert_eq!(canceled, StatusCode::OK, "{context}");
        }
    }
}

#[tokio::test]
async fn test_unconfirmed_upload_never_shares_its_rom_with_a_new_one() {
    let lab = Lab::new(StorageBackendMode::Local).await;
    let lost = lab.unconfirmed_upload("Same Game", false, false, 0).await;
    // The user uploads the same file again instead of retrying
    let again = lab.full_upload("Unconfirmed.zip", "Same Game", false).await;
    let (status, game) = lab.complete(&again).await;
    assert_eq!(status, StatusCode::CREATED, "{game}");
    assert_eq!(lab.rom_files().len(), 2);

    assert_eq!(lab.cancel(&lost).await.0, StatusCode::OK);
    let id = game["id"].as_str().unwrap();
    let stored = lab.games.find_by_id(id).await.unwrap().unwrap();
    assert!(Path::new(stored.rom_path.as_deref().unwrap()).exists());
    assert_eq!(lab.rom_files().len(), 1);
}

#[tokio::test]
async fn test_upload_reaper_stops_as_soon_as_the_last_app_state_drops() {
    let tmp = TempDir::new().unwrap();
    let config = ServerConfig::for_temp_dir(tmp.path(), true).unwrap();
    let state = AppState::from_config(config).await.unwrap();
    // Only `AppState` holds the switch: one reference is this state, the other the reaper's
    let switch = Arc::downgrade(&state.storage_switch);
    assert_eq!(switch.strong_count(), 2);

    let clone = state.clone();
    drop(state);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(switch.strong_count(), 2, "a clone still needs the reaper");

    drop(clone);
    tokio::time::timeout(Duration::from_secs(5), async {
        while switch.strong_count() > 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the reaper still holds the state");
}
