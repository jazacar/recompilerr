//! Builds of the games in a WebDAV storage: their ROM, their packages, downloads and deletions.

#[allow(dead_code)]
mod fakes;

use std::io::{Cursor, Read};
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::header::CONTENT_LENGTH;
use axum::http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use recompilerr_server::data::local::database::init_database;
use recompilerr_server::data::model::build_artifact::BuildArtifact;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::data::repo::artifact_repository::ArtifactRepository;
use recompilerr_server::data::repo::artifact_repository_impl::ArtifactRepositoryImpl;
use recompilerr_server::data::repo::game_repository::GameRepository;
use recompilerr_server::data::repo::game_repository_impl::GameRepositoryImpl;
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::sync::Semaphore;
use tower::ServiceExt;
use zip::ZipArchive;

use fakes::fake_build_runner::FakeBuildRunner;
use fakes::fake_webdav_server::{FakeWebdavServer, Fault, Flavor};
use fakes::sample_game::sample_game;
use fakes::sample_rom::sample_rom;
use fakes::webdav_lab::{assert_logged, path_of, rom_of, wait_until, WebdavLab, ZIP_PASSWORD};

const GAME: &str = "sample";

/// A game with its ROM in WebDAV, which is only built for one platform.
async fn new_game(server: &FakeWebdavServer) -> WebdavLab {
    prepare(WebdavLab::with_storage(server).await).await
}

async fn prepare(lab: WebdavLab) -> WebdavLab {
    lab.show(json!({ "target_os": { "windows": true, "linux": false, "steamdeck": false, "macos": false } }))
        .await;
    lab.upload("Sample", &sample_rom("synthetic rom", None)).await;
    lab
}

async fn build(lab: &WebdavLab) -> GameStatus {
    lab.state.scheduler.execute_build_job(GAME.to_string()).await;
    lab.game(GAME).await.status
}

async fn builds(lab: &WebdavLab) -> Vec<BuildArtifact> {
    lab.state.artifact_repo.list_by_game(GAME).await.unwrap()
}

/// `None` if the body ends before its size.
async fn download(lab: &WebdavLab, build: &str) -> Option<Vec<u8>> {
    let request = Request::builder()
        .uri(format!("/api/v1/games/{GAME}/download?artifact_id={build}"))
        .header("authorization", format!("Bearer {}", lab.user))
        .body(Body::empty())
        .unwrap();
    let response = lab.app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let size: usize = response.headers()[CONTENT_LENGTH].to_str().unwrap().parse().unwrap();
    let content = response.into_body().collect().await.ok()?.to_bytes().to_vec();
    assert_eq!(content.len(), size);
    Some(content)
}

/// Whether the first file of a package can be read with this password, or without one.
fn opens(package: &[u8], password: Option<&str>) -> bool {
    let mut zip = ZipArchive::new(Cursor::new(package)).unwrap();
    let entry = match password {
        Some(password) => zip.by_index_decrypt(0, password.as_bytes()),
        None => zip.by_index(0),
    };
    entry.is_ok_and(|mut entry| entry.read_to_end(&mut Vec::new()).is_ok())
}

#[tokio::test]
async fn test_a_build_is_stored_without_a_password_and_can_be_downloaded() {
    for flavor in Flavor::ALL {
        let server = FakeWebdavServer::start(flavor).await;
        let lab = new_game(&server).await;
        let rom = rom_of(&lab.game(GAME).await);
        server.take_requests();
        assert_eq!(build(&lab).await, GameStatus::Ready, "{:?}", lab.game(GAME).await.logs);
        assert!(server.take_requests().contains(&format!("GET {rom}")));

        let stored = builds(&lab).await.remove(0);
        let path = path_of(&stored.file_path);
        assert_eq!(path, format!("Recompilerr/builds/{GAME}/{}/{}", stored.id, stored.file_name));
        assert_eq!(server.stored_files(), [path.clone(), rom]);
        let package = server.read(&path).unwrap();
        assert!(opens(&package, None));
        assert_eq!(download(&lab, &stored.id).await.unwrap(), package);

        let game = lab.get(&format!("/api/v1/games/{GAME}")).await;
        assert_eq!(game["builds"][0]["encrypted"], false);
        assert_eq!((lab.waiting_files().await, lab.local_uploads()), (vec![], 0));
    }
}

