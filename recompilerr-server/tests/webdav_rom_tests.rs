//! ROMs in a WebDAV storage: uploads, optional encryption, the ZIP password, and what stays on the
//! server after a failure or a restart.

#[allow(dead_code)]
mod fakes;

use std::io::{Cursor, Read, Write};
use std::time::Duration;

use axum::http::{Method, StatusCode};
use chrono::{TimeDelta, Utc};
use recompilerr_server::data::local::database::init_database;
use recompilerr_server::data::model::game::Game;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::repo::game_repository::GameRepository;
use recompilerr_server::data::repo::game_repository_impl::GameRepositoryImpl;
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::runtime::Runtime;
use zip::write::SimpleFileOptions;
use zip::{AesMode, CompressionMethod, ZipArchive, ZipWriter};

use fakes::fake_webdav_server::{hours_ago, FakeWebdavServer, Fault, Flavor};
use fakes::sample_game::sample_game;
use fakes::webdav_lab::{first_connection, WebdavLab};

const ID_FILE: &str = "Recompilerr/.recompilerr/storage-id";
const ROMS: &str = "Recompilerr/roms/";
const TEMPORARY_FILES: &str = "Recompilerr/.recompilerr/tmp/";
const ZIP_PASSWORD: &str = "SampleZip99!";
const GIB: u64 = 1 << 30;

/// A valid ROM file with `payload` in it.
fn sample_rom(payload: &str, password: Option<&str>) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default();
    let options = match password {
        Some(password) => options.with_aes_encryption(AesMode::Aes256, password),
        None => options,
    };
    zip.start_file("010093801237C000/exefs/main.nso", options).unwrap();
    zip.write_all(payload.as_bytes()).unwrap();
    zip.finish().unwrap().into_inner()
}

/// What `sample_rom` put in a file. `None` if it needs the ZIP password.
fn payload_of(rom: &[u8], password: Option<&str>) -> Option<String> {
    let mut zip = ZipArchive::new(Cursor::new(rom.to_vec())).unwrap();
    let mut file = match password {
        Some(password) => zip.by_index_decrypt(0, password.as_bytes()).unwrap(),
        None => zip.by_index(0).ok()?,
    };
    let mut payload = String::new();
    file.read_to_string(&mut payload).unwrap();
    Some(payload)
}

/// The files that the server stored, without the one with the ID of the storage.
fn stored_files(server: &FakeWebdavServer) -> Vec<String> {
    server.files().into_iter().filter(|file| file != ID_FILE).collect()
}

/// The path in the account of the ROM of a game.
fn rom_of(game: &Game) -> String {
    let uri = game.rom_path.as_deref().unwrap();
    let file = uri.strip_prefix("cloud://webdav/").unwrap_or_else(|| panic!("{uri}"));
    let (_, path) = file.split_once('/').unwrap();
    format!("Recompilerr/{path}")
}

fn assert_logged(game: &Game, text: &str) {
    assert!(game.logs.iter().any(|line| line.msg.contains(text)), "{:?}", game.logs);
}

async fn set_encryption(lab: &WebdavLab, encrypt_files: bool) {
    let settings = json!({ "cloud_zip_password": ZIP_PASSWORD, "cloud_encrypt_files": encrypt_files });
    lab.show(settings).await;
}

async fn delete_game(lab: &WebdavLab, id: &str) {
    let (status, answer) = lab.send(Method::DELETE, &format!("/api/v1/games/{id}"), Value::Null).await;
    assert!(status.is_success(), "{answer}");
}

