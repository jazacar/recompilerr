//! Builds that are finished but could not be uploaded: they stay on the server, and only their upload is
//! tried again.

#[allow(dead_code)]
mod fakes;

use std::sync::Arc;

use async_trait::async_trait;
use axum::http::{Method, StatusCode};
use chrono::{DateTime, TimeDelta, Utc};
use recompilerr_server::api::handlers::games_handler::perform_delete_game;
use recompilerr_server::data::model::build_artifact::BuildArtifact;
use recompilerr_server::data::model::game::Game;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::data::repo::artifact_repository::ArtifactRepository;
use recompilerr_server::data::repo::repo_error::RepoError;
use serde_json::{json, Value};
use std::time::Duration;

use fakes::fake_webdav_server::{FakeWebdavServer, Fault, Flavor};
use fakes::sample_rom::sample_rom;
use fakes::webdav_lab::{path_of, wait_until, WebdavLab, ZIP_PASSWORD};

const GAME: &str = "sample";

async fn new_game(server: &FakeWebdavServer) -> WebdavLab {
    let lab = WebdavLab::with_storage(server).await;
    let only_windows = json!({ "windows": true, "linux": false, "steamdeck": false, "macos": false });
    lab.show(json!({ "target_os": only_windows })).await;
    lab.upload("Sample", &sample_rom("synthetic rom", None)).await;
    lab
}

async fn build(lab: &WebdavLab) -> Game {
    lab.state.scheduler.execute_build_job(GAME.to_string()).await;
    lab.game(GAME).await
}

/// A game whose only build could not be uploaded.
async fn with_a_waiting_build(server: &FakeWebdavServer) -> (WebdavLab, Game) {
    let lab = new_game(server).await;
    server.fail_next("PUT", Fault::Refuse(507));
    let game = build(&lab).await;
    assert_eq!(game.pending_uploads.len(), 1, "{:?}", game.logs);
    (lab, game)
}

async fn upload_after(lab: &WebdavLab, minutes: i64) -> Game {
    lab.state.scheduler.upload_due(Utc::now() + TimeDelta::minutes(minutes)).await;
    lab.game(GAME).await
}

/// How long the first upload of a game waits for its next attempt.
fn minutes_left(game: &Game) -> i64 {
    let next = DateTime::parse_from_rfc3339(&game.pending_uploads[0].next_attempt_at).unwrap();
    ((next.to_utc() - Utc::now()).as_seconds_f64() / 60.0).round() as i64
}

async fn builds(lab: &WebdavLab) -> Vec<BuildArtifact> {
    lab.state.artifact_repo.list_by_game(GAME).await.unwrap()
}

fn compiled(lab: &WebdavLab) -> usize {
    lab.runner.requested.lock().unwrap().len()
}

/// The packages on the disk of the server.
fn kept(lab: &WebdavLab) -> usize {
    lab.local_uploads()
}

/// The ROM, and the builds of the library. Nothing else is in the storage.
async fn assert_only_known_files(lab: &WebdavLab, server: &FakeWebdavServer) {
    let mut known: Vec<_> = builds(lab).await.iter().map(|build| path_of(&build.file_path)).collect();
    known.push(path_of(lab.game(GAME).await.rom_path.as_deref().unwrap()));
    let mut stored = server.stored_files();
    known.sort();
    stored.sort();
    assert_eq!(stored, known);
}

