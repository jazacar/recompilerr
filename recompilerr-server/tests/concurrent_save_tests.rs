//! Edits, covers, builds and discoveries of the same game at the same time, with the real database.

#[allow(dead_code)]
mod fakes;

use std::convert::Infallible;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use axum::Router;
use bytes::Bytes;
use http_body_util::BodyExt;
use recompilerr_server::api::router::build_router;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::local::database::init_database;
use recompilerr_server::data::model::build_progress_update::BuildProgressUpdate;
use recompilerr_server::data::model::game::Game;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::model::job_log::JobLog;
use recompilerr_server::data::repo::artifact_repository_impl::ArtifactRepositoryImpl;
use recompilerr_server::data::repo::game_repository_impl::GameRepositoryImpl;
use recompilerr_server::data::repo::settings_repository_impl::SettingsRepositoryImpl;
use recompilerr_server::data::repo::user_repository_impl::UserRepositoryImpl;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::ai::discovery_service::DiscoveryFollowUp;
use recompilerr_server::engine::builder::build_runner::{
    BuildOutput, BuildProgress, BuildRequest, BuildRunner,
};
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::sync::{mpsc, Semaphore};
use tokio_stream::wrappers::ReceiverStream;
use tokio_stream::StreamExt;
use tower::ServiceExt;

use fakes::fake_ai_provider::FakeAiProvider;
use fakes::fake_build_runner::FakeBuildRunner;
use fakes::sample_game::sample_game;

const GAME_ID: &str = "sample";
const PASSWORD: &str = "SamplePassword123!";
const PNG: &[u8] = &[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x01];
const COVER_START: &str = "--BOUNDARY\r\nContent-Disposition: form-data; name=\"file\"; \
                           filename=\"cover.png\"\r\nContent-Type: image/png\r\n\r\n";
const COVER_END: &str = "\r\n--BOUNDARY--\r\n";

struct Lab {
    state: AppState,
    app: Router,
    token: String,
    /// Lets one build, or one discovery, go on
    gate: Arc<Semaphore>,
    _tmp: TempDir,
}

impl Lab {
    async fn with_gated_build() -> Self {
        let gate = Arc::new(Semaphore::new(0));
        let runner = FakeBuildRunner::succeeding_when_released(Arc::clone(&gate));
        Self::start(FakeAiProvider::found(), runner, gate).await
    }

    async fn with_gated_discovery() -> Self {
        let gate = Arc::new(Semaphore::new(0));
        let ai = FakeAiProvider::found_when_released(Arc::clone(&gate));
        Self::start(ai, FakeBuildRunner::succeeding(), gate).await
    }

    async fn start(ai: FakeAiProvider, runner: impl BuildRunner + 'static, gate: Arc<Semaphore>) -> Self {
        let tmp = TempDir::new().unwrap();
        // Simulated, so that no cover is searched online
        let config = ServerConfig::for_temp_dir(tmp.path(), true).unwrap();
        let pool = init_database(&config.db_path()).await.unwrap();
        let state = AppState::from_parts(
            Arc::new(config),
            Arc::new(UserRepositoryImpl::new(pool.clone())),
            Arc::new(GameRepositoryImpl::new(pool.clone())),
            Arc::new(ArtifactRepositoryImpl::new(pool.clone())),
            Arc::new(SettingsRepositoryImpl::new(pool)),
            Arc::new(ConsoleRegistry::new_default()),
            Arc::new(ai),
            Arc::new(runner),
        );
        state.game_repo.upsert(&sample_game(GAME_ID)).await.unwrap();
        let app = build_router(state.clone());
        let mut lab = Self {
            state,
            app,
            token: String::new(),
            gate,
            _tmp: tmp,
        };
        let admin = json!({ "username": "admin", "password": PASSWORD });
        let (status, body) = lab.send(Method::POST, "/api/v1/auth/setup", admin).await;
        assert!(status.is_success(), "{body}");
        lab.token = body["token"].as_str().unwrap().to_string();
        lab
    }

    async fn send(&self, method: Method, uri: &str, body: Value) -> (StatusCode, Value) {
        let body = Body::from(body.to_string());
        self.send_body(method, uri, "application/json", body).await
    }

    async fn send_body(
        &self,
        method: Method,
        uri: &str,
        content_type: &str,
        body: Body,
    ) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", content_type)
            .header("authorization", format!("Bearer {}", self.token))
            .body(body)
            .unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn rename(&self, title: &str) -> Value {
        let uri = format!("/api/v1/games/{GAME_ID}");
        let (status, game) = self.send(Method::PATCH, &uri, json!({ "title": title })).await;
        assert_eq!(status, StatusCode::OK, "{game}");
        game
    }