async fn wait_until(what: &str, mut is_done: impl AsyncFnMut() -> bool) {
    for _ in 0..1000 {
        if is_done().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("waited too long for {what}");
}

/// Nothing of an upload is left, here or on the server.
async fn assert_nothing_left(lab: &WebdavLab, server: &FakeWebdavServer) {
    assert_eq!(stored_files(server), [""; 0]);
    assert_eq!(server.trash(), [""; 0]);
    assert_eq!(lab.waiting_files().await, [""; 0]);
    assert_eq!(lab.games().await, [""; 0]);
}

// Uploads

#[tokio::test]
async fn test_an_upload_is_stored_as_it_is() {
    let rom = sample_rom("synthetic rom", None);
    for flavor in Flavor::ALL {
        let server = FakeWebdavServer::start(flavor).await;
        let lab = WebdavLab::with_storage(&server).await;
        let game = lab.upload("Pokémon & más 100%", &rom).await;
        let stored = rom_of(&game);
        assert!(stored.starts_with("Recompilerr/roms/") && stored.ends_with(".zip"), "{stored}");
        assert_eq!(stored_files(&server), [stored.as_str()], "{flavor:?}");
        assert!(server.read(&stored).unwrap() == rom);
        assert_eq!((game.rom_encrypted, game.rom_size_bytes), (false, rom.len() as u64));
        assert_logged(&game, "[Cloud] Uploaded to WebDAV without encryption");

        assert_eq!(lab.local_uploads(), 0);
        assert_eq!(lab.waiting_files().await, [""; 0]);
        assert_eq!(server.trash(), [""; 0]);
    }
}

/// Each request to Nextcloud takes about half a second.
#[tokio::test]
async fn test_an_upload_makes_few_requests() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = WebdavLab::with_storage(&server).await;
    lab.upload("First", &sample_rom("first", None)).await;
    server.take_requests();
    lab.upload("Second", &sample_rom("second", None)).await;
    let requests = server.take_requests();
    let methods: Vec<_> = requests.iter().map(|request| request.split(' ').next().unwrap()).collect();
    assert_eq!(methods, ["GET", "MKCOL", "PUT", "PROPFIND", "MOVE", "PROPFIND"], "{requests:?}");
}

#[tokio::test]
async fn test_only_new_files_are_encrypted_and_both_kinds_coexist() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = WebdavLab::with_storage(&server).await;
    let plain = lab.upload("Plain", &sample_rom("plain", None)).await;
    set_encryption(&lab, true).await;
    let encrypted = lab.upload("Encrypted", &sample_rom("encrypted", None)).await;
    // It has the ZIP password already
    let own_rom = sample_rom("own", Some(ZIP_PASSWORD));
    let own = lab.upload("Own", &own_rom).await;
    set_encryption(&lab, false).await;
    let own_later = lab.upload("Own Later", &own_rom).await;
    let last = lab.upload("Last", &sample_rom("last", None)).await;

    let content = |game: &Game| server.read(&rom_of(game)).unwrap();
    for (game, payload) in [(&plain, "plain"), (&last, "last")] {
        assert!(!game.rom_encrypted);
        assert_eq!(payload_of(&content(game), None).unwrap(), payload);
    }
    assert!(encrypted.rom_encrypted);
    assert_eq!(payload_of(&content(&encrypted), None), None);
    assert_eq!(payload_of(&content(&encrypted), Some(ZIP_PASSWORD)).unwrap(), "encrypted");
    assert_logged(&encrypted, "[Cloud] Uploaded to WebDAV with the ZIP password");
    for game in [&own, &own_later] {
        assert!(game.rom_encrypted);
        assert!(content(game) == own_rom, "it was encrypted again");
    }
    assert_eq!((stored_files(&server).len(), lab.local_uploads()), (5, 0));
}

#[tokio::test]
async fn test_a_rom_with_another_password_is_refused_before_anything_is_sent() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = WebdavLab::with_storage(&server).await;
    let rom = sample_rom("foreign", Some("OtherZip99!"));
    let without_password = lab.send_upload("First", &rom).await;
    server.take_requests();
    let (status, error) = lab.complete(&without_password).await;
    assert_eq!((status, &error["code"]), (StatusCode::BAD_REQUEST, &json!("zip_password_required")));
    for encrypt_files in [false, true] {
        set_encryption(&lab, encrypt_files).await;
        let upload = lab.send_upload("Second", &rom).await;
        let (status, error) = lab.complete(&upload).await;
        assert_eq!((status, &error["code"]), (StatusCode::BAD_REQUEST, &json!("zip_password_incorrect")));
    }
    assert_eq!(server.take_requests(), [""; 0]);
    assert_nothing_left(&lab, &server).await;
}

