//! Deletion of one build: what goes away, what stays, and when it is refused.

#[allow(dead_code)]
mod fakes;

use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use chrono::{TimeDelta, Utc};
use http_body_util::BodyExt;
use recompilerr_server::data::model::build_artifact::BuildArtifact;
use recompilerr_server::data::model::game::Game;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::model::sse_event::SseEvent;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::data::repo::cloud_deletion_repository::CloudDeletionRepository;
use recompilerr_server::data::repo::cloud_deletion_repository_impl::CloudDeletionRepositoryImpl;
use recompilerr_server::engine::cloud::cloud_storage_registry::CloudStorageRegistry;
use serde_json::{json, Value};
use tokio::sync::Semaphore;
use tower::ServiceExt;

use fakes::fake_build_runner::FakeBuildRunner;
use fakes::fake_cloud_provider::FakeCloudStorageProvider;
use fakes::fake_webdav_server::{FakeWebdavServer, Fault, Flavor};
use fakes::sample_rom::sample_rom;
use fakes::webdav_lab::{assert_logged, path_of, rom_of, wait_until, WebdavLab};

const GAME: &str = "sample";
/// What `FakeAiProvider` finds
const NEWEST: &str = "abc1234";
const OLDER: &str = "0ld0ld0";

fn uri(build: &str) -> String {
    format!("/api/v1/games/{GAME}/builds/{build}")
}

async fn delete(lab: &WebdavLab, build: &str) -> (StatusCode, Value) {
    lab.send(Method::DELETE, &uri(build), Value::Null).await
}

async fn delete_well(lab: &WebdavLab, build: &str) -> Game {
    let (status, answer) = delete(lab, build).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    lab.game(GAME).await
}

async fn assert_refused(lab: &WebdavLab, build: &str, status: u16, code: &str) {
    let before = lab.game(GAME).await.builds.len();
    let (got, error) = delete(lab, build).await;
    assert_eq!((got.as_u16(), &error["code"]), (status, &json!(code)));
    assert_eq!(lab.game(GAME).await.builds.len(), before);
}

/// A game without builds, for Windows and Linux.
async fn add_game(lab: &WebdavLab) {
    let platforms = json!({ "windows": true, "linux": true, "steamdeck": false, "macos": false });
    lab.show(json!({ "target_os": platforms, "retention": "all" })).await;
    lab.upload("Sample", &sample_rom("synthetic rom", None)).await;
}

async fn compile(lab: &WebdavLab) -> Game {
    lab.state.scheduler.execute_build_job(GAME.to_string()).await;
    lab.game(GAME).await
}

/// A game in the local disk with a build for Windows and another one for Linux.
async fn local_lab() -> WebdavLab {
    let lab = WebdavLab::new().await;
    add_game(&lab).await;
    assert_eq!(compile(&lab).await.builds.len(), 2);
    lab
}

async fn webdav_lab(server: &FakeWebdavServer) -> WebdavLab {
    let lab = WebdavLab::with_storage(server).await;
    add_game(&lab).await;
    assert_eq!(compile(&lab).await.builds.len(), 2);
    lab
}

fn build_of(game: &Game, os: TargetOs) -> BuildArtifact {
    game.builds.iter().find(|build| build.target_os == os && build.is_current).unwrap().clone()
}

/// An earlier build for Windows, with this file.
async fn add_older(lab: &WebdavLab, id: &str, file_path: &str, days: i64) -> BuildArtifact {
    let build = BuildArtifact {
        id: id.to_string(),
        version: "v0.9.0".to_string(),
        commit_hash: OLDER.to_string(),
        file_path: file_path.to_string(),
        size_bytes: 777,
        is_current: false,
        created_at: (Utc::now() - TimeDelta::days(days)).to_rfc3339(),
        ..build_of(&lab.game(GAME).await, TargetOs::Windows)
    };
    lab.state.artifact_repo.insert_raw(&build).await.unwrap();
    build
}

