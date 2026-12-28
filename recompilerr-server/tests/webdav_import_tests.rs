//! Imports from the WebDAV account: the source is only read, a copy inside the server when it is
//! possible, and an import that goes on without the request that started it.

#[allow(dead_code)]
mod fakes;

use std::sync::Arc;
use std::time::Duration;

use axum::http::{Method, StatusCode};
use recompilerr_server::data::local::database::init_database;
use recompilerr_server::data::model::cloud_import::CloudImport;
use recompilerr_server::data::model::cloud_import_status::CloudImportStatus;
use recompilerr_server::data::model::cloud_import_step::CloudImportStep;
use recompilerr_server::data::model::coded_error::CodedError;
use recompilerr_server::data::model::error_code::ErrorCode;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::repo::cloud_import_repository::{CloudImportRepository, KEPT_IMPORTS};
use recompilerr_server::data::repo::cloud_import_repository_impl::CloudImportRepositoryImpl;
use recompilerr_server::data::repo::in_memory_cloud_import_repository::InMemoryCloudImportRepository;
use recompilerr_server::engine::cloud::webdav::webdav_timeouts::WebdavTimeouts;
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::runtime::Runtime;
use uuid::Uuid;

use fakes::fake_webdav_server::{hours_ago, FakeWebdavServer, Fault, Flavor};
use fakes::sample_rom::{payload_of, sample_rom};
use fakes::webdav_lab::{
    assert_logged, first_connection, import_of, rom_of, timeouts, wait_until, WebdavLab, ZIP_PASSWORD,
};

/// In a folder of the user, outside the one of Recompilerr
const SOURCE: &str = "My ROMs/Pokémon & más [0100] 100%.zip";
const FILE_ID: &str = "/My ROMs/Pokémon & más [0100] 100%.zip";
const IMPORT: &str = "/api/v1/cloud/import-rom";
const FOREVER: Fault = Fault::AnswerLate(Duration::from_secs(600));

fn late(millis: u64) -> Fault {
    Fault::AnswerLate(Duration::from_millis(millis))
}

/// A server with a ROM of the user, in a folder that nobody may change.
async fn start(flavor: Flavor, rom: &[u8]) -> FakeWebdavServer {
    let server = FakeWebdavServer::start(flavor).await;
    server.write_dated(SOURCE, rom, hours_ago(500));
    server.protect("My ROMs");
    server
}

fn count(requests: &[String], method: &str) -> usize {
    requests.iter().filter(|request| request.starts_with(&format!("{method} "))).count()
}

fn assert_source_intact(server: &FakeWebdavServer, rom: &[u8]) {
    assert_eq!(server.violations(), [""; 0]);
    assert!(server.read(SOURCE).unwrap() == rom, "the file of the user changed");
}

/// Nothing of an import is left, here or on the server.
async fn assert_nothing_left(lab: &WebdavLab, server: &FakeWebdavServer) {
    assert_eq!(server.stored_files(), [""; 0]);
    assert_eq!(server.trash(), [""; 0]);
    assert_eq!(lab.waiting_files().await, [""; 0]);
    assert_eq!(lab.local_uploads(), 0);
    assert_eq!(lab.games().await, [""; 0]);
}

/// The status and the last step of each import, the newest first.
async fn outcomes(lab: &WebdavLab) -> Vec<(String, String)> {
    let text = |import: &Value, key: &str| import[key].as_str().unwrap().to_string();
    lab.imports().await.iter().map(|import| (text(import, "status"), text(import, "step"))).collect()
}

fn outcome(status: &str, step: &str) -> (String, String) {
    (status.to_string(), step.to_string())
}

async fn wait_for_request(server: &FakeWebdavServer, method: &str) {
    let mut requests = Vec::new();
    wait_until(method, async || {
        requests.extend(server.take_requests());
        count(&requests, method) > 0
    })
    .await;
}

// Copy inside the server