#[tokio::test]
async fn test_a_file_over_the_limit_is_refused_before_it_is_sent() {
    for flavor in Flavor::ALL {
        let server = FakeWebdavServer::start(flavor).await;
        let lab = WebdavLab::with_storage(&server).await;
        server.set_upload_limit(Some(GIB as usize));
        let (status, error) = lab.create_upload("Large", 3 * GIB).await;
        assert_eq!((status, &error["code"]), (StatusCode::BAD_REQUEST, &json!("cloud_file_too_large")));
        assert!(error["error"].as_str().unwrap().contains("APACHE_BODY_LIMIT"), "{error}");
        assert!(lab.state.upload_sessions.read().await.is_empty());
        assert_eq!(lab.local_uploads(), 0);

        let (status, session) = lab.create_upload("Just Fits", GIB).await;
        assert_eq!(status, StatusCode::CREATED, "{session}");
        assert_nothing_left(&lab, &server).await;
    }
}

#[tokio::test]
async fn test_a_limit_that_only_the_upload_finds_leaves_only_the_received_file() {
    for flavor in Flavor::ALL {
        let server = FakeWebdavServer::start(flavor).await;
        let lab = WebdavLab::with_storage(&server).await;
        let upload = lab.send_upload("Sample", &sample_rom("synthetic rom", None)).await;
        server.set_upload_limit(Some(100));
        let (status, error) = lab.complete(&upload).await;
        assert_eq!((status, &error["code"]), (StatusCode::BAD_REQUEST, &json!("cloud_file_too_large")));
        assert_nothing_left(&lab, &server).await;

        // The client can raise the limit and complete it, without sending the file again
        server.set_upload_limit(None);
        let game = lab.complete_well(&upload).await;
        assert_eq!(stored_files(&server), [rom_of(&game)]);
        assert_eq!(lab.local_uploads(), 0);
    }
    // Or cancel it. The encrypted copy never stays
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = WebdavLab::with_storage(&server).await;
    set_encryption(&lab, true).await;
    let upload = lab.send_upload("Sample", &sample_rom("synthetic rom", None)).await;
    server.set_upload_limit(Some(100));
    assert_eq!(lab.complete(&upload).await.1["code"], "cloud_file_too_large");
    assert_eq!(lab.local_uploads(), 1);
    assert_eq!(lab.send(Method::DELETE, &upload, Value::Null).await.0, StatusCode::OK);
    assert_eq!(lab.local_uploads(), 0);
    assert_nothing_left(&lab, &server).await;
}

#[tokio::test]
async fn test_a_cut_during_the_upload_is_an_error_only_the_second_time() {
    let mut rom = ZipWriter::new(Cursor::new(Vec::new()));
    let as_it_is = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    rom.start_file("010093801237C000/exefs/main.nso", as_it_is).unwrap();
    // More than what fits between both servers, so that a cut is always in the middle
    rom.write_all(&vec![7; 12 << 20]).unwrap();
    let rom = rom.finish().unwrap().into_inner();
    let cut = Fault::Cut(1 << 20);

    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = WebdavLab::with_storage(&server).await;
    let upload = lab.send_upload("Sample", &rom).await;
    server.fail_next("PUT", cut);
    server.fail_next("PUT", cut);
    let (status, error) = lab.complete(&upload).await;
    assert_eq!((status, &error["code"]), (StatusCode::BAD_REQUEST, &json!("cloud_unreachable")));
    assert_nothing_left(&lab, &server).await;
    assert_eq!(lab.local_uploads(), 1, "the browser would have to send it again");

    server.fail_next("PUT", cut);
    let game = lab.complete_well(&upload).await;
    assert_eq!(stored_files(&server), [rom_of(&game)]);
    assert!(server.read(&rom_of(&game)).unwrap() == rom);
    assert_eq!(lab.games().await.len(), 1);
    assert_eq!((lab.waiting_files().await.len(), lab.local_uploads()), (0, 0));
}