fn write_build(lab: &WebdavLab, name: &str) -> String {
    let file = lab.state.config.builds_dir.join(GAME).join(name);
    std::fs::write(&file, name).unwrap();
    file.to_string_lossy().into_owned()
}

fn exists(path: &str) -> bool {
    Path::new(path).exists()
}

// What goes away and what stays

#[tokio::test]
async fn test_only_the_build_is_deleted() {
    let lab = local_lab().await;
    let game = lab.game(GAME).await;
    let (windows, linux) = (build_of(&game, TargetOs::Windows), build_of(&game, TargetOs::Linux));
    let mut events = lab.state.sse_tx.subscribe();

    let (status, answer) = delete(&lab, &linux.id).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["os_ready"], json!({ "windows": true, "linux": false, "steamdeck": false, "macos": false }));
    assert_eq!((answer["builds"].as_array().unwrap().len(), &answer["status"]), (1, &json!("ready")));
    assert_eq!(answer.get("deleted_builds"), None, "only for the server");
    let mut updated = None;
    while let Ok(event) = events.try_recv() {
        if let SseEvent::GameUpdated(game) = event {
            updated = Some(game);
        }
    }
    let updated = updated.expect("an event");
    assert_eq!((updated.builds.len(), updated.os_ready.linux), (1, false));

    assert!(!exists(&linux.file_path) && exists(&windows.file_path));
    assert!(exists(game.rom_path.as_deref().unwrap()));
    let left = lab.game(GAME).await;
    assert_eq!((left.latest_build_size_bytes, left.latest_build_at), (windows.size_bytes, Some(windows.created_at.clone())));
    assert_logged(&lab.game(GAME).await, "[Admin] Deleted the Linux64 build");

    let game = delete_well(&lab, &windows.id).await;
    assert_eq!((game.status, game.has_build, game.progress), (GameStatus::Uncompiled, false, 0));
    assert_eq!((game.latest_build_size_bytes, game.latest_build_at.clone()), (0, None));
    assert!(!game.os_ready.any_enabled() && game.repo.is_some(), "the project stays");
    assert!(exists(game.rom_path.as_deref().unwrap()));

    // And it can be built again from the same ROM
    let game = compile(&lab).await;
    assert_eq!((game.status, game.builds.len()), (GameStatus::Ready, 2));
}

#[tokio::test]
async fn test_only_administrators_delete_only_builds_of_that_game() {
    let lab = local_lab().await;
    let build = build_of(&lab.game(GAME).await, TargetOs::Linux);
    let (status, error) = lab.send_as(&lab.user, Method::DELETE, &uri(&build.id), Value::Null).await;
    assert_eq!((status, &error["code"]), (StatusCode::FORBIDDEN, &json!("admin_required")));
    assert_refused(&lab, "unknown", 404, "build_not_found").await;
    lab.add_game("other", "/roms/other.zip").await;
    for (game, code) in [("other", "build_not_found"), ("unknown", "game_not_found")] {
        let uri = format!("/api/v1/games/{game}/builds/{}", build.id);
        let (status, error) = lab.send(Method::DELETE, &uri, Value::Null).await;
        assert_eq!((status, &error["code"]), (StatusCode::NOT_FOUND, &json!(code)));
    }
    assert!(exists(&build.file_path));
    assert_eq!(lab.game(GAME).await.builds.len(), 2);
}