#[tokio::test]
async fn test_an_import_without_encryption_is_a_copy_inside_the_server() {
    let rom = sample_rom("synthetic rom", None);
    for flavor in Flavor::ALL {
        let server = start(flavor, &rom).await;
        let lab = WebdavLab::with_storage(&server).await;
        // A copy has no limit of size
        server.set_upload_limit(Some(100));
        server.take_requests();
        let game = lab.import_well(FILE_ID, "Pokémon").await;
        let requests = server.take_requests();
        assert_eq!(count(&requests, "PUT"), 0, "{flavor:?}: {requests:?}");
        assert_eq!(count(&requests, "COPY"), 1, "{flavor:?}: {requests:?}");
        assert!(server.read(&rom_of(&game)).unwrap() == rom);
        assert_eq!(server.stored_files(), [rom_of(&game)]);
        assert_source_intact(&server, &rom);

        assert_eq!((game.id.as_str(), game.title.as_str()), ("pok-mon", "Pokémon"));
        assert_eq!((game.rom_encrypted, game.rom_size_bytes), (false, rom.len() as u64));
        assert_eq!(game.title_id, "010093801237C000");
        assert_eq!(game.status, GameStatus::Uncompiled);
        assert_logged(&game, "[Cloud] Copied inside WebDAV without encryption");
        assert_eq!((lab.local_uploads(), lab.waiting_files().await.len()), (0, 0));
        let imports = lab.imports().await;
        assert_eq!(imports.len(), 1);
        for (key, value) in [
            ("file_id", json!(FILE_ID)),
            ("size_bytes", json!(rom.len())),
            ("status", json!("completed")),
            ("step", json!("copying")),
            ("game_id", json!(game.id)),
            ("error", Value::Null),
            ("cleanup_pending", json!(false)),
        ] {
            assert_eq!(imports[0][key], value, "{key}");
        }
    }
}

/// Each request to Nextcloud takes about half a second.
#[tokio::test]
async fn test_a_copy_makes_few_requests() {
    let server = start(Flavor::Nextcloud, &sample_rom("synthetic rom", None)).await;
    let lab = WebdavLab::with_storage(&server).await;
    server.take_requests();
    lab.import_well(FILE_ID, "Sample").await;
    let requests = server.take_requests();
    let methods: Vec<_> = requests.iter().map(|request| request.split(' ').next().unwrap()).collect();
    let expected = ["PROPFIND", "GET", "GET", "MKCOL", "COPY", "PROPFIND", "PROPFIND", "MOVE", "PROPFIND"];
    assert_eq!(methods, expected, "{requests:?}");
}

#[tokio::test]
async fn test_a_file_that_has_the_zip_password_is_copied() {
    let rom = sample_rom("own", Some(ZIP_PASSWORD));
    let server = start(Flavor::Nextcloud, &rom).await;
    let lab = WebdavLab::with_storage(&server).await;
    for encrypt_files in [true, false] {
        lab.set_encryption(encrypt_files).await;
        let game = lab.import_well(FILE_ID, "Own").await;
        assert!(game.rom_encrypted);
        assert!(server.read(&rom_of(&game)).unwrap() == rom);
        assert_logged(&game, "[Cloud] Copied inside WebDAV with the ZIP password");
    }
    assert_source_intact(&server, &rom);
}

#[tokio::test]
async fn test_a_file_that_cannot_be_imported_is_refused_before_copying() {
    let foreign = sample_rom("foreign", Some("OtherZip99!"));
    let server = start(Flavor::Nextcloud, &foreign).await;
    server.write("My ROMs/text.zip", b"this is not a zip");
    server.write("My ROMs/empty.zip", b"");
    server.create_folder("My ROMs/folder.zip");
    let lab = WebdavLab::with_storage(&server).await;
    server.take_requests();
    assert_eq!(lab.refused_import(FILE_ID).await, "zip_password_required");
    for encrypt_files in [false, true] {
        lab.set_encryption(encrypt_files).await;
        for (file_id, code) in [
            (FILE_ID, "zip_password_incorrect"),
            ("/My ROMs/text.zip", "zip_invalid"),
            ("/My ROMs/empty.zip", "zip_invalid"),
            ("/My ROMs/folder.zip", "file_not_zip"),
            ("/My ROMs/none.zip", "cloud_file_not_found"),
        ] {
            assert_eq!(lab.refused_import(file_id).await, code, "{file_id}");
            let last = &lab.imports().await[0];
            assert_eq!((&last["status"], &last["error"]["code"]), (&json!("failed"), &json!(code)));
            assert_eq!(last["step"], "inspecting");
        }
    }
    // It is not even written down
    let imports = lab.imports().await.len();
    assert_eq!(lab.refused_import("/My ROMs/../Other.zip").await, "invalid_request");
    assert_eq!(lab.imports().await.len(), imports);

    let requests = server.take_requests();
    let reads = count(&requests, "PROPFIND") + count(&requests, "GET");
    assert_eq!(reads, requests.len(), "{requests:?}");
    assert_source_intact(&server, &foreign);
    assert_nothing_left(&lab, &server).await;
}