#[tokio::test]
async fn test_only_the_upload_is_tried_again() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let (lab, game) = with_a_waiting_build(&server).await;
    assert_eq!((game.status, game.has_build, kept(&lab)), (GameStatus::Failed, false, 1));
    let diagnosis = game.error_diagnosis.unwrap();
    assert!(diagnosis.starts_with("The build is ready") && diagnosis.contains("disk of the server"), "{diagnosis}");
    assert!(diagnosis.contains("(0.1 GB)"), "a small package is not nothing: {diagnosis}");
    let waiting = &game.pending_uploads[0];
    assert_eq!((waiting.attempts, waiting.target_os), (1, TargetOs::Windows));
    assert!(waiting.size_bytes > 0 && waiting.last_error.is_some());
    let (_, seen) = lab.send_as(&lab.user, Method::GET, &format!("/api/v1/games/{GAME}"), Value::Null).await;
    assert_eq!(seen["pending_uploads"][0]["attempts"], json!(1));
    assert_eq!(seen["pending_uploads"][0]["last_error"], Value::Null);
    let (error, seen) = (waiting.last_error.as_deref().unwrap(), seen.to_string());
    assert!(!seen.contains(error), "only for administrators: {seen}");

    // Not before its time
    assert_eq!(upload_after(&lab, 0).await.pending_uploads.len(), 1);
    server.fail_next("PUT", Fault::Refuse(507));
    assert_eq!(minutes_left(&lab.game(GAME).await), 1);
    let game = upload_after(&lab, 2).await;
    assert_eq!((game.pending_uploads[0].attempts, minutes_left(&game)), (2, 5));
    assert_eq!(upload_after(&lab, 4).await.pending_uploads.len(), 1);

    let game = upload_after(&lab, 6).await;
    assert_eq!((game.status, game.has_build), (GameStatus::Ready, true), "{:?}", game.logs);
    assert_eq!((game.error_diagnosis, game.pending_uploads.len()), (None, 0));
    assert!(game.os_ready.windows);
    let stored = builds(&lab).await;
    assert_eq!((stored.len(), &stored[0].id), (1, &waiting.id));
    // What the failed attempts left can still be deleted, so they never share a folder
    assert!(!stored[0].file_path.contains(&waiting.id), "{}", stored[0].file_path);
    assert_eq!((compiled(&lab), kept(&lab)), (1, 0));
    assert_only_known_files(&lab, &server).await;
}

#[tokio::test]
async fn test_a_waiting_build_survives_a_restart() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let (mut lab, _) = with_a_waiting_build(&server).await;
    lab.restart_after_a_crash().await;
    let orphan = lab.state.config.uploads_dir().join("pending_art-orphan");
    std::fs::create_dir_all(&orphan).unwrap();
    lab.state.scheduler.clean_leftovers().await;
    assert_eq!(kept(&lab), 1, "only the one without a row is deleted");

    // At once, without waiting for its time
    let game = upload_after(&lab, 0).await;
    assert_eq!((game.status, builds(&lab).await.len()), (GameStatus::Ready, 1));
    assert_eq!((compiled(&lab), kept(&lab)), (1, 0));
}

#[tokio::test]
async fn test_a_restart_during_the_first_upload_does_not_build_again() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let mut lab = new_game(&server).await;
    server.fail_next("PUT", Fault::AnswerLate(Duration::from_secs(3)));
    lab.state.game_repo.save_job(GAME, true, None, None, None).await.unwrap();
    let scheduler = lab.state.scheduler.clone();
    let job = tokio::spawn(async move { scheduler.execute_build_job(GAME.to_string()).await });
    wait_until("the upload", async || !lab.waiting_files().await.is_empty()).await;
    job.abort();
    let _ = job.await;
    lab.restart_after_a_crash().await;
    lab.state.scheduler.clean_leftovers().await;
    lab.state.scheduler.recover_interrupted_jobs().await.unwrap();

    let game = lab.game(GAME).await;
    assert_eq!((game.status, game.pending_uploads.len()), (GameStatus::Failed, 1), "{:?}", game.logs);
    assert!(lab.state.game_repo.list_jobs().await.unwrap().is_empty());
    let game = upload_after(&lab, 0).await;
    assert_eq!((game.status, compiled(&lab)), (GameStatus::Ready, 1), "{:?}", game.logs);
}