#[tokio::test]
async fn test_a_game_that_cannot_be_saved_leaves_no_file() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = WebdavLab::with_storage(&server).await;
    let upload = lab.send_upload("Sample", &sample_rom("synthetic rom", None)).await;
    let full_disk = "CREATE TRIGGER full_disk BEFORE INSERT ON games \
        BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END";
    sqlx::query(full_disk).execute(&lab.pool).await.unwrap();
    let (status, error) = lab.complete(&upload).await;
    assert!(status.is_server_error(), "{error}");
    assert!(server.take_requests().iter().any(|request| request.starts_with("MOVE")));
    assert_nothing_left(&lab, &server).await;

    sqlx::query("DROP TRIGGER full_disk").execute(&lab.pool).await.unwrap();
    let game = lab.complete_well(&upload).await;
    assert_eq!(stored_files(&server), [rom_of(&game)]);
}

#[tokio::test]
async fn test_a_file_that_a_failed_upload_leaves_is_deleted_later() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = WebdavLab::with_storage(&server).await;
    let upload = lab.send_upload("Sample", &sample_rom("synthetic rom", None)).await;
    server.always_refuse("MOVE", 503);
    server.always_refuse("DELETE", 503);
    assert!(!lab.complete(&upload).await.0.is_success());
    let left = stored_files(&server);
    assert!(left.len() == 1 && left[0].starts_with(TEMPORARY_FILES), "{left:?}");
    assert_eq!(lab.waiting_files().await.len(), 1);

    let server = server.start_for_same_files().await;
    assert_eq!(lab.send(Method::DELETE, &upload, Value::Null).await.0, StatusCode::OK);
    lab.connect(first_connection(&server)).await;
    lab.state.cloud_deletions.retry_due(Utc::now() + TimeDelta::hours(1)).await.unwrap();
    assert_nothing_left(&lab, &server).await;
}

// Restarts

/// It can stop during the upload, before the file has its name, and before the game is saved.
#[test]
fn test_a_restart_during_an_upload_leaves_nothing() {
    let forever = Fault::AnswerLate(Duration::from_secs(600));
    let a_moment = Fault::AnswerLate(Duration::from_millis(300));
    // Too large to arrive with the headers of its request
    let rom = sample_rom(&(0..200_000).map(|n| n.to_string()).collect::<String>(), None);
    assert!(rom.len() > 100_000);
    let outside = Runtime::new().unwrap();
    for (method, fault, left_on_the_server) in
        [("PUT", Fault::Freeze(100), None), ("MOVE", forever, Some(TEMPORARY_FILES)), ("MOVE", a_moment, Some(ROMS))]
    {
        let server = outside.block_on(FakeWebdavServer::start(Flavor::Nextcloud));
        let first_run = Runtime::new().unwrap();
        let mut lab = first_run.block_on(async {
            let lab = WebdavLab::with_storage(&server).await;
            let upload = lab.send_upload("Sample", &rom).await;
            server.take_requests();
            server.fail_next(method, fault);
            let mut requests = Vec::new();
            let progress = async {
                wait_until("the request", async || {
                    requests.extend(server.take_requests());
                    requests.iter().any(|request| request.starts_with(method))
                })
                .await;
                if left_on_the_server == Some(ROMS) {
                    // What the upload asks after the move
                    server.fail_next("PROPFIND", forever);
                }
                assert_eq!(lab.waiting_files().await.len(), 1, "{method}");
                wait_until("the file", async || {
                    let files = stored_files(&server);
                    left_on_the_server.is_none_or(|folder| files.iter().any(|file| file.starts_with(folder)))
                })
                .await;
            };
            tokio::select! {
                (_, answer) = lab.complete(&upload) => panic!("{method}: {answer}"),
                _ = progress => {}
            }
            lab
        });
        first_run.shutdown_background();
        outside.block_on(async {
            server.take_requests();
            let left = stored_files(&server);
            assert_eq!(left.len(), usize::from(left_on_the_server.is_some()), "{method}: {left:?}");
            lab.restart_after_a_crash().await;
            let _deletions = lab.state.cloud_deletions.start().await;
            wait_until("the deletion", async || lab.waiting_files().await.is_empty()).await;
            assert_nothing_left(&lab, &server).await;
        });
    }
}