/// The ROM has no password, because it was there before.
#[tokio::test]
async fn test_a_build_has_the_password_only_if_the_encryption_is_on() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = new_game(&server).await;
    build(&lab).await;
    lab.set_encryption(true).await;
    assert_eq!(build(&lab).await, GameStatus::Ready);
    let stored = builds(&lab).await;
    assert_eq!(stored.iter().map(|build| build.encrypted).collect::<Vec<_>>(), [true, false]);
    let packages = [0, 1].map(|i| server.read(&path_of(&stored[i].file_path)).unwrap());
    assert!(opens(&packages[0], Some(ZIP_PASSWORD)) && !opens(&packages[0], None));
    assert!(opens(&packages[1], None));

    // Only a build has it
    let (status, error) = lab.save(json!({ "cloud_zip_password": "Another-Zip99!" })).await;
    assert_eq!((status, &error["code"]), (StatusCode::CONFLICT, &json!("zip_password_in_use")));
    assert_eq!(error["params"]["count"], json!(1), "{error}");

    // Off again, and the password is still there
    lab.show(json!({ "cloud_encrypt_files": false })).await;
    build(&lab).await;
    let last = builds(&lab).await.remove(0);
    assert!(!last.encrypted && opens(&server.read(&path_of(&last.file_path)).unwrap(), None));
}

/// So that a restart in the middle of the upload does not leave it there.
#[tokio::test]
async fn test_a_package_is_written_down_before_it_exists() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = new_game(&server).await;
    server.fail_next("PUT", Fault::AnswerLate(Duration::from_millis(500)));
    let written_down = async {
        wait_until("the package", async || !lab.waiting_files().await.is_empty()).await;
        assert_eq!(server.stored_files().len(), 1, "only the ROM");
        lab.waiting_files().await
    };
    let (_, written_down) = tokio::join!(build(&lab), written_down);
    assert_eq!(written_down, [builds(&lab).await.remove(0).file_path]);
}

#[tokio::test]
async fn test_the_zip_password_waits_for_the_end_of_a_build() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let gate = Arc::new(Semaphore::new(0));
    let runner = FakeBuildRunner::succeeding_when_released(Arc::clone(&gate));
    let lab = prepare(WebdavLab::with_storage_and_runner(&server, runner).await).await;
    lab.state.scheduler.start_background_loops();
    lab.state.scheduler.enqueue_recompile(GAME.to_string(), false).await.unwrap();
    wait_until("the build", async || !lab.runner.requested.lock().unwrap().is_empty()).await;
    // There was none before, so this build does not use it
    lab.set_encryption(false).await;
    let (status, error) = lab.save(json!({ "cloud_zip_password": "Another-Zip99!" })).await;
    assert_eq!((status, &error["code"]), (StatusCode::CONFLICT, &json!("storage_busy_work")));
    gate.add_permits(1);
    wait_until("the end", async || lab.game(GAME).await.status == GameStatus::Ready).await;
    wait_until("the password", async || {
        lab.save(json!({ "cloud_zip_password": "Another-Zip99!" })).await.0 == StatusCode::OK
    })
    .await;
}

#[tokio::test]
async fn test_a_download_goes_on_after_a_cut() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = new_game(&server).await;
    build(&lab).await;
    let stored = builds(&lab).await.remove(0);
    let package = server.read(&path_of(&stored.file_path)).unwrap();
    server.fail_next("GET", Fault::Cut(20));
    assert_eq!(download(&lab, &stored.id).await.unwrap(), package);

    // Another content cannot go after what was already sent
    server.disable_etags();
    server.disable_dates();
    server.fail_next("GET", Fault::Cut(20));
    assert_eq!(download(&lab, &stored.id).await, None);
}

