//! What each way to add a ROM does with its console, and with an archive that has no game. All the
//! TitleIDs are made up.

#[allow(dead_code)]
mod fakes;

use std::io::{Cursor, Write};
use std::time::{Duration, Instant};

use axum::http::{Method, StatusCode};
use recompilerr_server::api::handlers::upload_handler::reap_uploads;
use recompilerr_server::data::model::console_id::ConsoleId;
use recompilerr_server::data::model::upload_session::{UPLOAD_ABANDONED_TTL, UPLOAD_AWAITS_CONSOLE_TTL};
use serde_json::{json, Value};
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

use fakes::fake_webdav_server::{FakeWebdavServer, Flavor};
use fakes::webdav_lab::{assert_logged, WebdavLab};

const SWITCH: &str = "Sample [01000000DEAD0000].nsp";
const SWITCH2: &str = "Sample [04000000DEAD0000].nsp";
/// It says nothing about its console
const UNKNOWN: &str = "game.bin";
const UPLOADS: &str = "/api/v1/uploads";

fn zip_of(names: &[&str]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for name in names {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(b"synthetic").unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// The address of a complete upload of an archive with these files.
async fn upload(lab: &WebdavLab, console: &str, names: &[&str]) -> String {
    let rom = zip_of(names);
    let body = json!({
        "file_name": "dump.zip", "total_bytes": rom.len(), "console_id": console,
        "game_name": "Sample", "auto_recompile": false,
    });
    let (status, session) = lab.send(Method::POST, UPLOADS, body).await;
    assert_eq!(status, StatusCode::CREATED, "{session}");
    assert_eq!(session["console_id"], console);
    let uri = format!("{UPLOADS}/{}", session["id"].as_str().unwrap());
    assert_eq!(lab.send_chunk(&uri, &rom).await, StatusCode::OK);
    uri
}

async fn complete_as(lab: &WebdavLab, upload: &str, console: &str) -> (StatusCode, Value) {
    lab.send(Method::POST, &format!("{upload}/complete"), json!({ "console_id": console })).await
}

fn code(answer: &(StatusCode, Value)) -> (u16, &str) {
    (answer.0.as_u16(), answer.1["code"].as_str().unwrap_or_default())
}

fn local_roms(lab: &WebdavLab) -> usize {
    let consoles = std::fs::read_dir(&lab.state.config.roms_dir).into_iter().flatten().flatten();
    consoles.map(|dir| std::fs::read_dir(dir.path()).map_or(0, |files| files.count())).sum()
}

#[tokio::test]
async fn an_upload_finds_its_console() {
    let lab = WebdavLab::new().await;
    for (name, console, confidence) in
        [(SWITCH, ConsoleId::Switch, "likely"), (SWITCH2, ConsoleId::Switch2, "strong")]
    {
        let uri = upload(&lab, "auto", &[name]).await;
        let (status, body) = lab.complete(&uri).await;
        assert_eq!((status, &body["console_warning"]), (StatusCode::CREATED, &Value::Null), "{body}");
        let game = lab.game(body["id"].as_str().unwrap()).await;
        assert_eq!(game.console_id, console);
        let folder = lab.state.config.roms_dir.join(console.as_str());
        assert!(std::path::Path::new(game.rom_path.as_deref().unwrap()).starts_with(folder));
        let line = format!("Console: {}, detected from the names in the archive ({confidence}:", console.display_name());
        assert_logged(&game, &line);
    }
}

#[tokio::test]
async fn a_chosen_console_is_accepted_and_the_answer_warns_about_a_contradiction() {
    let lab = WebdavLab::new().await;
    for (name, chosen, warning) in [
        (SWITCH2, "switch", Some("looks like a Nintendo Switch 2 dump")),
        ("game.z64", "switch", Some("looks like a Nintendo 64 game")),
        ("game.3ds", "switch2", Some("has a .3ds file")),
        ("game.nup", "switch", Some("could be a Nintendo Switch 2 dump")),
        ("Sample [01000000DEAD0000].nsp2", "switch", Some("could be a Nintendo Switch 2 dump")),
        ("Sample [01000000DEAD0000].nup", "switch", None),
        (SWITCH, "switch", None),
        (SWITCH, "switch2", None),
        (UNKNOWN, "switch", None),
    ] {
        let uri = upload(&lab, chosen, &[name]).await;
        let (status, body) = lab.complete(&uri).await;
        assert_eq!((status, body["console_id"].as_str()), (StatusCode::CREATED, Some(chosen)), "{body}");
        let got = body["console_warning"].as_str();
        assert_eq!(got.is_some(), warning.is_some(), "{name}: {got:?}");
        assert!(warning.is_none_or(|text| got.unwrap().contains(text)), "{name}: {got:?}");
        assert_logged(&lab.game(body["id"].as_str().unwrap()).await, "chosen in the request");
        // The same answer for a client that lost the first one
        assert_eq!(lab.complete(&uri).await.1["console_warning"], body["console_warning"]);
    }
}

#[tokio::test]
async fn an_upload_without_a_known_console_waits_for_one() {
    let lab = WebdavLab::new().await;
    let uri = upload(&lab, "auto", &[UNKNOWN]).await;
    assert_eq!(lab.get(UPLOADS).await[0]["awaits_console"], false);
    for _ in 0..2 {
        assert_eq!(code(&lab.complete(&uri).await), (409, "console_undetermined"));
    }
    assert_eq!((lab.local_uploads(), local_roms(&lab), lab.games().await.len()), (1, 0, 0));
    let waiting = lab.get(UPLOADS).await;
    assert_eq!((&waiting[0]["awaits_console"], &waiting[0]["console_id"]), (&json!(true), &json!("auto")));

    assert_eq!(code(&complete_as(&lab, &uri, "n64").await), (400, "console_not_enabled"));
    assert_eq!(code(&complete_as(&lab, &uri, "other").await), (400, "invalid_request"));
    let (status, game) = complete_as(&lab, &uri, "switch2").await;
    assert_eq!((status, &game["console_id"]), (StatusCode::CREATED, &json!("switch2")), "{game}");
    assert_eq!((lab.local_uploads(), local_roms(&lab)), (0, 1));
    assert_eq!(lab.get(UPLOADS).await, json!([]));
}

#[tokio::test]
async fn a_file_that_waits_for_its_console_is_kept_for_a_day() {
    let lab = WebdavLab::new().await;
    let waiting = upload(&lab, "auto", &[UNKNOWN]).await;
    assert_eq!(lab.complete(&waiting).await.0, StatusCode::CONFLICT);
    let canceled = upload(&lab, "auto", &[UNKNOWN]).await;
    assert_eq!(lab.complete(&canceled).await.0, StatusCode::CONFLICT);
    upload(&lab, "auto", &[UNKNOWN]).await; // nobody completes it
    assert_eq!(lab.local_uploads(), 3);

    assert_eq!(lab.send(Method::DELETE, &canceled, Value::Null).await.0, StatusCode::OK);
    assert_eq!(lab.local_uploads(), 2);
    reap_uploads(&lab.state, Instant::now() + UPLOAD_ABANDONED_TTL).await;
    assert_eq!(lab.local_uploads(), 1);
    reap_uploads(&lab.state, Instant::now() + UPLOAD_AWAITS_CONSOLE_TTL - Duration::from_secs(60)).await;
    assert_eq!(lab.local_uploads(), 1);
    reap_uploads(&lab.state, Instant::now() + UPLOAD_AWAITS_CONSOLE_TTL).await;
    assert_eq!((lab.local_uploads(), lab.get(UPLOADS).await), (0, json!([])));
}

#[tokio::test]
async fn an_archive_that_cannot_be_a_game_of_the_server_is_not_stored() {
    let lab = WebdavLab::new().await;
    for (console, name, expected) in [
        ("switch", "notes.txt", (400, "zip_without_game")),
        ("auto", "notes.txt", (400, "zip_without_game")),
        ("auto", "game.z64", (400, "console_not_enabled")),
        ("auto", "game.3ds", (400, "rom_format_unsupported")),
    ] {
        let uri = upload(&lab, console, &[name]).await;
        assert_eq!(code(&lab.complete(&uri).await), expected, "{console} {name}");
        assert_eq!((local_roms(&lab), lab.games().await.len()), (0, 0));
        assert_eq!(lab.get(UPLOADS).await[0]["awaits_console"], false);
        assert_eq!(lab.send(Method::DELETE, &uri, Value::Null).await.0, StatusCode::OK);
    }
}

#[tokio::test]
async fn an_import_from_webdav_decides_before_it_copies_anything() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    for (file, name) in [("switch2", SWITCH2), ("unknown", UNKNOWN), ("notes", "notes.txt"), ("3ds", "game.3ds")] {
        server.write(&format!("My ROMs/{file}.zip"), &zip_of(&[name]));
    }
    let lab = WebdavLab::with_storage(&server).await;
    let import = async |file: &str, console: &str| {
        let body = json!({
            "file_id": format!("/My ROMs/{file}.zip"), "file_name": "dump.zip", "console_id": console,
        });
        lab.send(Method::POST, "/api/v1/cloud/import-rom", body).await
    };
    for encrypt_files in [false, true] {
        lab.set_encryption(encrypt_files).await;
        server.take_requests();
        for (file, console, expected) in [
            ("notes", "switch", (400, "zip_without_game")),
            ("notes", "auto", (400, "zip_without_game")),
            ("unknown", "auto", (409, "console_undetermined")),
            ("3ds", "auto", (400, "rom_format_unsupported")),
        ] {
            assert_eq!(code(&import(file, console).await), expected, "{file} {console}");
            assert_eq!(lab.imports().await[0]["step"], "inspecting");
        }
        let requests = server.take_requests();
        let is_read = |request: &String| request.starts_with("PROPFIND ") || request.starts_with("GET ");
        assert!(requests.iter().all(is_read), "{requests:?}");
    }
    assert_eq!((server.stored_files().len(), lab.games().await.len()), (0, 0));

    lab.set_encryption(false).await;
    let (status, game) = import("switch2", "auto").await;
    assert_eq!((status, &game["console_id"]), (StatusCode::CREATED, &json!("switch2")), "{game}");
    let (status, game) = import("unknown", "switch").await;
    assert_eq!((status, &game["console_warning"]), (StatusCode::CREATED, &Value::Null), "{game}");
    let (_, game) = import("switch2", "switch").await;
    assert!(game["console_warning"].as_str().unwrap().contains("looks like a Nintendo Switch 2"), "{game}");
}