#[tokio::test]
async fn test_a_restart_never_deletes_the_rom_of_a_game() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = WebdavLab::with_storage(&server).await;
    let game = lab.upload("Sample", &sample_rom("synthetic rom", None)).await;
    // The server stopped after it saved the game and before it forgot the file
    lab.state.cloud_deletions.expect(game.rom_path.as_deref().unwrap()).await.unwrap();
    let _deletions = lab.state.cloud_deletions.start().await;
    wait_until("the first round", async || lab.waiting_files().await.is_empty()).await;
    assert_eq!(stored_files(&server), [rom_of(&game)]);
}

/// In Nextcloud and rclone a copy has the date of its source, so it can look old while it is in use.
#[tokio::test]
async fn test_only_leftovers_that_nobody_uses_are_deleted() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = WebdavLab::with_storage(&server).await;
    let upload = lab.send_upload("Sample", &sample_rom("synthetic rom", None)).await;
    server.fail_next("MOVE", Fault::AnswerLate(Duration::from_millis(500)));
    let cleanup = async {
        wait_until("the upload", async || {
            stored_files(&server).iter().any(|file| file.starts_with(TEMPORARY_FILES))
        })
        .await;
        let in_use = stored_files(&server).remove(0);
        let content = server.read(&in_use).unwrap();
        server.write_dated(&in_use, &content, hours_ago(500));
        let leftover = format!("{TEMPORARY_FILES}leftover");
        server.write_dated(&leftover, b"partial", hours_ago(25));
        lab.state.cloud_deletions.remove_leftovers().await.unwrap();
        assert_eq!(stored_files(&server), [in_use.as_str()]);
        // Neither does a round, however long the upload takes
        lab.state.cloud_deletions.retry_due(Utc::now() + TimeDelta::days(30)).await.unwrap();
        assert_eq!(stored_files(&server), [in_use]);
    };
    let (game, ()) = tokio::join!(lab.complete_well(&upload), cleanup);
    assert_eq!(stored_files(&server), [rom_of(&game)]);
}

// Deletion

#[tokio::test]
async fn test_the_rom_of_a_deleted_game_goes_to_the_trash() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = WebdavLab::with_storage(&server).await;
    let game = lab.upload("Sample", &sample_rom("synthetic rom", None)).await;
    let other = lab.upload("Other", &sample_rom("other", None)).await;
    delete_game(&lab, "sample").await;
    assert_eq!(stored_files(&server), [rom_of(&other)]);
    assert_eq!(server.trash().len(), 1, "{:?}", server.trash());
    assert_eq!(lab.waiting_files().await, [""; 0]);

    // The same game again is another file, so nothing about the first one can affect it
    let again = lab.upload("Sample", &sample_rom("synthetic rom", None)).await;
    assert_eq!(again.id, game.id);
    assert_ne!(again.rom_path, game.rom_path);
}

#[tokio::test]
async fn test_a_deletion_with_the_storage_off_ends_after_a_restart() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let mut lab = WebdavLab::with_storage(&server).await;
    let game = lab.upload("Sample", &sample_rom("synthetic rom", None)).await;
    server.reject_everyone();
    delete_game(&lab, "sample").await;
    assert_eq!(lab.waiting_files().await, [game.rom_path.unwrap()]);

    let server = server.start_for_same_files().await;
    lab.restart_after_a_crash().await;
    lab.connect(first_connection(&server)).await;
    let _deletions = lab.state.cloud_deletions.start().await;
    wait_until("the deletion", async || lab.waiting_files().await.is_empty()).await;
    assert_eq!(stored_files(&server), [""; 0]);
}