/// By the client, with a new request for the rest.
#[tokio::test]
async fn test_a_download_of_a_build_can_be_resumed() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = new_game(&server).await;
    build(&lab).await;
    let stored = builds(&lab).await.remove(0);
    let path = path_of(&stored.file_path);
    let package = server.read(&path).unwrap();
    let ask = async |range: Option<&str>, etag: &str| {
        let mut request = Request::builder()
            .uri(format!("/api/v1/games/{GAME}/download?artifact_id={}", stored.id))
            .header("authorization", format!("Bearer {}", lab.user));
        if let Some(range) = range {
            request = request.header("range", range).header("if-range", etag);
        }
        let response = lab.app.clone().oneshot(request.body(Body::empty()).unwrap()).await.unwrap();
        let (parts, body) = response.into_parts();
        (parts.status, parts.headers, body.collect().await.unwrap().to_bytes().to_vec())
    };

    let (status, headers, _) = ask(None, "").await;
    assert_eq!((status, headers["accept-ranges"].to_str().unwrap()), (StatusCode::OK, "bytes"));
    let etag = headers["etag"].to_str().unwrap();
    let (status, headers, rest) = ask(Some("bytes=20-"), etag).await;
    assert_eq!(status, StatusCode::PARTIAL_CONTENT);
    let range = format!("bytes 20-{}/{}", package.len() - 1, package.len());
    assert_eq!(headers["content-range"].to_str().unwrap(), range);
    assert!(rest == package[20..]);

    // The start of one file never gets the end of another
    let other = vec![7; package.len()];
    server.write(&path, &other);
    let (status, _, whole) = ask(Some("bytes=20-"), etag).await;
    assert_eq!(status, StatusCode::OK);
    assert!(whole == other);
}

#[tokio::test]
async fn test_a_package_that_is_not_stored_leaves_nothing_in_webdav_and_keeps_the_earlier_build() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = new_game(&server).await;
    build(&lab).await;
    let (before, files) = (builds(&lab).await, server.stored_files());

    server.fail_next("PUT", Fault::Refuse(507));
    build(&lab).await;
    assert_logged(&lab.game(GAME).await, "no space left");
    let no_row = "CREATE TRIGGER full_disk BEFORE INSERT ON build_artifacts \
        BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END";
    sqlx::query(no_row).execute(&lab.pool).await.unwrap();
    server.take_requests();
    build(&lab).await;
    assert!(server.take_requests().iter().any(|request| request.starts_with("MOVE")));

    assert_eq!(builds(&lab).await.len(), before.len());
    assert_eq!(server.stored_files(), files);
    assert_eq!(folders_of_builds(&server).len(), 1);
    // The newest one waits for its next upload
    assert_eq!((lab.waiting_files().await, lab.local_uploads()), (vec![], 1));
}

/// The names of the folders in the one of the game.
fn folders_of_builds(server: &FakeWebdavServer) -> Vec<String> {
    let folder = format!("Recompilerr/builds/{GAME}/");
    let paths = server.paths();
    let names = paths.iter().filter_map(|path| path.strip_prefix(&folder));
    names.filter(|name| !name.is_empty() && !name.contains('/')).map(String::from).collect()
}

#[tokio::test]
async fn test_old_builds_and_deleted_games_go_to_the_trash_with_their_folders() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = new_game(&server).await;
    lab.show(json!({ "retention": "last1" })).await;
    build(&lab).await;
    let first = builds(&lab).await.remove(0);
    build(&lab).await;
    let second = builds(&lab).await.remove(0);
    assert_eq!(folders_of_builds(&server), std::slice::from_ref(&second.id));
    assert_eq!(server.trash(), [path_of(&first.file_path)]);

    // Something of the user in the folder of a build
    let notes = format!("Recompilerr/builds/{GAME}/{}/notes.txt", second.id);
    server.write(&notes, b"notes");
    let rom = rom_of(&lab.game(GAME).await);
    lab.delete_game(GAME).await;
    wait_until("the deletions", async || lab.waiting_files().await.is_empty()).await;
    assert_eq!(server.stored_files(), [notes]);
    assert!(server.trash().contains(&rom) && server.trash().contains(&path_of(&second.file_path)));
}