// Download and upload

#[tokio::test]
async fn test_an_import_with_encryption_is_downloaded_and_uploaded() {
    let rom = sample_rom("secret rom", None);
    for flavor in Flavor::ALL {
        let server = start(flavor, &rom).await;
        let lab = WebdavLab::with_storage(&server).await;
        lab.set_encryption(true).await;
        server.take_requests();
        let game = lab.import_well(FILE_ID, "Secret").await;
        let requests = server.take_requests();
        assert_eq!((count(&requests, "COPY"), count(&requests, "PUT")), (0, 1), "{requests:?}");
        let stored = server.read(&rom_of(&game)).unwrap();
        assert_eq!(payload_of(&stored, None), None);
        assert_eq!(payload_of(&stored, Some(ZIP_PASSWORD)).unwrap(), "secret rom");
        assert_eq!((game.rom_encrypted, game.rom_size_bytes), (true, rom.len() as u64));
        assert_logged(&game, "[Cloud] Downloaded and uploaded to WebDAV with the ZIP password");
        assert_eq!(outcomes(&lab).await, [outcome("completed", "uploading")]);
        assert_eq!((lab.local_uploads(), lab.waiting_files().await.len()), (0, 0));
        assert_eq!(server.stored_files(), [rom_of(&game)]);
        assert_source_intact(&server, &rom);
    }
}

#[tokio::test]
async fn test_a_server_that_does_not_copy_gets_an_upload() {
    let rom = sample_rom("synthetic rom", None);
    for status in [403, 405, 500, 501] {
        let server = start(Flavor::ModDav, &rom).await;
        let lab = WebdavLab::with_storage(&server).await;
        server.always_refuse("COPY", status);
        let game = lab.import_well(FILE_ID, "Sample").await;
        assert!(server.read(&rom_of(&game)).unwrap() == rom, "{status}");
        assert!(!game.rom_encrypted);
        assert_logged(&game, "[Cloud] Downloaded and uploaded to WebDAV without encryption");
        assert_eq!(outcomes(&lab).await, [outcome("completed", "uploading")]);
        assert_eq!((lab.local_uploads(), lab.waiting_files().await.len()), (0, 0));
        assert_eq!(server.stored_files(), [rom_of(&game)]);
        assert_source_intact(&server, &rom);
    }
}

#[tokio::test]
async fn test_an_import_that_fails_leaves_nothing() {
    let rom = sample_rom("synthetic rom", None);
    for (encrypts, method, fault, code) in [
        (false, "COPY", Fault::Refuse(507), "cloud_storage_full"),
        (false, "COPY", Fault::Refuse(423), "cloud_file_locked"),
        (false, "MOVE", Fault::Refuse(403), "cloud_permission_denied"),
        (true, "PUT", Fault::Refuse(413), "cloud_file_too_large"),
        (true, "PUT", Fault::Truncate(10), "cloud_provider_error"),
        (true, "MOVE", Fault::Refuse(507), "cloud_storage_full"),
    ] {
        let server = start(Flavor::Nextcloud, &rom).await;
        let lab = WebdavLab::with_storage(&server).await;
        lab.set_encryption(encrypts).await;
        server.fail_next(method, fault);
        server.take_requests();
        assert_eq!(lab.refused_import(FILE_ID).await, code, "{method}");
        // A download would not help
        let requests = server.take_requests();
        assert_eq!(count(&requests, "PUT"), usize::from(encrypts), "{method}: {requests:?}");
        assert_nothing_left(&lab, &server).await;
        let step = if encrypts { "uploading" } else { "copying" };
        assert_eq!(outcomes(&lab).await, [outcome("failed", step)]);
        assert_source_intact(&server, &rom);

        // It starts again, because there is no game to join
        let game = lab.import_well(FILE_ID, "Sample").await;
        assert_eq!(server.stored_files(), [rom_of(&game)]);
    }
}