#[tokio::test]
async fn test_the_newest_build_that_is_left_becomes_the_current_one() {
    let lab = local_lab().await;
    let older = add_older(&lab, "older", &write_build(&lab, "older.zip"), 1).await;
    add_older(&lab, "oldest", &write_build(&lab, "oldest.zip"), 2).await;
    let current = build_of(&lab.game(GAME).await, TargetOs::Windows);
    let linux = build_of(&lab.game(GAME).await, TargetOs::Linux);

    let game = delete_well(&lab, "oldest").await;
    assert_eq!((build_of(&game, TargetOs::Windows).id, game.status), (current.id.clone(), GameStatus::Ready));

    let game = delete_well(&lab, &current.id).await;
    assert_eq!(build_of(&game, TargetOs::Windows).id, older.id);
    assert_eq!(build_of(&game, TargetOs::Linux).id, linux.id);
    assert!(game.os_ready.windows && game.os_ready.linux);
    assert_eq!(game.status, GameStatus::UpdateAvailable, "the one that is left is of an older commit");
    assert_eq!(game.latest_build_at, Some(linux.created_at.clone()));

    let game = delete_well(&lab, &linux.id).await;
    assert_eq!((game.latest_build_size_bytes, game.latest_build_at), (777, Some(older.created_at)));
}

#[tokio::test]
async fn test_files_that_something_else_needs_are_never_deleted() {
    let lab = local_lab().await;
    let rom = lab.game(GAME).await.rom_path.unwrap();
    let shared = build_of(&lab.game(GAME).await, TargetOs::Windows).file_path;
    let outside = lab.state.config.data_dir.join("outside.zip").to_string_lossy().into_owned();
    std::fs::write(&outside, "other").unwrap();
    let above = format!("{}/{GAME}/../../outside.zip", lab.state.config.builds_dir.display());
    for (id, file) in [("shared", &shared), ("rom", &rom), ("outside", &outside), ("above", &above)] {
        add_older(&lab, id, file, 1).await;
        delete_well(&lab, id).await;
        assert!(exists(file), "{id}");
    }
}

#[tokio::test]
async fn test_a_failed_game_stays_failed() {
    let lab = local_lab().await;
    let change = &mut |game: &mut Game| {
        game.status = GameStatus::Failed;
        game.error_diagnosis = Some("The linker failed.".to_string());
        true
    };
    lab.state.game_repo.update(GAME, change).await.unwrap();
    let build = build_of(&lab.game(GAME).await, TargetOs::Linux);
    let game = delete_well(&lab, &build.id).await;
    assert_eq!((game.status, game.error_diagnosis.as_deref()), (GameStatus::Failed, Some("The linker failed.")));
    assert!(!game.os_ready.linux);
}

#[tokio::test]
async fn test_the_logs_of_builds_that_are_left_stay() {
    let lab = local_lab().await;
    add_older(&lab, "older", &write_build(&lab, "older.zip"), 10).await;
    let logs = lab.state.config.data_dir.join("logs/builds").join(GAME);
    let _ = std::fs::remove_dir_all(&logs);
    let log = |days: i64| {
        let id = (Utc::now() - TimeDelta::days(days)).format("%Y%m%dT%H%M%S%3fZ").to_string();
        std::fs::create_dir_all(logs.join(&id)).unwrap();
        logs.join(id)
    };
    // The one of the older build, the one of a job that failed, and the one of the current builds
    let (first, failed, last) = (log(11), log(5), log(1));
    let linux = build_of(&lab.game(GAME).await, TargetOs::Linux);
    delete_well(&lab, &linux.id).await;
    assert!(first.exists() && failed.exists() && last.exists());
    delete_well(&lab, "older").await;
    assert!(!first.exists() && last.exists());
}

// Storages

#[tokio::test]
async fn test_a_build_in_webdav_is_deleted_or_waits_for_its_server() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = webdav_lab(&server).await;
    let game = lab.game(GAME).await;
    let (windows, linux) = (build_of(&game, TargetOs::Windows), build_of(&game, TargetOs::Linux));

    delete_well(&lab, &linux.id).await;
    let mut left = vec![rom_of(&game), path_of(&windows.file_path)];
    left.sort();
    assert_eq!(server.stored_files(), left);
    assert_eq!(lab.waiting_files().await, [""; 0]);

    server.fail_next("DELETE", Fault::Refuse(503));
    let game = delete_well(&lab, &windows.id).await;
    assert_eq!((game.status, game.builds.len()), (GameStatus::Uncompiled, 0));
    assert_eq!(lab.waiting_files().await, std::slice::from_ref(&windows.file_path));
    lab.round(2).await;
    assert_eq!((server.stored_files(), lab.waiting_files().await), (vec![rom_of(&game)], vec![]));
}

