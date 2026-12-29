//! The firmware of a console: what is accepted, where it goes and where it never does. Every archive
//! here is made of made-up bytes.

#[allow(dead_code)]
mod fakes;

use std::io::{Cursor, Write};

use axum::body::Body;
use axum::http::{Method, StatusCode};
use recompilerr_server::data::model::console_id::ConsoleId;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use recompilerr_server::engine::console::firmware_archive::{
    FirmwareArchive, MAX_FIRMWARE_BYTES, MAX_FIRMWARE_ENTRIES,
};
use serde_json::{json, Value};
use zip::write::SimpleFileOptions;
use zip::{AesMode, ZipWriter};

use fakes::firmware_lab::{zip_with, FirmwareLab, FIRMWARE};
use fakes::space_lab::GB;

const SYSTEM_FILE: &[u8] = b"made-up system file";

fn sample() -> Vec<u8> {
    zip_with(&[("firmware/0a.nca", SYSTEM_FILE), ("firmware/0b.nca/00", b"part"), ("notes.txt", b"x")])
}

/// Changes bytes of an archive that the library would not write.
fn patched(mut zip: Vec<u8>, from: &[u8], to: &[u8]) -> Vec<u8> {
    let places: Vec<usize> =
        (0..zip.len() - from.len()).filter(|i| zip[*i..].starts_with(from)).collect();
    assert!(!places.is_empty());
    for place in places {
        zip[place..place + to.len()].copy_from_slice(to);
    }
    zip
}