#[tokio::test]
async fn test_a_locked_database_never_loses_a_waiting_build() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let (lab, _) = with_a_waiting_build(&server).await;
    // The upload works, and nothing about it can be written for longer than the wait of SQLite
    let lock = lab.pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let unlock = async {
        tokio::time::sleep(Duration::from_secs(12)).await;
        lock.rollback().await.unwrap();
    };
    tokio::join!(lab.state.scheduler.upload_due(Utc::now() + TimeDelta::minutes(2)), unlock);
    let game = upload_after(&lab, 10).await;
    assert_eq!((game.status, builds(&lab).await.len(), kept(&lab)), (GameStatus::Ready, 1, 0));
    assert_eq!(compiled(&lab), 1);
}

#[tokio::test]
async fn test_a_waiting_build_can_be_retried_or_discarded_at_once() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let (lab, game) = with_a_waiting_build(&server).await;
    let retry = format!("/api/v1/games/{GAME}/pending-uploads/retry");
    let discard = format!("/api/v1/games/{GAME}/pending-uploads/{}", game.pending_uploads[0].id);
    for (method, uri) in [(Method::POST, &retry), (Method::DELETE, &discard)] {
        assert_eq!(lab.send_as(&lab.user, method, uri, Value::Null).await.0, StatusCode::FORBIDDEN);
    }

    lab.post(&retry, Value::Null).await;
    assert_eq!(upload_after(&lab, 0).await.status, GameStatus::Ready);
    for (method, uri) in [(Method::POST, &retry), (Method::DELETE, &discard)] {
        let (status, error) = lab.send(method, uri, Value::Null).await;
        assert_eq!((status, &error["code"]), (StatusCode::NOT_FOUND, &json!("pending_upload_not_found")));
    }

    let (lab, game) = with_a_waiting_build(&server).await;
    let discard = format!("/api/v1/games/{GAME}/pending-uploads/{}", game.pending_uploads[0].id);
    let (status, game) = lab.send(Method::DELETE, &discard, Value::Null).await;
    assert_eq!((status, &game["pending_uploads"]), (StatusCode::OK, &json!([])));
    assert_eq!((&game["error_diagnosis"], kept(&lab)), (&Value::Null, 0));
    assert_ne!(game["status"], json!("failed"));
}

#[tokio::test]
async fn test_a_build_that_is_discarded_during_its_upload_leaves_nothing() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let (lab, game) = with_a_waiting_build(&server).await;
    server.fail_next("PUT", Fault::AnswerLate(Duration::from_millis(500)));
    let discard = async {
        wait_until("the upload", async || !lab.waiting_files().await.is_empty()).await;
        lab.state.scheduler.discard_upload(GAME, &game.pending_uploads[0].id).await.unwrap()
    };
    let (_, is_discarded) = tokio::join!(upload_after(&lab, 2), discard);
    assert!(is_discarded.is_some());
    assert_eq!((builds(&lab).await.len(), kept(&lab)), (0, 0));
    assert_only_known_files(&lab, &server).await;
}

#[tokio::test]
async fn test_a_newer_build_replaces_the_one_that_waits() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let (lab, old) = with_a_waiting_build(&server).await;
    let game = build(&lab).await;
    assert_eq!((game.status, game.pending_uploads.len(), kept(&lab)), (GameStatus::Ready, 0, 0));
    let stored = builds(&lab).await;
    assert_eq!(stored.len(), 1);
    assert_ne!(stored[0].id, old.pending_uploads[0].id);

    // A game with an older build stays usable
    server.fail_next("PUT", Fault::Refuse(507));
    let game = build(&lab).await;
    assert!(game.has_build && game.status != GameStatus::Failed, "{:?}", game.status);
    assert_eq!(game.pending_uploads.len(), 1);
}

#[tokio::test]
async fn test_a_deleted_game_takes_its_waiting_build_with_it() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let (lab, _) = with_a_waiting_build(&server).await;
    lab.delete_game(GAME).await;
    assert_eq!(kept(&lab), 0);
    lab.state.scheduler.upload_due(Utc::now() + TimeDelta::minutes(2)).await;
    assert_eq!(server.stored_files(), [""; 0]);
}