/// The lab, with a game whose two builds are in Google Drive.
async fn google_lab() -> (WebdavLab, Arc<FakeCloudStorageProvider>) {
    let drive = Arc::new(FakeCloudStorageProvider::new());
    let registry = CloudStorageRegistry::with_providers(vec![Arc::clone(&drive) as _]);
    let lab = WebdavLab::with_registry(registry).await;
    let google = WebdavLab::with_google().await.state.settings_repo.get_settings().await.unwrap();
    lab.state.settings_repo.save_settings(&google).await.unwrap();
    lab.show(json!({ "cloud_storage_backend": "cloud" })).await;
    add_game(&lab).await;
    assert_eq!(compile(&lab).await.builds.len(), 2);
    drive.take_delete_requests();
    (lab, drive)
}

fn drive_id(file_path: &str) -> String {
    file_path.strip_prefix("cloud://google_drive/").unwrap().to_string()
}

#[tokio::test]
async fn test_a_build_in_google_drive_is_deleted_or_waits_for_it() {
    let (lab, drive) = google_lab().await;
    let game = lab.game(GAME).await;
    let (windows, linux) = (build_of(&game, TargetOs::Windows), build_of(&game, TargetOs::Linux));
    delete_well(&lab, &linux.id).await;
    assert_eq!(drive.take_delete_requests(), [drive_id(&linux.file_path)]);
    assert_eq!(lab.waiting_files().await, [""; 0]);

    drive.fail_deletes(true);
    assert_eq!(delete_well(&lab, &windows.id).await.builds.len(), 0);
    assert_eq!(lab.waiting_files().await, std::slice::from_ref(&windows.file_path));
    drive.fail_deletes(false);
    lab.round(2).await;
    assert_eq!(lab.waiting_files().await, [""; 0]);
    let files: Vec<_> = drive.files.lock().unwrap().keys().cloned().collect();
    assert_eq!(files, [drive_id(&game.rom_path.unwrap())], "only the ROM");
}

#[tokio::test]
async fn test_the_storage_cannot_change_until_the_file_is_deleted() {
    let (lab, drive) = google_lab().await;
    let build = build_of(&lab.game(GAME).await, TargetOs::Linux);
    let turn = &drive.deletes;
    let permits = turn.available_permits();
    turn.forget_permits(permits);
    // The answer does not wait for a slow cloud
    let game = tokio::time::timeout(Duration::from_secs(10), delete_well(&lab, &build.id)).await.unwrap();
    assert_eq!(game.builds.len(), 1);
    let (status, error) = lab.save(json!({ "cloud_storage_backend": "local" })).await;
    assert_eq!((status, &error["code"]), (StatusCode::CONFLICT, &json!("storage_busy_work")));
    turn.add_permits(10);
    wait_until("the deletion", async || lab.waiting_files().await.is_empty()).await;
    wait_until("the change", async || {
        lab.save(json!({ "cloud_storage_backend": "local" })).await.0 == StatusCode::OK
    })
    .await;
    // The game is of the other storage now
    let (status, error) = delete(&lab, &build_of(&game, TargetOs::Windows).id).await;
    assert_eq!((status, &error["code"]), (StatusCode::NOT_FOUND, &json!("game_not_found")));
}