    async fn upload_cover(&self) -> Value {
        let body = [COVER_START.as_bytes(), PNG, COVER_END.as_bytes()].concat();
        let (status, game) = self.post_cover(Body::from(body)).await;
        assert_eq!(status, StatusCode::OK, "{game}");
        game
    }

    async fn post_cover(&self, body: Body) -> (StatusCode, Value) {
        let uri = format!("/api/v1/games/{GAME_ID}/cover");
        let content_type = "multipart/form-data; boundary=BOUNDARY";
        self.send_body(Method::POST, &uri, content_type, body).await
    }

    /// Runs `meanwhile` when half of the cover has arrived.
    async fn upload_cover_slowly(&self, meanwhile: impl Future<Output = ()>) -> (StatusCode, Value) {
        let (tx, rx) = mpsc::channel::<Bytes>(1);
        let body = Body::from_stream(ReceiverStream::new(rx).map(Ok::<_, Infallible>));
        let send = async move {
            tx.send(Bytes::from_static(COVER_START.as_bytes())).await.unwrap();
            tx.send(Bytes::from_static(&PNG[..4])).await.unwrap();
            // There is room for a third one only when the handler has begun to read
            tx.send(Bytes::from_static(&PNG[4..])).await.unwrap();
            meanwhile.await;
            tx.send(Bytes::from_static(COVER_END.as_bytes())).await.unwrap();
        };
        tokio::join!(self.post_cover(body), send).0
    }