#[tokio::test]
async fn test_the_password_of_a_waiting_build_cannot_change() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = new_game(&server).await; // its ROM has no password
    lab.show(json!({ "cloud_zip_password": ZIP_PASSWORD, "cloud_encrypt_files": true })).await;
    server.fail_next("PUT", Fault::Refuse(507));
    assert_eq!(build(&lab).await.pending_uploads.len(), 1);
    let (status, error) = lab.save(json!({ "cloud_zip_password": "OtherZip99!" })).await;
    assert_eq!((status, &error["code"]), (StatusCode::CONFLICT, &json!("zip_password_in_use")));
}

#[tokio::test]
async fn test_a_build_that_is_cancelled_during_its_upload_leaves_nothing() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = new_game(&server).await;
    server.fail_next("PUT", Fault::AnswerLate(Duration::from_secs(2)));
    lab.state.scheduler.start_background_loops();
    lab.state.scheduler.enqueue_recompile(GAME.to_string(), true).await.unwrap();
    wait_until("the upload", async || !lab.waiting_files().await.is_empty()).await;
    lab.post(&format!("/api/v1/games/{GAME}/cancel"), Value::Null).await;
    wait_until("the end of the job", async || kept(&lab) == 0).await;
    let game = lab.game(GAME).await;
    assert_eq!((game.pending_uploads.len(), builds(&lab).await.len()), (0, 0));
    assert!(!game.status.is_working(), "{:?}", game.status);
}

#[tokio::test]
async fn test_the_automatic_update_does_not_build_what_waits() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let (lab, mut game) = with_a_waiting_build(&server).await;
    let enabled = lab.state.settings_repo.get_settings().await.unwrap().target_os;
    assert_eq!(game.targets_to_update(&enabled), []);
    game.pending_uploads[0].commit_hash = "0ld0ld0".to_string();
    assert_eq!(game.targets_to_update(&enabled), [TargetOs::Windows]);
}

#[tokio::test]
async fn test_a_stored_build_is_not_uploaded_again_if_its_package_stays_written_down() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let (lab, _) = with_a_waiting_build(&server).await;
    let no_deletion = "CREATE TRIGGER stays BEFORE DELETE ON cloud_packages \
        BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END";
    sqlx::query(no_deletion).execute(&lab.pool).await.unwrap();
    let game = upload_after(&lab, 2).await;
    assert_eq!((game.status, game.pending_uploads.len()), (GameStatus::Ready, 1));

    // As if the server stopped before it deleted the file
    let waiting = &game.pending_uploads[0];
    let folder = lab.state.cloud_packages.folder_of(&waiting.id);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join(&waiting.file_name), b"package").unwrap();
    sqlx::query("DROP TRIGGER stays").execute(&lab.pool).await.unwrap();
    server.take_requests();
    let game = upload_after(&lab, 2).await;
    assert_eq!((game.status, game.pending_uploads.len()), (GameStatus::Ready, 0));
    assert_eq!((server.take_requests(), builds(&lab).await.len(), kept(&lab)), (vec![], 1, 0));
}

/// The real builds, but the list of a game only arrives after a running upload had time to end.
struct SlowList(Arc<dyn ArtifactRepository>);