#[tokio::test]
async fn test_a_file_that_changes_after_its_inspection_is_not_imported() {
    let rom = sample_rom("first text", None);
    let other = sample_rom("other text", None);
    assert_eq!(rom.len(), other.len());
    for encrypts in [false, true] {
        let server = start(Flavor::Nextcloud, &rom).await;
        let lab = WebdavLab::with_storage(&server).await;
        lab.set_encryption(encrypts).await;
        server.take_requests();
        // The first GET is the inspection
        server.fail_next("GET", late(0));
        server.fail_next(if encrypts { "GET" } else { "COPY" }, late(300));
        let change = async {
            wait_for_request(&server, if encrypts { "GET" } else { "COPY" }).await;
            tokio::time::sleep(Duration::from_millis(100)).await;
            server.write(SOURCE, &other);
        };
        let (code, ()) = tokio::join!(lab.refused_import(FILE_ID), change);
        assert_eq!(code, "cloud_provider_error");
        assert_nothing_left(&lab, &server).await;
        assert_source_intact(&server, &other);
    }
}

#[tokio::test]
async fn test_a_game_that_cannot_be_saved_leaves_no_file() {
    let rom = sample_rom("synthetic rom", None);
    let server = start(Flavor::Nextcloud, &rom).await;
    let lab = WebdavLab::with_storage(&server).await;
    let full_disk = "CREATE TRIGGER full_disk BEFORE INSERT ON games \
        BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END";
    sqlx::query(full_disk).execute(&lab.pool).await.unwrap();
    lab.refused_import(FILE_ID).await;
    assert_eq!(outcomes(&lab).await, [outcome("failed", "copying")]);
    assert_nothing_left(&lab, &server).await;
    assert_source_intact(&server, &rom);
}

/// Two files with the same title that end together: none replaces the game of the other.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_imports_that_end_at_once_get_their_own_game() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let files: Vec<String> = (0..8).map(|n| format!("My ROMs/{n}.zip")).collect();
    for file in &files {
        server.write(file, &sample_rom(file, None));
    }
    let lab = WebdavLab::with_storage(&server).await;
    let ids: Vec<String> = files.iter().map(|file| format!("/{file}")).collect();
    let games = futures::future::join_all(ids.iter().map(|id| lab.import_well(id, "Sample"))).await;
    for (file, game) in files.iter().zip(&games) {
        assert!(server.read(&rom_of(game)) == server.read(file), "{file}");
    }
    assert_eq!(lab.games().await.len(), files.len());
    assert_eq!(server.stored_files().len(), files.len());
    assert_eq!(lab.waiting_files().await, [""; 0]);
}

/// The answer of the copy does not come in time, and the server goes on with it.
#[tokio::test]
async fn test_a_copy_that_ends_after_its_import_failed_is_deleted() {
    let rom = sample_rom("synthetic rom", None);
    let server = start(Flavor::Nextcloud, &rom).await;
    let limits = WebdavTimeouts { finish_base: Duration::from_millis(500), ..timeouts() };
    let lab = WebdavLab::with_storage_and_timeouts(&server, limits).await;
    server.fail_next("COPY", late(2500));
    assert_eq!(lab.refused_import(FILE_ID).await, "cloud_unreachable");
    assert_eq!(server.stored_files(), [""; 0], "the copy was too fast for this test");
    assert_eq!(lab.imports().await[0]["cleanup_pending"], true);
    wait_until("the end of the copy", async || !server.stored_files().is_empty()).await;

    lab.round(11).await;
    assert_eq!(server.stored_files(), [""; 0]);
    assert_eq!(lab.imports().await[0]["cleanup_pending"], true);
    lab.round(13 * 60).await;
    assert_eq!(lab.imports().await[0]["cleanup_pending"], false);
    assert_nothing_left(&lab, &server).await;
    assert_source_intact(&server, &rom);
}