/// The server stops before it takes a stored build out of the files to delete, or before the build is
/// in the database.
#[tokio::test]
async fn test_a_restart_only_deletes_the_packages_without_a_build() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = new_game(&server).await;
    build(&lab).await;
    let files = server.stored_files();
    let stored = builds(&lab).await.remove(0);
    let lost = stored.file_path.replace(&stored.id, "art-lost");
    server.create_folder(&format!("Recompilerr/builds/{GAME}/art-lost"));
    server.write(&path_of(&lost), b"package");
    for file in [&stored.file_path, &lost] {
        lab.state.cloud_deletions.expect(file).await.unwrap();
    }
    lab.first_round().await;
    assert_eq!(server.stored_files(), files);
    assert_eq!(folders_of_builds(&server), [stored.id]);
}

#[tokio::test]
async fn test_a_build_without_its_rom_says_why() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = new_game(&server).await;
    server.remove(&rom_of(&lab.game(GAME).await));
    assert_eq!(build(&lab).await, GameStatus::Failed);
    assert_logged(&lab.game(GAME).await, "The file does not exist on the WebDAV server");
    server.unmount();
    assert_eq!(build(&lab).await, GameStatus::Failed);
    assert!(lab.runner.requested.lock().unwrap().is_empty());
}

#[tokio::test]
async fn test_exports_say_that_they_are_not_ready() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = new_game(&server).await;
    build(&lab).await;
    let uri = format!("/api/v1/games/{GAME}/export-cloud");
    let (status, error) = lab.send(Method::POST, &uri, Value::Null).await;
    assert_eq!((status, &error["code"]), (StatusCode::BAD_REQUEST, &json!("cloud_provider_not_enabled")));
}

#[tokio::test]
async fn test_the_builds_of_an_earlier_version_know_whether_they_are_encrypted() {
    let tmp = TempDir::new().unwrap();
    let pool = init_database(&tmp.path().join("test.db")).await.unwrap();
    let (games, artifacts) = (GameRepositoryImpl::new(pool.clone()), ArtifactRepositoryImpl::new(pool.clone()));
    games.upsert(&sample_game(GAME)).await.unwrap();
    for (id, file_path) in [("google", "cloud://google_drive/build"), ("local", "/data/builds/build.zip")] {
        artifacts.insert_raw(&artifact(id, file_path)).await.unwrap();
    }
    // Another connection could still see the column
    let mut connection = pool.acquire().await.unwrap();
    let earlier = "ALTER TABLE build_artifacts DROP COLUMN is_encrypted";
    sqlx::query(earlier).execute(&mut *connection).await.unwrap();
    let migration = include_str!("../migrations/015_encrypted_builds.sql");
    sqlx::raw_sql(migration).execute(&mut *connection).await.unwrap();
    for (id, expected) in [("google", true), ("local", false)] {
        assert_eq!(artifacts.find_by_id(id).await.unwrap().unwrap().encrypted, expected, "{id}");
    }
    assert_eq!(games.count_encrypted_games("cloud://google_drive/").await.unwrap(), 1);
    assert_eq!(games.count_encrypted_games("cloud://webdav/").await.unwrap(), 0);
}

fn artifact(id: &str, file_path: &str) -> BuildArtifact {
    BuildArtifact {
        id: id.to_string(),
        game_id: GAME.to_string(),
        version: "v1.0.0".to_string(),
        commit_hash: "abc1234".to_string(),
        target_os: TargetOs::Windows,
        file_name: "sample.zip".to_string(),
        file_path: file_path.to_string(),
        size_bytes: 3,
        sha256: "sample".to_string(),
        is_current: true,
        created_at: "2026-01-01T00:00:00Z".to_string(),
        encrypted: false,
        repo_name: None,
        repo_url: None,
    }
}