#[async_trait]
impl ArtifactRepository for SlowList {
    async fn list_by_game(&self, game_id: &str) -> Result<Vec<BuildArtifact>, RepoError> {
        let builds = self.0.list_by_game(game_id).await;
        for _ in 0..100 {
            if !self.0.list_by_game(game_id).await?.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        builds
    }

    async fn find_by_id(&self, id: &str) -> Result<Option<BuildArtifact>, RepoError> {
        self.0.find_by_id(id).await
    }

    async fn find_current_for_game_os(
        &self,
        game_id: &str,
        target_os: TargetOs,
    ) -> Result<Option<BuildArtifact>, RepoError> {
        self.0.find_current_for_game_os(game_id, target_os).await
    }

    async fn insert_and_mark_current(&self, build: &BuildArtifact) -> Result<BuildArtifact, RepoError> {
        self.0.insert_and_mark_current(build).await
    }

    async fn insert_raw(&self, build: &BuildArtifact) -> Result<BuildArtifact, RepoError> {
        self.0.insert_raw(build).await
    }

    async fn enforce_retention(&self, game_id: &str, retention: &str) -> Result<Vec<BuildArtifact>, RepoError> {
        self.0.enforce_retention(game_id, retention).await
    }

    async fn delete_by_game(&self, game_id: &str) -> Result<Vec<BuildArtifact>, RepoError> {
        self.0.delete_by_game(game_id).await
    }

    async fn uses_file(&self, file_path: &str) -> Result<bool, RepoError> {
        self.0.uses_file(file_path).await
    }
}

#[tokio::test]
async fn test_an_upload_that_ends_while_its_game_is_deleted_leaves_nothing() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let (lab, _) = with_a_waiting_build(&server).await;
    let mut state = lab.state.clone();
    state.artifact_repo = Arc::new(SlowList(Arc::clone(&lab.state.artifact_repo)));
    server.fail_next("PUT", Fault::AnswerLate(Duration::from_millis(500)));
    let delete = async {
        wait_until("the upload", async || !lab.waiting_files().await.is_empty()).await;
        perform_delete_game(&state, GAME).await.unwrap();
    };
    tokio::join!(lab.state.scheduler.upload_due(Utc::now() + TimeDelta::minutes(2)), delete);
    assert_eq!((builds(&lab).await.len(), kept(&lab)), (0, 0));
    assert_eq!(server.stored_files(), [""; 0]);
}

/// The upload of a platform fails, and its next attempt works during the upload of the next platform,
/// when the job does not read its game again.
#[tokio::test]
async fn test_a_job_never_hides_a_build_that_was_stored_meanwhile() {
    for is_linux_stored in [true, false] {
        let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
        let lab = WebdavLab::with_storage(&server).await;
        let platforms = json!({ "windows": true, "linux": true, "steamdeck": false, "macos": false });
        lab.show(json!({ "target_os": platforms })).await;
        lab.upload("Sample", &sample_rom("synthetic rom", None)).await;

        server.fail_next("PUT", Fault::Refuse(507));
        server.fail_next("PUT", Fault::AnswerLate(Duration::from_secs(3)));
        let meanwhile = async {
            let is_uploading = async || compiled(&lab) == 2 && !lab.waiting_files().await.is_empty();
            wait_until("the upload of Linux", is_uploading).await;
            let game = upload_after(&lab, 2).await;
            assert_eq!((game.status, builds(&lab).await.len()), (GameStatus::Recompiling, 1));
            assert_eq!(builds(&lab).await[0].target_os, TargetOs::Windows);
            if !is_linux_stored {
                server.fail_next("MOVE", Fault::Refuse(507));
            }
        };
        let (game, ()) = tokio::join!(build(&lab), meanwhile);
        assert_eq!(builds(&lab).await.len(), 1 + usize::from(is_linux_stored));
        assert_eq!(game.status, GameStatus::Ready, "{is_linux_stored}: {:?}", game.error_diagnosis);
        assert_eq!((game.has_build, game.os_ready.windows, game.os_ready.linux), (true, true, is_linux_stored));
        assert!(game.latest_build_at.is_some() && game.latest_build_size_bytes > 0);
        assert_eq!(game.pending_uploads.len(), usize::from(!is_linux_stored));
        assert_eq!(game.error_diagnosis.is_none(), is_linux_stored, "Linux still waits");
    }
}

#[tokio::test]
async fn test_a_restart_shows_a_build_that_was_already_stored() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let (mut lab, _) = with_a_waiting_build(&server).await;
    // As if the server stopped just after it stored the build
    let no_change = "CREATE TRIGGER stays BEFORE UPDATE ON games BEGIN SELECT RAISE(ABORT, 'stopped'); END";
    sqlx::query(no_change).execute(&lab.pool).await.unwrap();
    let game = upload_after(&lab, 2).await;
    assert_eq!((game.status, builds(&lab).await.len()), (GameStatus::Failed, 1));
    sqlx::query("DROP TRIGGER stays").execute(&lab.pool).await.unwrap();

    lab.restart_after_a_crash().await;
    lab.state.scheduler.clean_leftovers().await;
    let game = lab.game(GAME).await;
    assert_eq!((game.status, game.has_build, game.error_diagnosis), (GameStatus::Ready, true, None));
    assert!(game.os_ready.windows);
}