// ZIP password and encryption

#[tokio::test]
async fn test_the_zip_password_cannot_change_while_webdav_has_files_with_it() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = WebdavLab::with_storage(&server).await;
    set_encryption(&lab, true).await;
    for title in ["First", "Second"] {
        lab.upload(title, &sample_rom(title, None)).await;
    }
    set_encryption(&lab, false).await;
    lab.upload("Plain", &sample_rom("plain", None)).await;

    let change = |password: &str| lab.save(json!({ "cloud_zip_password": password }));
    let assert_in_use = async |count: u64| {
        for password in ["OtherZip99!", ""] {
            let (status, error) = change(password).await;
            assert_eq!((status, &error["code"]), (StatusCode::CONFLICT, &json!("zip_password_in_use")));
            assert_eq!(error["params"]["count"], count);
        }
        assert_eq!(change(ZIP_PASSWORD).await.0, StatusCode::OK, "it is the same");
    };
    assert_in_use(2).await;
    // The files still need it when another storage is in use
    lab.show(json!({ "cloud_storage_backend": "local" })).await;
    assert_in_use(2).await;
    let other = FakeWebdavServer::start(Flavor::ModDav).await;
    lab.connect(first_connection(&other)).await;
    assert_in_use(2).await;
    lab.connect(first_connection(&server)).await;
    lab.show(json!({ "cloud_storage_backend": "cloud" })).await;

    delete_game(&lab, "first").await;
    assert_in_use(1).await;
    delete_game(&lab, "second").await;
    assert_eq!(change("OtherZip99!").await.0, StatusCode::OK);
    assert_eq!(change("").await.0, StatusCode::OK);
}

#[tokio::test]
async fn test_the_zip_password_waits_for_the_end_of_an_upload() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = WebdavLab::with_storage(&server).await;
    set_encryption(&lab, true).await;
    let change = || lab.save(json!({ "cloud_zip_password": "OtherZip99!" }));
    let work = lab.state.storage_gate.enter().await.start_work();
    let (status, error) = change().await;
    assert_eq!((status, &error["code"]), (StatusCode::CONFLICT, &json!("storage_busy_work")));
    drop(work);
    assert_eq!(change().await.0, StatusCode::OK);
}

#[tokio::test]
async fn test_the_zip_password_of_google_drive_can_change_as_before() {
    let lab = WebdavLab::with_google().await;
    lab.show(json!({ "cloud_storage_backend": "cloud" })).await;
    let mut game = sample_game("google-game");
    game.rom_path = Some("cloud://google_drive/rom".to_string());
    game.rom_encrypted = true;
    lab.state.game_repo.upsert(&game).await.unwrap();
    let work = lab.state.storage_gate.enter().await.start_work();
    lab.show(json!({ "cloud_zip_password": "OtherZip99!" })).await;
    drop(work);
}

#[tokio::test]
async fn test_encryption_needs_the_zip_password_only_when_webdav_is_in_use() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = WebdavLab::new().await;
    let encrypt = json!({ "cloud_encrypt_files": true });
    let (status, error) = lab.save(encrypt.clone()).await;
    assert_eq!((status, &error["code"]), (StatusCode::BAD_REQUEST, &json!("invalid_request")));

    // It can be prepared in local mode
    lab.connect(first_connection(&server)).await;
    lab.show(encrypt.clone()).await;
    let assert_missing = |(status, error): (StatusCode, Value)| {
        let expected = (StatusCode::BAD_REQUEST, &json!("cloud_zip_password_missing"));
        assert_eq!((status, &error["code"]), expected);
    };
    let use_cloud = json!({ "cloud_storage_backend": "cloud" });
    assert_missing(lab.save(use_cloud.clone()).await);
    lab.show(json!({ "cloud_encrypt_files": false })).await;
    lab.show(use_cloud).await;
    assert_missing(lab.save(encrypt).await);
    set_encryption(&lab, true).await;
    assert_missing(lab.save(json!({ "cloud_zip_password": "" })).await);
    assert_eq!(lab.get("/api/v1/settings").await["cloud"]["webdav"]["encrypt_files"], true);
}