#[tokio::test]
async fn a_firmware_is_saved_shown_replaced_and_deleted() {
    let server = FirmwareLab::new(100 * GB).await;
    let before = server.console().await;
    assert_eq!(before["firmware_status"], "missing");
    assert_eq!(before["firmware_summary"], Value::Null);

    let (status, console) = server.upload(&sample(), None).await;
    assert_eq!(status, StatusCode::OK, "{console}");
    assert_eq!(console["firmware_status"], "configured");
    assert_eq!(console["firmware_summary"]["file_count"], 2);
    assert_eq!(console["firmware_summary"]["size_bytes"], sample().len());

    let smaller = zip_with(&[("0c.nca", b"another")]);
    let (status, _) = server.upload(&smaller, Some(smaller.len() as u64 + 200)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(server.console().await["firmware_summary"]["file_count"], 1);
    assert_eq!(server.files().len(), 1);
    assert_eq!(std::fs::read(&server.files()[0]).unwrap(), smaller);

    for _ in 0..2 {
        let request = server.request(Method::DELETE, FIRMWARE).body(Body::empty()).unwrap();
        let (status, console) = server.send(request).await;
        assert_eq!((status, &console["firmware_status"]), (StatusCode::OK, &json!("missing")));
    }
    assert!(server.files().is_empty());
}

#[tokio::test]
async fn an_upload_that_fails_keeps_the_earlier_firmware() {
    let server = FirmwareLab::new(100 * GB).await;
    server.upload(&sample(), None).await;
    let encrypted = {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().with_aes_encryption(AesMode::Aes256, "made-up");
        zip.start_file("0a.nca", options).unwrap();
        zip.write_all(SYSTEM_FILE).unwrap();
        zip.finish().unwrap().into_inner()
    };
    let linked = {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file("0a.nca", SimpleFileOptions::default()).unwrap();
        zip.write_all(SYSTEM_FILE).unwrap();
        zip.add_symlink("link", "/etc", SimpleFileOptions::default()).unwrap();
        zip.finish().unwrap().into_inner()
    };
    let sample_with = |name| zip_with(&[("0a.nca", SYSTEM_FILE), (name, b"x")]);
    let many: Vec<String> = (0..=MAX_FIRMWARE_ENTRIES).map(|i| format!("{i}.nca")).collect();
    let many: Vec<(&str, &[u8])> = many.iter().map(|name| (name.as_str(), &b"x"[..])).collect();
    // Three files that say that they have almost 4 GiB each
    let huge = zip_with(&[("0.nca", &[1; 77]), ("1.nca", &[2; 77]), ("2.nca", &[3; 77])]);
    let huge = patched(huge, &[77, 0, 0, 0, 77, 0, 0, 0], &[77, 0, 0, 0, 0, 0, 0, 0xf0]);

    for (what, zip, code) in [
        ("no file", vec![], "firmware_file_missing"),
        ("not a zip", b"made-up".to_vec(), "zip_invalid"),
        ("cut", sample()[..60].to_vec(), "zip_invalid"),
        ("damaged", patched(sample(), b"made-up", b"xxxx-up"), "zip_invalid"),
        ("a game", zip_with(&[("game.nsp", b"x")]), "firmware_invalid"),
        ("password", encrypted, "firmware_encrypted"),
        ("link", linked, "firmware_unsafe"),
        ("parent folder", patched(sample_with("aa/b.nca"), b"aa/b", b"../b"), "firmware_unsafe"),
        ("absolute path", patched(sample_with("abc.nca"), b"abc", b"/bc"), "firmware_unsafe"),
        ("drive", patched(sample_with("abc.nca"), b"abc", b"C:c"), "firmware_unsafe"),
        ("backslash", patched(sample_with("abc.nca"), b"abc", b"a\\c"), "firmware_unsafe"),
        ("too many files", zip_with(&many), "firmware_unsafe"),
        ("too much data", huge, "firmware_unsafe"),
    ] {
        let (status, error) = server.upload(&zip, None).await;
        assert_eq!((status, &error["code"]), (StatusCode::BAD_REQUEST, &json!(code)), "{what}");
        assert_eq!(server.files().len(), 1, "{what}");
        assert_eq!(std::fs::read(&server.files()[0]).unwrap(), sample(), "{what}");
    }
}

/// The list of files decides nothing alone: a file can have more data than it says.
#[test]
fn a_file_with_more_data_than_it_says_is_found() {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("0a.nca", SimpleFileOptions::default()).unwrap();
    zip.write_all(&vec![0; 0x0012_3456]).unwrap();
    let zip = zip.finish().unwrap().into_inner();
    let zip = patched(zip, &0x0012_3456u32.to_le_bytes(), &9u32.to_le_bytes());
    let tmp = tempfile::TempDir::new().unwrap();
    let path = tmp.path().join("a.zip");
    std::fs::write(&path, zip).unwrap();
    let adapter = ConsoleRegistry::new_default().get(ConsoleId::Switch).unwrap();
    assert!(FirmwareArchive::read(&path, adapter.as_ref()).is_ok());
    assert!(FirmwareArchive::verify(&path, adapter.as_ref()).is_err());
}

#[tokio::test]
async fn a_firmware_needs_space_and_has_a_limit() {
    let server = FirmwareLab::new(3 * GB).await;
    let (status, error) = server.upload(&sample(), Some(MAX_FIRMWARE_BYTES + GB)).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!((&error["code"], &error["params"]["max_gib"]), (&json!("firmware_too_large"), &json!(4)));

    let (status, error) = server.upload(&sample(), Some(3 * GB)).await;
    assert_eq!((status.as_u16(), &error["code"]), (507, &json!("disk_space_insufficient")));

    // Nothing says its size here, so the space is checked while it arrives
    let full = FirmwareLab::new(GB).await;
    let (status, _) = full.upload(&sample(), None).await;
    assert_eq!(status.as_u16(), 507);
    assert!(server.files().is_empty() && full.files().is_empty());
}

#[tokio::test]
async fn only_an_admin_can_change_the_firmware() {
    let mut server = FirmwareLab::new(100 * GB).await;
    server.upload(&sample(), None).await;
    let user = json!({
        "username": "reader", "display_name": "Reader", "password": "SamplePassword123!", "role": "USER",
    });
    server.json("/api/v1/users", user.clone()).await;
    let session = server.json("/api/v1/auth/login", user).await;
    for (token, status) in [(session["token"].as_str().unwrap(), 403), ("", 401)] {
        server.token = token.to_string();
        assert_eq!(server.upload(&sample(), None).await.0.as_u16(), status);
        let request = server.request(Method::DELETE, FIRMWARE).body(Body::empty()).unwrap();
        assert_eq!(server.send(request).await.0.as_u16(), status);
    }
    assert_eq!(server.files().len(), 1);
}

#[tokio::test]
async fn unfinished_uploads_are_deleted_at_the_start() {
    let server = FirmwareLab::new(100 * GB).await;
    server.upload(&sample(), None).await;
    let store = server.lab.state.config.firmware();
    let left = store.start_upload(ConsoleId::Switch).unwrap();
    std::fs::write(left.path(), "part").unwrap();
    // As if the server had stopped
    std::mem::forget(left);
    assert_eq!(server.files().len(), 2);
    store.remove_unfinished();
    assert_eq!(server.files().len(), 1);
    assert_eq!(server.console().await["firmware_status"], "configured");
}

#[tokio::test]
async fn builds_get_the_firmware_of_their_console_only_if_there_is_one() {
    let server = FirmwareLab::new(200 * GB).await;
    server.build("without").await;
    server.upload(&sample(), None).await;
    server.build("with").await;
    let saved = server.files()[0].clone();
    assert_eq!(*server.lab.runner.firmware.lock().unwrap(), [None, Some(saved)]);
    for id in ["without", "with"] {
        assert_eq!(server.lab.game(id).await.status, GameStatus::Ready);
    }
}

#[tokio::test]
async fn a_package_with_raw_firmware_is_never_ready() {
    let server = FirmwareLab::new(200 * GB).await;
    server.upload(&sample(), None).await;
    let extracted = [SYSTEM_FILE, b" extracted"].concat();
    // Names say nothing, and data of the same size can be something else
    let other = vec![b'x'; SYSTEM_FILE.len()];
    for (id, content, status) in [
        ("system-file", SYSTEM_FILE.to_vec(), GameStatus::Failed),
        ("archive", sample(), GameStatus::Failed),
        ("extracted", extracted, GameStatus::Ready),
        ("other", other, GameStatus::Ready),
    ] {
        *server.lab.runner.extra_file.lock().unwrap() = Some(content);
        server.build(id).await;
        let game = server.lab.game(id).await;
        assert_eq!(game.status, status, "{id}: {:?}", game.error_diagnosis);
        if status == GameStatus::Failed {
            let log = server.lab.log_of(id).await;
            assert!(log.contains("raw file of the console firmware"), "{log}");
        }
    }
}