#[tokio::test]
async fn test_a_deletion_that_the_database_refuses_changes_nothing() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = webdav_lab(&server).await;
    let before = lab.game(GAME).await;
    let refuse = "CREATE TRIGGER stays BEFORE UPDATE ON games \
        BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END";
    sqlx::query(refuse).execute(&lab.pool).await.unwrap();
    let build = build_of(&before, TargetOs::Linux);
    assert_eq!(delete(&lab, &build.id).await.0, StatusCode::INTERNAL_SERVER_ERROR);
    let after = lab.game(GAME).await;
    assert_eq!((after.builds.len(), after.os_ready.linux), (2, true));
    assert_eq!((server.stored_files().len(), lab.waiting_files().await), (3, vec![]));
    sqlx::query("DROP TRIGGER stays").execute(&lab.pool).await.unwrap();
    assert_eq!(delete_well(&lab, &build.id).await.builds.len(), 1);
}

#[tokio::test]
async fn test_a_restart_in_the_middle_keeps_a_build_that_is_still_in_the_library() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = webdav_lab(&server).await;
    let build = build_of(&lab.game(GAME).await, TargetOs::Linux);
    // Written down, but the server stopped before the build left the database
    drop(lab.state.cloud_deletions.start_files(vec![build.file_path.clone()]).await.unwrap());
    CloudDeletionRepositoryImpl::new(lab.pool.clone()).make_all_due(Utc::now()).await.unwrap();
    lab.round(1).await;
    assert_eq!((server.stored_files().len(), lab.waiting_files().await), (3, vec![]));
}

// At the same time

#[tokio::test]
async fn test_two_deletions_of_the_same_build() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = webdav_lab(&server).await;
    let build = build_of(&lab.game(GAME).await, TargetOs::Linux);
    server.take_requests();
    let (first, second) = tokio::join!(delete(&lab, &build.id), delete(&lab, &build.id));
    let mut answers = [first, second];
    answers.sort_by_key(|(status, _)| *status);
    assert_eq!((answers[0].0, answers[1].0), (StatusCode::OK, StatusCode::NOT_FOUND));
    assert_eq!(answers[1].1["code"], json!("build_not_found"));
    let requests = server.take_requests();
    let file = format!("DELETE {}", path_of(&build.file_path));
    assert_eq!(requests.iter().filter(|request| **request == file).count(), 1, "{requests:?}");
    assert_eq!(lab.game(GAME).await.builds.len(), 1);
}

#[tokio::test]
async fn test_a_build_stays_while_its_game_is_queued_or_built() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let gate = Arc::new(Semaphore::new(2));
    let runner = FakeBuildRunner::succeeding_when_released(Arc::clone(&gate));
    let lab = WebdavLab::with_storage_and_runner(&server, runner).await;
    add_game(&lab).await;
    let build = build_of(&compile(&lab).await, TargetOs::Linux);

    lab.state.scheduler.enqueue_targets(GAME.to_string(), true, vec![TargetOs::Windows]).await.unwrap();
    assert_refused(&lab, &build.id, 409, "game_busy").await;
    lab.state.scheduler.start_background_loops();
    wait_until("the build", async || lab.runner.requested.lock().unwrap().len() == 3).await;
    assert_refused(&lab, &build.id, 409, "game_busy").await;
    gate.add_permits(1);
    wait_until("the end of the job", async || delete(&lab, &build.id).await.0 == StatusCode::OK).await;
    let game = lab.game(GAME).await;
    assert_eq!((game.status, game.os_ready.windows, game.os_ready.linux), (GameStatus::Ready, true, false));
}