#[tokio::test]
async fn test_the_list_says_if_a_failed_import_left_a_file() {
    let rom = sample_rom("synthetic rom", None);
    let server = start(Flavor::Nextcloud, &rom).await;
    let lab = WebdavLab::with_storage(&server).await;
    server.fail_next("MOVE", Fault::Refuse(403));
    server.always_refuse("DELETE", 503);
    assert_eq!(lab.refused_import(FILE_ID).await, "cloud_permission_denied");
    assert_eq!(lab.imports().await[0]["cleanup_pending"], true);
    assert_eq!(server.stored_files().len(), 1);

    let server = server.start_for_same_files().await;
    lab.connect(first_connection(&server)).await;
    lab.round(2).await;
    assert_eq!(server.stored_files(), [""; 0]);
    lab.round(13 * 60).await;
    assert_eq!(lab.imports().await[0]["cleanup_pending"], false);
    assert_nothing_left(&lab, &server).await;
}

// Imports that take long

/// The web of today shows the text. The import is one, however many requests ask for it.
#[tokio::test]
async fn test_a_long_import_goes_on_after_its_answer() {
    let rom = sample_rom("synthetic rom", None);
    let server = start(Flavor::Nextcloud, &rom).await;
    let lab = WebdavLab::with_storage_and_wait(&server, Duration::from_millis(400)).await;
    server.take_requests();
    server.fail_next("COPY", late(1000));
    let (status, error) = lab.import(FILE_ID, "Sample").await;
    assert_eq!((status, &error["code"]), (StatusCode::CONFLICT, &json!("cloud_import_running")));
    let text = error["error"].as_str().unwrap();
    assert!(text.contains("Sample Game.zip") && text.contains("goes on"), "{text}");
    let running = &lab.imports().await[0];
    assert_eq!(error["params"]["import_id"], running["id"]);
    assert_eq!((&running["status"], &running["step"]), (&json!("running"), &json!("copying")));
    assert_eq!((&running["finished_at"], &running["game_id"]), (&Value::Null, &Value::Null));
    assert_eq!(running["cleanup_pending"], false);
    assert_eq!(lab.games().await, [""; 0]);

    // Another name for the game, and another way to write the same path, are the same import
    let game = loop {
        let (status, answer) = lab.import(&format!("/{FILE_ID}/"), "Other Name").await;
        if status == StatusCode::CREATED {
            break answer;
        }
        assert_eq!(answer["params"]["import_id"], running["id"]);
    };
    assert_eq!(game["id"], "sample");
    assert_eq!(count(&server.take_requests(), "COPY"), 1);
    assert_eq!(lab.imports().await.len(), 1);
    assert_eq!(lab.games().await, ["sample"]);

    // Once a client has the game, the same request is a new import, as in Google Drive
    let second = lab.import_well(FILE_ID, "Sample").await;
    assert_ne!(second.id, "sample");
    assert_eq!((lab.imports().await.len(), lab.games().await.len()), (2, 2));
    assert_source_intact(&server, &rom);
}

/// A proxy or a browser can close the request, and then the user tries again.
#[tokio::test]
async fn test_a_closed_request_does_not_stop_or_repeat_the_import() {
    let rom = sample_rom("synthetic rom", None);
    for ends_before_the_repetition in [false, true] {
        let server = start(Flavor::Nextcloud, &rom).await;
        let lab = WebdavLab::with_storage(&server).await;
        server.fail_next("COPY", late(500));
        tokio::select! {
            (_, answer) = lab.import(FILE_ID, "Sample") => panic!("{answer}"),
            () = wait_for_request(&server, "COPY") => {}
        }
        if ends_before_the_repetition {
            wait_until("the game", async || {
                outcomes(&lab).await == [outcome("completed", "copying")]
            })
            .await;
        }
        let game = lab.import_well(FILE_ID, "Sample").await;
        assert_eq!(game.id, "sample");
        assert_eq!(count(&server.take_requests(), "COPY"), 0);
        assert_eq!((lab.games().await.len(), lab.imports().await.len()), (1, 1));
        assert_eq!(server.stored_files(), [rom_of(&game)]);
        assert_source_intact(&server, &rom);
    }
}