    async fn delete_game(&self) {
        let uri = format!("/api/v1/games/{GAME_ID}");
        let (status, body) = self.send(Method::DELETE, &uri, json!({})).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    async fn find(&self) -> Option<Game> {
        self.state.game_repo.find_by_id(GAME_ID).await.unwrap()
    }

    async fn wait_for(&self, status: GameStatus) -> Game {
        for _ in 0..1000 {
            let game = self.find().await.unwrap();
            if game.status == status {
                return game;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("timed out, game is {:?}", self.find().await);
    }

    async fn start_build(&self) {
        self.state.scheduler.start_background_loops();
        let scheduler = &self.state.scheduler;
        scheduler.enqueue_recompile(GAME_ID.to_string(), true).await.unwrap();
        self.wait_for(GameStatus::Recompiling).await;
    }

    async fn end_build(&self) -> Game {
        self.gate.add_permits(1);
        self.wait_for(GameStatus::Ready).await
    }

    async fn cancel(&self) -> Value {
        let uri = format!("/api/v1/games/{GAME_ID}/cancel");
        let (status, game) = self.send(Method::POST, &uri, json!({})).await;
        assert_eq!(status, StatusCode::OK, "{game}");
        game
    }

    async fn wait_until_idle(&self) {
        for _ in 0..1000 {
            if self.state.scheduler.active_jobs_count() == 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("the job does not end");
    }

    fn cover_files(&self) -> Vec<PathBuf> {
        files_in(&self.state.config.covers_dir())
    }
}

fn files_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return vec![];
    };
    entries.map(|e| e.unwrap().path()).collect()
}

fn assert_built(game: &Game) {
    assert_eq!((game.status, game.progress), (GameStatus::Ready, 100));
    assert!(game.has_build && game.os_ready.windows && game.queue_position.is_none());
    assert!(game.logs.iter().any(|l| l.msg.contains("[Packager/")));
}

#[tokio::test]
async fn a_build_keeps_the_edits_made_during_it() {
    let lab = Lab::with_gated_build().await;
    lab.start_build().await;
    assert_eq!(lab.rename("New title").await["status"], "recompiling");
    assert_eq!(lab.upload_cover().await["title"], "New title");

    let game = lab.end_build().await;
    assert_built(&game);
    assert_eq!((game.title.as_str(), game.initials.as_str()), ("New title", "NT"));
    assert_eq!(std::fs::read(game.cover_path.unwrap()).unwrap(), PNG);
}

#[tokio::test]
async fn edits_after_a_build_keep_its_result() {
    let lab = Lab::with_gated_build().await;
    lab.start_build().await;
    let built = lab.end_build().await;
    assert_eq!(lab.rename("New title").await["status"], "ready");
    assert_eq!(lab.upload_cover().await["status"], "ready");

    let game = lab.find().await.unwrap();
    assert_built(&game);
    assert_eq!(game.logs.len(), built.logs.len());
}

#[tokio::test]
async fn a_cover_that_arrives_slowly_does_not_undo_the_end_of_a_build() {
    let lab = Lab::with_gated_build().await;
    lab.start_build().await;
    let (status, response) = lab
        .upload_cover_slowly(async {
            lab.rename("New title").await;
            lab.end_build().await;
        })
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(response["status"], "ready");

    let game = lab.find().await.unwrap();
    assert_built(&game);
    assert_eq!(game.title, "New title");
    assert_eq!(lab.cover_files(), [PathBuf::from(game.cover_path.unwrap())]);
}

#[tokio::test]
async fn a_cover_that_arrives_slowly_does_not_bring_back_a_deleted_game() {
    let lab = Lab::with_gated_build().await;
    let (status, _) = lab.upload_cover_slowly(lab.delete_game()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(lab.find().await.is_none());
    assert!(lab.cover_files().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn covers_uploaded_during_a_deletion_leave_no_files() {
    let lab = Lab::with_gated_build().await;
    for _ in 0..60 {
        lab.state.game_repo.upsert(&sample_game(GAME_ID)).await.unwrap();
        let uploads = async {
            loop {
                let body = [COVER_START.as_bytes(), PNG, COVER_END.as_bytes()].concat();
                let (status, body) = lab.post_cover(Body::from(body)).await;
                if status == StatusCode::NOT_FOUND {
                    break;
                }
                assert_eq!(status, StatusCode::OK, "{body}");
            }
        };
        tokio::join!(uploads, lab.delete_game());
        assert!(lab.find().await.is_none());
        assert_eq!(lab.cover_files(), Vec::<PathBuf>::new());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn edits_do_not_lose_the_output_of_a_build() {
    const LINES: usize = 150;
    let lab = Lab::with_gated_build().await;
    lab.start_build().await;
    let before = lab.find().await.unwrap().logs.len();
    let repo = Arc::clone(&lab.state.game_repo);
    let output = tokio::spawn(async move {
        for n in 0..LINES {
            let update = BuildProgressUpdate {
                progress: 50,
                progress_label: None,
                phase_index: 3,
                stalled_since: None,
                indeterminate: false,
                last_activity_at: None,
                new_logs: vec![JobLog::now("info", format!("line {n}"))],
            };
            assert!(repo.append_build_progress(GAME_ID, &update).await.unwrap());
        }
    });
    while !output.is_finished() {
        lab.rename("New title").await;
        lab.upload_cover().await;
    }
    output.await.unwrap();

    let game = lab.find().await.unwrap();
    assert_eq!(game.logs.len(), before + LINES);
    assert_eq!(lab.cover_files().len(), 1);
}

#[tokio::test]
async fn a_discovery_keeps_the_edits_made_during_it() {
    let lab = Lab::with_gated_discovery().await;
    let scheduler = &lab.state.scheduler;
    scheduler.trigger_discovery(GAME_ID.to_string(), false).await.unwrap();
    assert_eq!(lab.rename("New title").await["status"], "searching");
    lab.upload_cover().await;
    lab.gate.add_permits(1);

    let game = lab.wait_for(GameStatus::Uncompiled).await;
    assert!(game.repo.is_some() && game.strategy.is_some() && game.cover_path.is_some());
    assert!(game.last_search_at.is_some());
    assert_eq!(game.title, "New title");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_edit_and_a_discovery_at_the_same_time_are_both_saved() {
    let lab = Lab::with_gated_discovery().await;
    lab.gate.add_permits(1000);
    for n in 0..60 {
        let service = Arc::clone(&lab.state.discovery_service);
        let discovery =
            tokio::spawn(async move { service.run_discovery(GAME_ID, DiscoveryFollowUp::None).await });
        let mut edits = 0;
        let title = loop {
            edits += 1;
            let title = format!("Title {n} {edits}");
            lab.rename(&title).await;
            if discovery.is_finished() {
                break title;
            }
        };
        discovery.await.unwrap().unwrap();
        let game = lab.find().await.unwrap();
        assert_eq!(game.status, GameStatus::Uncompiled);
        assert_eq!(game.title, title);
    }
}

#[tokio::test]
async fn a_discovery_does_not_bring_back_a_deleted_game() {
    let lab = Lab::with_gated_discovery().await;
    let service = &lab.state.discovery_service;
    let (_, run) = service.begin(GAME_ID, DiscoveryFollowUp::Build).await.unwrap();
    lab.delete_game().await;
    lab.gate.add_permits(1);
    let error = service.finish(run.unwrap()).await.err().unwrap();
    assert!(error.contains("not found"), "{error}");
    assert!(lab.find().await.is_none());
}

#[tokio::test]
async fn a_build_does_not_bring_back_a_deleted_game() {
    let lab = Lab::with_gated_build().await;
    lab.start_build().await;
    lab.delete_game().await;
    lab.gate.add_permits(1);
    lab.wait_until_idle().await;
    assert!(lab.find().await.is_none());
    assert!(lab.state.game_repo.list_jobs().await.unwrap().is_empty());
}

fn count_lines(game: &Game, text: &str) -> usize {
    game.logs.iter().filter(|l| l.msg.contains(text)).count()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn edits_during_a_cancellation_are_kept_and_do_not_undo_it() {
    let lab = Lab::with_gated_build().await;
    lab.state.scheduler.start_background_loops();
    for round in 1..=15 {
        // Left if the last build was cancelled before it began to wait
        lab.gate.forget_permits(usize::MAX);
        let scheduler = &lab.state.scheduler;
        scheduler.enqueue_recompile(GAME_ID.to_string(), true).await.unwrap();
        lab.wait_for(GameStatus::Recompiling).await;

        let has_ended = AtomicBool::new(false);
        let cancel = async {
            let game = lab.cancel().await;
            assert_eq!(game["status"], "uncompiled");
            lab.gate.add_permits(1); // the build stops after the game has its status
            lab.wait_until_idle().await;
            has_ended.store(true, Ordering::SeqCst);
        };
        let edit = async {
            let mut edits = 0;
            loop {
                edits += 1;
                let title = format!("Title {round} {edits}");
                lab.rename(&title).await;
                lab.upload_cover().await;
                if has_ended.load(Ordering::SeqCst) {
                    break title;
                }
            }
        };
        let (_, title) = tokio::join!(cancel, edit);

        let game = lab.find().await.unwrap();
        assert_eq!(game.status, GameStatus::Uncompiled);
        assert_eq!(game.title, title);
        assert_eq!(count_lines(&game, "cancelled by an administrator"), round);
        assert_eq!(count_lines(&game, "queued for recompilation"), round);
        assert_eq!(lab.cover_files(), [PathBuf::from(game.cover_path.unwrap())]);
    }
}

#[tokio::test]
async fn a_cover_that_arrives_slowly_does_not_undo_a_cancellation() {
    let lab = Lab::with_gated_build().await;
    lab.start_build().await;
    let (status, response) = lab
        .upload_cover_slowly(async {
            lab.cancel().await;
            lab.gate.add_permits(1);
            lab.wait_until_idle().await;
        })
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(response["status"], "uncompiled");
    let game = lab.find().await.unwrap();
    assert_eq!(game.status, GameStatus::Uncompiled);
    assert_eq!(count_lines(&game, "cancelled by an administrator"), 1);
    assert!(game.cover_path.is_some());
}

#[tokio::test]
async fn a_cancellation_does_not_bring_back_a_deleted_game() {
    let lab = Lab::with_gated_build().await;
    lab.start_build().await;
    lab.cancel().await;
    lab.delete_game().await;
    lab.gate.add_permits(1); // the cancellation settles the game again when the build stops
    lab.wait_until_idle().await;
    assert!(lab.find().await.is_none());
    assert!(lab.state.game_repo.list_jobs().await.unwrap().is_empty());
}

/// Leaves a broken link in the build, which is not packaged.
#[cfg(unix)]
struct LinkingRunner;

#[cfg(unix)]
#[async_trait]
impl BuildRunner for LinkingRunner {
    fn mode_name(&self) -> &'static str {
        "local"
    }

    async fn run_build(
        &self,
        req: BuildRequest,
        progress_tx: mpsc::Sender<BuildProgress>,
    ) -> Result<BuildOutput, String> {
        let output = FakeBuildRunner::succeeding().run_build(req, progress_tx).await?;
        let link = output.staged_dir.as_ref().unwrap().join("broken");
        std::os::unix::fs::symlink("missing", link).unwrap();
        Ok(output)
    }
}

#[cfg(unix)]
#[tokio::test]
async fn the_note_about_files_left_out_of_a_package_is_stored() {
    let gate = Arc::new(Semaphore::new(0));
    let lab = Lab::start(FakeAiProvider::found(), LinkingRunner, gate).await;
    lab.state.scheduler.execute_build_job(GAME_ID.to_string()).await;
    let game = lab.find().await.unwrap();
    assert_built(&game);
    assert_eq!(count_lines(&game, "Left out of the package"), 1);
}