#[tokio::test]
async fn test_a_build_can_be_deleted_while_the_job_that_ended_cleans_up() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let cleanup_gate = Arc::new(Semaphore::new(1));
    let runner = FakeBuildRunner { cleanup_gate: Some(Arc::clone(&cleanup_gate)), ..Default::default() };
    let lab = WebdavLab::with_storage_and_runner(&server, runner).await;
    add_game(&lab).await;
    compile(&lab).await;

    let scheduler = &lab.state.scheduler;
    scheduler.enqueue_targets(GAME.to_string(), true, vec![TargetOs::Windows]).await.unwrap();
    scheduler.start_background_loops();
    wait_until("the cleanup", async || lab.runner.cleanups.load(Ordering::SeqCst) == 2).await;
    let game = lab.game(GAME).await;
    assert_eq!((game.status, scheduler.active_jobs_count()), (GameStatus::Ready, 1));
    let (windows, linux) = (build_of(&game, TargetOs::Windows), build_of(&game, TargetOs::Linux));
    delete_well(&lab, &linux.id).await;

    // A build that was asked for meanwhile still protects the others
    scheduler.enqueue_targets(GAME.to_string(), true, vec![TargetOs::Linux]).await.unwrap();
    assert_refused(&lab, &windows.id, 409, "game_busy").await;
    cleanup_gate.add_permits(2);
    wait_until("the end of the jobs", async || {
        scheduler.active_jobs_count() == 0 && scheduler.queue_len().await == 0
    })
    .await;
    let game = lab.game(GAME).await;
    assert_eq!((game.status, game.os_ready.windows, game.os_ready.linux), (GameStatus::Ready, true, true));
}

#[tokio::test]
async fn test_a_build_stays_until_a_cancelled_job_ends() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let gate = Arc::new(Semaphore::new(2));
    let runner = FakeBuildRunner::succeeding_when_released(Arc::clone(&gate));
    let lab = WebdavLab::with_storage_and_runner(&server, runner).await;
    add_game(&lab).await;
    let build = build_of(&compile(&lab).await, TargetOs::Linux);

    let scheduler = &lab.state.scheduler;
    scheduler.enqueue_targets(GAME.to_string(), true, vec![TargetOs::Windows]).await.unwrap();
    scheduler.start_background_loops();
    wait_until("the build", async || lab.runner.requested.lock().unwrap().len() == 3).await;
    scheduler.cancel_build(GAME).await.unwrap().unwrap();
    assert_eq!(lab.game(GAME).await.status, GameStatus::Ready);
    assert_refused(&lab, &build.id, 409, "game_busy").await;
    gate.add_permits(1);
    wait_until("the end of the job", async || scheduler.active_jobs_count() == 0).await;
    delete_well(&lab, &build.id).await;
}

#[tokio::test]
async fn test_a_build_stays_while_it_is_exported() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = webdav_lab(&server).await;
    let game = lab.game(GAME).await;
    let (windows, linux) = (build_of(&game, TargetOs::Windows), build_of(&game, TargetOs::Linux));
    server.fail_next("COPY", Fault::AnswerLate(Duration::from_secs(2)));
    let export = format!("/api/v1/games/{GAME}/export-cloud");
    let request = json!({ "artifact_id": linux.id, "background": true });
    let (status, answer) = lab.send(Method::POST, &export, request).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{answer}");
    assert_refused(&lab, &linux.id, 409, "build_in_use").await;
    delete_well(&lab, &windows.id).await;

    wait_until("the export", async || {
        lab.get("/api/v1/cloud/exports").await[0]["status"] == json!("completed")
    })
    .await;
    delete_well(&lab, &linux.id).await;
    let mut stored = server.stored_files();
    stored.retain(|file| *file != rom_of(&game));
    assert!(matches!(&stored[..], [export] if export.contains("/downloads/")), "the export stays: {stored:?}");
}

#[tokio::test]
async fn test_an_export_to_google_drive_and_a_deletion_never_share_a_build() {
    let (lab, _drive) = google_lab().await;
    let build = build_of(&lab.game(GAME).await, TargetOs::Linux);
    let uses = &lab.state.scheduler.build_uses;
    let export = format!("/api/v1/games/{GAME}/export-cloud");
    let request = json!({ "artifact_id": build.id });

    let (first, second) = (uses.read(&build.id).unwrap(), uses.read(&build.id).unwrap());
    drop(first);
    assert_refused(&lab, &build.id, 409, "build_in_use").await;
    drop(second);

    let deleting = uses.delete(&build.id).unwrap();
    let (status, error) = lab.send(Method::POST, &export, request.clone()).await;
    assert_eq!((status, &error["code"]), (StatusCode::NOT_FOUND, &json!("build_not_found")));
    drop(deleting);

    lab.post(&export, request).await;
    delete_well(&lab, &build.id).await;
}