/// A result that nobody got is only for the game that is still there, and not for ever.
#[tokio::test]
async fn test_an_old_result_or_a_deleted_game_is_imported_again() {
    let rom = sample_rom("synthetic rom", None);
    let server = start(Flavor::Nextcloud, &rom).await;
    let lab = WebdavLab::with_storage(&server).await;
    lab.import_well(FILE_ID, "First").await;
    sqlx::query("UPDATE cloud_imports SET is_delivered = 0").execute(&lab.pool).await.unwrap();
    lab.delete_game("first").await;
    assert_eq!(lab.import_well(FILE_ID, "Second").await.id, "second");

    let long_ago = hours_ago(2).to_rfc3339();
    let query = sqlx::query("UPDATE cloud_imports SET is_delivered = 0, finished_at = ?");
    query.bind(long_ago).execute(&lab.pool).await.unwrap();
    assert_eq!(lab.import_well(FILE_ID, "Third").await.id, "third");
}

#[tokio::test]
async fn test_the_same_file_is_not_imported_twice_at_once() {
    let rom = sample_rom("synthetic rom", None);
    let server = start(Flavor::Nextcloud, &rom).await;
    server.write("My ROMs/other.zip", &sample_rom("other", None));
    let lab = WebdavLab::with_storage(&server).await;
    server.take_requests();
    server.fail_next("COPY", late(300));
    let (a, b, c, other) = tokio::join!(
        lab.import_well(FILE_ID, "Sample"),
        lab.import_well(FILE_ID, "Sample"),
        lab.import_well(FILE_ID, "Another"),
        lab.import_well("/My ROMs/other.zip", "Other"),
    );
    assert!(a.id == b.id && b.id == c.id, "{} {} {}", a.id, b.id, c.id);
    assert_ne!(a.id, other.id);
    assert_eq!(count(&server.take_requests(), "COPY"), 2);
    assert_eq!(server.stored_files().len(), 2);
}

#[tokio::test]
async fn test_a_client_can_ask_not_to_wait() {
    let rom = sample_rom("synthetic rom", None);
    let server = start(Flavor::Nextcloud, &rom).await;
    let lab = WebdavLab::with_storage(&server).await;
    server.fail_next("COPY", late(300));
    let mut body = import_of(FILE_ID, "Sample");
    body["background"] = json!(true);
    let (status, import) = lab.send(Method::POST, IMPORT, body.clone()).await;
    assert_eq!((status, &import["status"]), (StatusCode::ACCEPTED, &json!("running")));
    let (status, again) = lab.send(Method::POST, IMPORT, body.clone()).await;
    assert_eq!((status, &again["id"]), (StatusCode::ACCEPTED, &import["id"]));
    wait_until("the game", async || outcomes(&lab).await == [outcome("completed", "copying")]).await;

    // The client finds the game in the list, so the same request is a new import
    lab.set_encryption(true).await;
    let second = lab.import_well(FILE_ID, "Second").await;
    assert!(second.id == "second" && second.rom_encrypted);

    // If a request without it was closed, this one says once which game it is
    let query = "UPDATE cloud_imports SET is_delivered = 0 WHERE game_id = 'second'";
    sqlx::query(query).execute(&lab.pool).await.unwrap();
    let (status, ended) = lab.send(Method::POST, IMPORT, body.clone()).await;
    assert_eq!((status, &ended["status"]), (StatusCode::ACCEPTED, &json!("completed")));
    assert_eq!(ended["game_id"], "second");
    let (_, new) = lab.send(Method::POST, IMPORT, body).await;
    assert_ne!(new["id"], ended["id"]);
}

#[tokio::test]
async fn test_the_storage_and_the_id_of_the_game_during_an_import() {
    let rom = sample_rom("synthetic rom", None);
    let server = start(Flavor::Nextcloud, &rom).await;
    let lab = WebdavLab::with_storage(&server).await;
    server.fail_next("COPY", late(500));
    let meanwhile = async {
        wait_for_request(&server, "COPY").await;
        let (status, error) = lab.save(json!({ "cloud_storage_backend": "local" })).await;
        assert_eq!((status, &error["code"]), (StatusCode::CONFLICT, &json!("storage_busy_work")));
        lab.add_game("sample", "/roms/other.zip").await;
    };
    let (game, ()) = tokio::join!(lab.import_well(FILE_ID, "Sample"), meanwhile);
    assert!(game.id.starts_with("sample-"), "{}", game.id);
    assert_eq!(lab.game("sample").await.rom_path.unwrap(), "/roms/other.zip");
    lab.show(json!({ "cloud_storage_backend": "local" })).await;
    assert_eq!(lab.imports().await, [Value::Null; 0], "they are only of WebDAV");
}