#[tokio::test]
async fn test_a_connection_can_say_whether_files_are_encrypted() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = WebdavLab::with_storage(&server).await;
    let connection = |encrypt_files: Option<bool>, server: &FakeWebdavServer| {
        let mut body = first_connection(server);
        if let Some(encrypt_files) = encrypt_files {
            body["encrypt_files"] = json!(encrypt_files);
        }
        body
    };
    let is_encrypted = async || {
        lab.get("/api/v1/settings").await["cloud"]["webdav"]["encrypt_files"].as_bool().unwrap()
    };
    server.take_requests();
    let (_, error) = lab.refused(connection(Some(true), &server)).await;
    assert_eq!(error["code"], "cloud_zip_password_missing");
    assert_eq!(server.take_requests(), [""; 0]);
    assert!(!is_encrypted().await);

    lab.show(json!({ "cloud_zip_password": ZIP_PASSWORD })).await;
    for (sent, expected) in [(Some(true), true), (None, true), (Some(false), false), (None, false)] {
        lab.connect(connection(sent, &server)).await;
        assert_eq!(is_encrypted().await, expected, "{sent:?}");
    }
    // Another server starts without it
    lab.connect(connection(Some(true), &server)).await;
    let other = FakeWebdavServer::start(Flavor::Nextcloud).await;
    lab.connect(connection(None, &other)).await;
    assert!(!is_encrypted().await);
}

// Builds, which are not ready

#[tokio::test]
async fn test_a_build_ends_before_it_compiles_anything() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let lab = WebdavLab::with_storage(&server).await;
    let game = lab.upload("Sample", &sample_rom("synthetic rom", None)).await;
    lab.state.scheduler.start_background_loops();
    lab.state.scheduler.enqueue_recompile("sample".to_string(), false).await.unwrap();
    wait_until("the end", async || lab.game("sample").await.status == GameStatus::Failed).await;
    let error = "This version of the server cannot import, build or export games in WebDAV yet.";
    assert_logged(&lab.game("sample").await, error);
    assert!(lab.runner.requested.lock().unwrap().is_empty());
    assert_eq!(stored_files(&server), [rom_of(&game)]);
}

// Database

#[tokio::test]
async fn test_the_games_of_an_earlier_version_know_whether_they_are_encrypted() {
    let tmp = TempDir::new().unwrap();
    let pool = init_database(&tmp.path().join("test.db")).await.unwrap();
    let repo = GameRepositoryImpl::new(pool.clone());
    for (id, rom_path) in [
        ("google", Some("cloud://google_drive/rom")),
        ("local", Some("/data/roms/switch/rom.zip")),
        ("without-rom", None),
    ] {
        let mut game = sample_game(id);
        game.rom_path = rom_path.map(String::from);
        repo.upsert(&game).await.unwrap();
    }
    // Another connection could still see the column
    let mut connection = pool.acquire().await.unwrap();
    let earlier = "ALTER TABLE games DROP COLUMN rom_encrypted";
    sqlx::query(earlier).execute(&mut *connection).await.unwrap();
    let migration = include_str!("../migrations/013_encrypted_roms.sql");
    sqlx::raw_sql(migration).execute(&mut *connection).await.unwrap();
    for (id, expected) in [("google", true), ("local", false), ("without-rom", false)] {
        assert_eq!(repo.find_by_id(id).await.unwrap().unwrap().rom_encrypted, expected, "{id}");
    }
    assert_eq!(repo.count_encrypted_roms("cloud://google_drive/").await.unwrap(), 1);
    assert_eq!(repo.count_encrypted_roms("cloud://webdav/").await.unwrap(), 0);
    // A part of a name is not a pattern
    assert_eq!(repo.count_encrypted_roms("cloud://google%").await.unwrap(), 0);
}