#[tokio::test]
async fn test_a_download_that_started_gets_the_whole_build() {
    let lab = local_lab().await;
    let build = build_of(&lab.game(GAME).await, TargetOs::Linux);
    let content = std::fs::read(&build.file_path).unwrap();
    let uri = format!("/api/v1/games/{GAME}/download?artifact_id={}", build.id);
    let link = lab.post(&uri, Value::Null).await["url"].as_str().unwrap().to_string();
    let get = async || {
        let request = Request::get(&link).body(Body::empty()).unwrap();
        lab.app.clone().oneshot(request).await.unwrap()
    };
    let download = get().await;
    delete_well(&lab, &build.id).await;
    assert!(!exists(&build.file_path));
    assert_eq!(download.into_body().collect().await.unwrap().to_bytes(), content);
    assert_eq!(get().await.status(), StatusCode::NOT_FOUND);
}

// Pending uploads

#[tokio::test]
async fn test_a_build_that_waits_for_its_upload_does_not_change() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = webdav_lab(&server).await;
    let game = lab.game(GAME).await;
    let (windows, linux) = (build_of(&game, TargetOs::Windows), build_of(&game, TargetOs::Linux));
    server.fail_next("PUT", Fault::Refuse(507));
    lab.state.scheduler.enqueue_targets(GAME.to_string(), true, vec![TargetOs::Windows]).await.unwrap();
    lab.state.scheduler.start_background_loops();
    wait_until("the job", async || !lab.game(GAME).await.pending_uploads.is_empty()).await;
    wait_until("its end", async || delete(&lab, &linux.id).await.0 == StatusCode::OK).await;

    let game = delete_well(&lab, &windows.id).await;
    assert_eq!((game.builds.len(), game.pending_uploads.len()), (0, 1));
    assert_eq!((game.status, game.has_build), (GameStatus::Failed, false));
    assert!(game.error_diagnosis.unwrap().starts_with("The build is ready"));

    lab.state.scheduler.upload_due(Utc::now() + TimeDelta::minutes(2)).await;
    let game = lab.game(GAME).await;
    assert_eq!((game.status, game.builds.len(), game.error_diagnosis), (GameStatus::Ready, 1, None));
    assert!(game.os_ready.windows && !game.os_ready.linux);
}

/// A game whose last build for Windows waits for its upload.
async fn with_a_waiting_build(server: &FakeWebdavServer) -> (WebdavLab, String) {
    let lab = WebdavLab::with_storage(server).await;
    add_game(&lab).await;
    let only_windows = json!({ "windows": true, "linux": false, "steamdeck": false, "macos": false });
    lab.show(json!({ "target_os": only_windows })).await;
    server.fail_next("PUT", Fault::Refuse(507));
    let id = compile(&lab).await.pending_uploads[0].id.clone();
    (lab, id)
}

#[tokio::test]
async fn test_a_build_that_is_deleted_just_after_its_upload_is_not_shown() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let (lab, _) = with_a_waiting_build(&server).await;
    // Between the moment when it is stored and the one when its game shows it
    let deleted = "CREATE TRIGGER deleted AFTER DELETE ON cloud_packages \
        BEGIN DELETE FROM build_artifacts WHERE id = OLD.id; END";
    sqlx::query(deleted).execute(&lab.pool).await.unwrap();
    lab.state.scheduler.upload_due(Utc::now() + TimeDelta::minutes(2)).await;
    let game = lab.game(GAME).await;
    assert_eq!((game.builds.len(), game.pending_uploads.len()), (0, 0));
    assert!(!game.has_build && !game.os_ready.windows, "{:?}", game.status);
}