#[tokio::test]
async fn test_an_import_can_start_the_search_of_a_project() {
    let server = start(Flavor::Nextcloud, &sample_rom("synthetic rom", None)).await;
    let lab = WebdavLab::with_storage(&server).await;
    let mut body = import_of(FILE_ID, "Sample");
    body["auto_recompile"] = json!(true);
    let (status, game) = lab.send(Method::POST, IMPORT, body).await;
    assert_eq!(status, StatusCode::CREATED, "{game}");
    assert_ne!(game["status"], "uncompiled");
}

#[tokio::test]
async fn test_only_an_administrator_sees_the_imports_of_the_connected_storage() {
    let server = start(Flavor::Nextcloud, &sample_rom("synthetic rom", None)).await;
    let lab = WebdavLab::with_storage(&server).await;
    lab.import_well(FILE_ID, "Sample").await;
    let (status, _) = lab.send_as(&lab.user, Method::GET, "/api/v1/cloud/imports", Value::Null).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let other = FakeWebdavServer::start(Flavor::Nextcloud).await;
    lab.connect(first_connection(&other)).await;
    assert_eq!(lab.imports().await, [Value::Null; 0]);
}

// Restarts

/// It can stop during the copy, before the file has its name, before the game is saved, and in
/// each part of a transfer.
#[test]
fn test_a_restart_during_an_import_leaves_nothing() {
    // Too large to arrive with the headers of its request
    let rom = sample_rom(&(0..200_000).map(|n| n.to_string()).collect::<String>(), None);
    let outside = Runtime::new().unwrap();
    for (encrypts, method, fault, step) in [
        (false, "GET", FOREVER, "inspecting"),
        (false, "COPY", FOREVER, "copying"),
        (false, "MOVE", FOREVER, "copying"),
        (true, "PUT", Fault::Freeze(100), "uploading"),
        (true, "MOVE", FOREVER, "uploading"),
    ] {
        let server = outside.block_on(start(Flavor::Nextcloud, &rom));
        let first_run = Runtime::new().unwrap();
        let mut lab = first_run.block_on(async {
            let lab = WebdavLab::with_storage(&server).await;
            lab.set_encryption(encrypts).await;
            server.take_requests();
            server.fail_next(method, fault);
            tokio::select! {
                (_, answer) = lab.import(FILE_ID, "Sample") => panic!("{method}: {answer}"),
                () = wait_for_request(&server, method) => {}
            }
            assert_eq!(outcomes(&lab).await, [outcome("running", step)], "{method}");
            lab
        });
        first_run.shutdown_background();
        outside.block_on(async {
            lab.restart_after_a_crash().await;
            lab.state.cloud_imports.recover().await.unwrap();
            assert_eq!(outcomes(&lab).await, [outcome("interrupted", step)], "{method}");
            lab.first_round().await;
            assert_eq!(server.stored_files(), [""; 0], "{method}");
            lab.round(13 * 60).await;
            assert_eq!(lab.waiting_files().await, [""; 0]);
            let last = &lab.imports().await[0];
            assert_eq!((&last["cleanup_pending"], &last["error"]), (&json!(false), &Value::Null));
            assert!(last["finished_at"].is_string());
            assert_eq!(lab.games().await, [""; 0]);
            assert_source_intact(&server, &rom);

            let game = lab.import_well(FILE_ID, "Sample").await;
            assert_eq!(server.stored_files(), [rom_of(&game)]);
        });
    }
}

/// Nextcloud goes on with the copy, and says until its end that the new file does not exist.
#[test]
fn test_a_copy_that_ends_after_a_restart_is_deleted() {
    let rom = sample_rom("synthetic rom", None);
    let outside = Runtime::new().unwrap();
    let server = outside.block_on(start(Flavor::Nextcloud, &rom));
    let first_run = Runtime::new().unwrap();
    let mut lab = first_run.block_on(async {
        let lab = WebdavLab::with_storage(&server).await;
        server.fail_next("COPY", late(2500));
        tokio::select! {
            (_, answer) = lab.import(FILE_ID, "Sample") => panic!("{answer}"),
            () = wait_for_request(&server, "COPY") => {}
        }
        lab
    });
    first_run.shutdown_background();
    outside.block_on(async {
        lab.restart_after_a_crash().await;
        lab.state.cloud_imports.recover().await.unwrap();
        lab.first_round().await;
        assert_eq!(server.stored_files(), [""; 0], "the copy was too fast for this test");
        assert_eq!(lab.imports().await[0]["cleanup_pending"], true);
        wait_until("the end of the copy", async || !server.stored_files().is_empty()).await;

        lab.round(11).await;
        assert_eq!(server.stored_files(), [""; 0]);
        // A larger file could still be on its way
        lab.round(11 * 60).await;
        assert_eq!(lab.imports().await[0]["cleanup_pending"], true);
        lab.round(12 * 60 + 1).await;
        assert_eq!(lab.imports().await[0]["cleanup_pending"], false);
        assert_eq!(lab.waiting_files().await, [""; 0]);
        assert_source_intact(&server, &rom);
    });
}