#[tokio::test]
async fn test_a_restart_at_the_end_of_a_job_shows_its_stored_build() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let mut lab = new_game(&server).await;
    server.fail_next("PUT", Fault::AnswerLate(Duration::from_secs(1)));
    let stop = async {
        wait_until("the upload", async || !lab.waiting_files().await.is_empty()).await;
        let no_change = "CREATE TRIGGER stays BEFORE UPDATE ON games BEGIN SELECT RAISE(ABORT, 'stopped'); END";
        sqlx::query(no_change).execute(&lab.pool).await.unwrap();
    };
    let (game, ()) = tokio::join!(build(&lab), stop);
    assert_eq!((game.status, game.has_build, builds(&lab).await.len()), (GameStatus::Recompiling, false, 1));
    sqlx::query("DROP TRIGGER stays").execute(&lab.pool).await.unwrap();
    lab.state.game_repo.save_job(GAME, true, Some(&[]), None, None).await.unwrap();

    lab.restart_after_a_crash().await;
    lab.state.scheduler.clean_leftovers().await;
    lab.state.scheduler.recover_interrupted_jobs().await.unwrap();
    let game = lab.game(GAME).await;
    assert_eq!((game.status, game.has_build, game.os_ready.windows), (GameStatus::Ready, true, true));
    assert_eq!(compiled(&lab), 1);
}

#[tokio::test]
async fn test_a_stored_build_is_not_discarded_as_if_it_was_waiting() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let (lab, game) = with_a_waiting_build(&server).await;
    // The build is in the library, and its package is not forgotten yet
    let no_deletion = "CREATE TRIGGER stays BEFORE DELETE ON cloud_packages \
        BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END";
    sqlx::query(no_deletion).execute(&lab.pool).await.unwrap();
    assert_eq!(upload_after(&lab, 2).await.pending_uploads.len(), 1);
    sqlx::query("DROP TRIGGER stays").execute(&lab.pool).await.unwrap();

    let discard = format!("/api/v1/games/{GAME}/pending-uploads/{}", game.pending_uploads[0].id);
    let (status, error) = lab.send(Method::DELETE, &discard, Value::Null).await;
    assert_eq!((status, &error["code"]), (StatusCode::NOT_FOUND, &json!("pending_upload_not_found")));
    let game = lab.game(GAME).await;
    assert_eq!((game.status, game.pending_uploads.len(), builds(&lab).await.len()), (GameStatus::Ready, 0, 1));
}

#[tokio::test]
async fn test_a_waiting_build_does_not_change_during_a_change_of_storage() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let (lab, game) = with_a_waiting_build(&server).await;
    let uploads = format!("/api/v1/games/{GAME}/pending-uploads");
    let (retry, discard) = (format!("{uploads}/retry"), format!("{uploads}/{}", game.pending_uploads[0].id));
    let next = lab.game(GAME).await.pending_uploads[0].next_attempt_at.clone();
    let closed = lab.state.storage_gate.close().await;
    for (method, uri) in [(Method::POST, &retry), (Method::DELETE, &discard)] {
        let answer = tokio::time::timeout(Duration::from_millis(500), lab.send(method, uri, Value::Null)).await;
        assert!(answer.is_err(), "{uri}");
    }
    let game = lab.game(GAME).await;
    assert_eq!((game.pending_uploads.len(), &game.pending_uploads[0].next_attempt_at), (1, &next));
    drop(closed);
    // The client left, but the deletion goes on
    wait_until("the deletion", async || lab.game(GAME).await.pending_uploads.is_empty()).await;
    wait_until("the new status", async || lab.game(GAME).await.error_diagnosis.is_none()).await;
}