#[tokio::test]
async fn test_a_deleted_build_is_not_uploaded_again() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let (lab, id) = with_a_waiting_build(&server).await;
    let no_deletion = "CREATE TRIGGER stays BEFORE DELETE ON cloud_packages \
        BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END";
    sqlx::query(no_deletion).execute(&lab.pool).await.unwrap();
    lab.state.scheduler.upload_due(Utc::now() + TimeDelta::minutes(2)).await;
    let game = lab.game(GAME).await;
    assert_eq!((game.builds.len(), game.pending_uploads.len()), (1, 1), "stored, and still written down");
    // As if the server stopped before it deleted the package
    let folder = lab.state.cloud_packages.folder_of(&id);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join(&game.pending_uploads[0].file_name), b"package").unwrap();
    sqlx::query("DROP TRIGGER stays").execute(&lab.pool).await.unwrap();

    delete_well(&lab, &id).await;
    lab.state.scheduler.upload_due(Utc::now() + TimeDelta::minutes(5)).await;
    let game = lab.game(GAME).await;
    assert_eq!((game.builds.len(), game.pending_uploads.len()), (0, 0));
    assert_eq!(server.stored_files(), [rom_of(&game)]);
}

// The automatic update

#[tokio::test]
async fn test_the_automatic_update_does_not_bring_back_a_deleted_build() {
    let mut lab = local_lab().await;
    lab.show(json!({ "auto_recompile": true })).await;
    add_older(&lab, "older", &write_build(&lab, "older.zip"), 1).await;
    let game = lab.game(GAME).await;
    let newest = build_of(&game, TargetOs::Windows);
    assert_eq!(newest.commit_hash, NEWEST);
    assert_eq!(delete_well(&lab, &newest.id).await.status, GameStatus::UpdateAvailable);

    // Also after a restart
    lab.restart(CloudStorageRegistry::with_providers(vec![]));
    lab.state.scheduler.run_periodic_check(0).await;
    let game = lab.game(GAME).await;
    assert_eq!((game.status, game.builds.len()), (GameStatus::UpdateAvailable, 2), "{:?}", game.logs);
    assert_eq!(lab.state.scheduler.queue_len().await, 0);

    // A build that an administrator asks for works, and a newer version is built as always
    let change = &mut |game: &mut Game| {
        game.deleted_builds[0].commit_hash = "0ther00".to_string();
        true
    };
    lab.state.game_repo.update(GAME, change).await.unwrap();
    lab.state.scheduler.run_periodic_check(0).await;
    assert_eq!(lab.game(GAME).await.status, GameStatus::Queued);
}

#[tokio::test]
async fn test_the_automatic_update_of_another_platform_leaves_out_the_deleted_one() {
    let lab = local_lab().await;
    lab.show(json!({ "auto_recompile": true })).await;
    let linux = build_of(&lab.game(GAME).await, TargetOs::Linux);
    delete_well(&lab, &linux.id).await;
    // Nothing to update: the other platform has the newest version
    lab.state.scheduler.run_periodic_check(0).await;
    assert_eq!(lab.game(GAME).await.status, GameStatus::Ready);

    sqlx::query("UPDATE build_artifacts SET commit_hash = ?").bind(OLDER).execute(&lab.pool).await.unwrap();
    lab.state.scheduler.run_periodic_check(0).await;
    assert_eq!(lab.game(GAME).await.status, GameStatus::Queued);
    let jobs = lab.state.game_repo.list_jobs().await.unwrap();
    assert_eq!(jobs[0].targets, Some(vec![TargetOs::Windows]));
}

#[tokio::test]
async fn test_the_automatic_update_leaves_a_game_without_builds_alone() {
    let lab = local_lab().await;
    lab.show(json!({ "auto_recompile": true })).await;
    for build in lab.game(GAME).await.builds {
        delete_well(&lab, &build.id).await;
    }
    lab.state.scheduler.run_periodic_check(0).await;
    assert_eq!(lab.game(GAME).await.status, GameStatus::Uncompiled);
    assert_eq!(lab.state.scheduler.queue_len().await, 0);
}