#[tokio::test]
async fn test_a_restart_after_the_game_was_saved_completes_the_import() {
    let rom = sample_rom("synthetic rom", None);
    let server = start(Flavor::Nextcloud, &rom).await;
    let mut lab = WebdavLab::with_storage(&server).await;
    lab.refused_import("My ROMs/missing.zip").await;
    lab.import_well(FILE_ID, "Deleted").await;
    lab.delete_game("deleted").await;
    let ended = lab.imports().await;
    let game = lab.import_well(FILE_ID, "Sample").await;
    // As the server leaves them if it stops at that moment
    let query = "UPDATE cloud_imports SET status = 'running', game_id = NULL, finished_at = NULL, is_delivered = 0 \
        WHERE game_id = 'sample'";
    sqlx::query(query).execute(&lab.pool).await.unwrap();
    lab.state.cloud_deletions.expect(game.rom_path.as_deref().unwrap()).await.unwrap();

    lab.restart_after_a_crash().await;
    lab.state.cloud_imports.recover().await.unwrap();
    let _deletions = lab.state.cloud_deletions.start().await;
    wait_until("the first round", async || lab.waiting_files().await.is_empty()).await;
    let imports = lab.imports().await;
    let last = &imports[0];
    assert_eq!((&last["status"], &last["game_id"]), (&json!("completed"), &json!("sample")));
    assert_eq!(imports[1..], ended, "it is only about the ones that were running");
    assert_eq!(server.stored_files(), [rom_of(&game)]);
    // The client lost its request with the server
    assert_eq!(lab.import_well(FILE_ID, "Sample").await.id, "sample");
    assert_eq!(lab.games().await, ["sample"]);
}

// Repositories

#[tokio::test]
async fn test_only_the_last_imports_are_kept() {
    let tmp = TempDir::new().unwrap();
    let pool = init_database(&tmp.path().join("imports.db")).await.unwrap();
    let repos: [Arc<dyn CloudImportRepository>; 2] =
        [Arc::new(CloudImportRepositoryImpl::new(pool)), Arc::new(InMemoryCloudImportRepository::default())];
    for repo in repos {
        let new_import = |n: i64| {
            let mut import = CloudImport::new(Uuid::new_v4(), format!("/{n}.zip"), format!("{n}.zip"));
            // Whole seconds, because the database keeps only the milliseconds
            import.started_at = chrono::DateTime::from_timestamp(1_800_000_000 + n, 0).unwrap();
            import
        };
        let running = new_import(0);
        repo.save(&running).await.unwrap();
        let mut last = running.clone();
        for n in 1..=KEPT_IMPORTS as i64 + 5 {
            last = new_import(n);
            repo.save(&last).await.unwrap();
            last.status = CloudImportStatus::Failed;
            last.step = CloudImportStep::Uploading;
            last.size_bytes = Some(5);
            last.rom_path = Some("cloud://webdav/file".to_string());
            last.finished_at = Some(last.started_at);
            last.error = Some(CodedError::new(ErrorCode::DiskSpaceReserved, "text").with("missing_bytes", 7_u64));
            repo.save(&last).await.unwrap();
        }
        let kept = repo.list().await.unwrap();
        assert_eq!(kept.len(), KEPT_IMPORTS + 1);
        assert_eq!((&kept[0], &kept[KEPT_IMPORTS]), (&last, &running));
        assert_eq!(kept[1].file_id, format!("/{}.zip", KEPT_IMPORTS + 4));
    }
}
