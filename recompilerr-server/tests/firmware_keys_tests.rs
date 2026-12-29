//! Whether the keys of a console open its firmware. Every key and system file here is made up.

#[allow(dead_code)]
mod fakes;

use std::path::Path;

use axum::http::StatusCode;
use recompilerr_server::data::model::console_id::ConsoleId;
use recompilerr_server::data::model::firmware_keys_check::FirmwareKeysCheck;
use recompilerr_server::data::model::firmware_keys_status::FirmwareKeysStatus::{self, *};
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::data::repo::settings_repository::SettingsRepository;
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use recompilerr_server::engine::console::switch_keys::SwitchKeys;
use serde_json::{json, Value};
use tempfile::TempDir;

use fakes::firmware_lab::{zip_with, FirmwareLab};
use fakes::sample_nca::{keys_up_to, master_key, nca_with, sample_nca, HEADER_KEY};
use fakes::space_lab::GB;

const WARNING: &str = "The console keys do not open the configured firmware";

fn check_files(console: ConsoleId, firmware: &[u8], keys: &[(&str, &str)]) -> FirmwareKeysCheck {
    let dir = TempDir::new().unwrap();
    let (zip, keys_dir) = (dir.path().join("firmware.zip"), dir.path().join("keys"));
    std::fs::write(&zip, firmware).unwrap();
    std::fs::create_dir(&keys_dir).unwrap();
    for (name, text) in keys {
        std::fs::write(keys_dir.join(name), text).unwrap();
    }
    let adapter = ConsoleRegistry::new_default().get(console).unwrap();
    adapter.check_firmware_keys(&zip, &keys_dir)
}

fn check(files: &[(&str, &[u8])], keys: &str) -> FirmwareKeysStatus {
    check_files(ConsoleId::Switch, &zip_with(files), &[("prod.keys", keys)]).status
}

/// Every title of a real one has a file that all consoles open and another that needs the newest key.
fn firmware_of(generation: u8) -> Vec<u8> {
    zip_with(&[
        ("firmware/0a.cnmt.nca", &sample_nca(0, 0)),
        ("firmware/0b.nca", &sample_nca(2, generation)),
        ("firmware/0c.nca", &sample_nca(2, 4)),
    ])
}

fn without_line(text: &str, name: &str) -> String {
    text.lines().filter(|line| !line.starts_with(name)).map(|line| format!("{line}\n")).collect()
}

#[test]
fn the_newest_key_of_the_firmware_has_to_be_there() {
    let check = |generation, revision| {
        let keys = keys_up_to(revision);
        check_files(ConsoleId::Switch, &firmware_of(generation), &[("prod.keys", &keys)])
    };
    assert_eq!(check(0x16, 0x15), FirmwareKeysCheck { status: Match, ..Default::default() });
    assert_eq!(check(0x16, 0x16).status, Match);
    let older = FirmwareKeysCheck {
        status: Mismatch,
        needed_key: Some("master_key_16".to_string()),
        newest_key: Some("master_key_15".to_string()),
    };
    assert_eq!(check(0x17, 0x15), older);
}

/// The newest key opens nothing of the older files.
#[test]
fn a_gap_in_the_older_keys_is_a_mismatch() {
    let check = |missing: &[&str]| {
        let keys = missing.iter().fold(keys_up_to(0x16), |keys, name| without_line(&keys, name));
        check_files(ConsoleId::Switch, &firmware_of(0x17), &[("prod.keys", &keys)])
    };
    assert_eq!(check(&["master_key_05"]).status, Match);
    // The newest key that is there would not explain it
    let gap = |name: &str| FirmwareKeysCheck {
        status: Mismatch,
        needed_key: Some(name.to_string()),
        newest_key: None,
    };
    assert_eq!(check(&["master_key_03"]), gap("master_key_03"));
    assert_eq!(check(&["master_key_00", "master_key_03"]), gap("master_key_03"));
    let both = check(&["master_key_03", "master_key_16"]);
    assert_eq!(both.needed_key.as_deref(), Some("master_key_16"));
    assert_eq!(both.newest_key.as_deref(), Some("master_key_15"));
}

#[test]
fn other_ways_to_write_the_same_are_accepted() {
    let nca = sample_nca(2, 0x0b);
    let keys = keys_up_to(0x0a);
    assert_eq!(check(&[("0A.NCA", &nca)], &keys.to_uppercase()), Match);
    assert_eq!(check(&[("0a.nca", &nca)], &keys.replace(" = ", "=").replace('\n', "\r\n")), Match);
    // The build gets these without the comment, so they count
    assert_eq!(check(&[("0a.nca", &nca)], &keys.replace('\n', " ; made up = 1\n")), Match);
    assert_eq!(check(&[("0a.nca", &nca)], &keys.replace(" = ", " , ").replace('\n', "# made up\n")), Match);
    // But not a value that is wrong also without it
    let odd = keys_up_to(9) + &format!("master_key_0a = {}0f ; made up\n", master_key(1));
    assert_eq!(check(&[("0a.nca", &nca)], &odd), Mismatch);
    // A folder with the parts of the file, and what macOS adds
    let parts: [(&str, &[u8]); 3] =
        [("0a.nca/00", &nca), ("0a.nca/01", b"part"), ("__MACOSX/._0a.nca", b"x")];
    assert_eq!(check(&parts, &keys), Match);
    assert_eq!(check(&parts, &keys_up_to(9)), Mismatch);

    // Tools also take the key of the area of the file, instead of the master key
    let area = |name| keys_up_to(9) + &format!("key_area_key_{name}_0a = {}\n", master_key(1));
    assert_eq!(check(&[("0a.nca", &nca)], &area("system")), Match);
    assert_eq!(check(&[("0a.nca", &nca)], &area("ocean")), Mismatch);
    let both = [("0a.nca", &nca[..]), ("0b.nca", &nca_with(b"NCA3", 2, 0x0b, 0))];
    let result = check_files(ConsoleId::Switch, &zip_with(&both), &[("a.keys", &area("system"))]);
    assert_eq!(result.status, Mismatch);
    assert_eq!(result.needed_key.as_deref(), Some("master_key_0a"));
    assert_eq!(result.newest_key.as_deref(), Some("master_key_09"));

    // Builds get all the files of the folder
    let split = [("a.keys", keys_up_to(9)), ("b.keys", format!("master_key_0a={}", master_key(1)))];
    let split = split.each_ref().map(|(name, text)| (*name, text.as_str()));
    assert_eq!(check_files(ConsoleId::Switch, &zip_with(&parts), &split).status, Match);
}

#[test]
fn without_enough_to_compare_it_is_unknown() {
    let nca = sample_nca(2, 0x17);
    let files: [(&str, &[u8]); 1] = [("0a.nca", &nca)];
    let keys = keys_up_to(0x15);
    assert_eq!(check(&files, &keys), Mismatch);

    assert_eq!(check(&files, &without_line(&keys, "header_key")), Unknown);
    assert_eq!(check(&files, &without_line(&keys, "master_key")), Unknown);
    let other = keys.replace(&hex::encode(*HEADER_KEY), &"77".repeat(32));
    assert_eq!(check(&files, &other), Unknown);
    assert_eq!(check(&files, "made-up = \u{0}=\nheader_key = short\n===\nmaster_key_ = 1"), Unknown);
    let zip = zip_with(&files);
    assert_eq!(check_files(ConsoleId::Switch, &zip, &[]).status, Unknown);
    assert_eq!(check_files(ConsoleId::Switch, &zip, &[("notes.txt", &keys)]).status, Unknown);
    let no_file = Path::new("/made-up");
    let adapter = ConsoleRegistry::new_default().get(ConsoleId::Switch).unwrap();
    assert_eq!(adapter.check_firmware_keys(no_file, no_file).status, Unknown);
    // Nothing public describes its files
    assert_eq!(check_files(ConsoleId::Switch2, &zip, &[("prod.keys", &keys)]).status, Unknown);
}

#[test]
fn damaged_and_hostile_archives_are_unknown() {
    let keys = keys_up_to(5);
    let (good, newer) = (sample_nca(2, 6), sample_nca(2, 7));
    assert_eq!(check(&[("0a.nca", &good)], &keys), Match);
    // It could need a newer key, unless another file already does
    assert_eq!(check(&[("0a.nca", &good), ("0b.nca", b"short")], &keys), Unknown);
    assert_eq!(check(&[("0a.nca", &good), ("0b.nca", &[7; 0x400])], &keys), Unknown);
    assert_eq!(check(&[("0a.nca", &newer), ("0b.nca", b"short")], &keys), Mismatch);

    let zip = zip_with(&[("0a.nca", &newer)]);
    let keys = [("prod.keys", keys.as_str())];
    for damaged in [&zip[..zip.len() / 2], b"made-up", b""] {
        assert_eq!(check_files(ConsoleId::Switch, damaged, &keys).status, Unknown);
    }

    // Compressed data that never gives a byte: empty blocks, in an entry marked as compressed
    let empty_blocks = [0x00, 0x00, 0x00, 0xFF, 0xFF].repeat(7 << 20);
    let mut zip = zip_with(&[("0a.nca", &empty_blocks), ("0b.nca", &newer)]);
    let directory = zip.windows(4).position(|bytes| bytes == b"PK\x01\x02").unwrap();
    zip[8] = 8;
    zip[directory + 10] = 8;
    // It stops there, so it does not get to the second file
    assert_eq!(check_files(ConsoleId::Switch, &zip, &keys).status, Unknown);
}

#[tokio::test]
async fn the_result_is_right_after_any_of_the_two_files_changes() {
    let server = FirmwareLab::new(100 * GB).await;
    let status = |answer: &(StatusCode, Value)| {
        assert_eq!(answer.0, StatusCode::OK, "{}", answer.1);
        assert_eq!(answer.1["firmware_status"], "configured");
        answer.1["firmware_keys"].clone()
    };
    let unknown = json!({ "status": "unknown", "needed_key": null, "newest_key": null });
    assert_eq!(server.console().await["firmware_keys"], unknown);
    assert_eq!(status(&server.upload(&firmware_of(0x17), None).await), unknown);
    let older =
        json!({ "status": "mismatch", "needed_key": "master_key_16", "newest_key": "master_key_15" });
    let answer = server.upload_keys("prod.keys", &keys_up_to(0x15)).await;
    assert_eq!(status(&answer), older);
    assert_eq!(server.console().await["firmware_keys"], older);
    for revision in 0..=0x15 {
        assert!(!answer.1.to_string().contains(&master_key(revision)[..8]));
    }

    let answer = server.upload_keys("prod.keys", &keys_up_to(0x16)).await;
    assert_eq!(status(&answer)["status"], "match");
    assert_eq!(status(&server.upload(&firmware_of(0x18), None).await)["status"], "mismatch");
    assert_eq!(status(&server.upload(&firmware_of(0x17), None).await)["status"], "match");
    assert_eq!(server.console().await["firmware_keys"]["status"], "match");
}

#[tokio::test]
async fn a_build_warns_once_that_the_keys_do_not_open_the_firmware() {
    let server = FirmwareLab::new(200 * GB).await;
    let mut settings = server.lab.settings.get_settings().await.unwrap();
    settings.target_os.linux = true;
    settings.target_os.windows = true;
    server.lab.settings.save_settings(&settings).await.unwrap();
    server.lab.runner.permits.add_permits(10);
    server.upload(&firmware_of(0x17), None).await;

    server.build("unknown").await;
    server.upload_keys("prod.keys", &keys_up_to(0x15)).await;
    server.build("older").await;
    server.upload_keys("prod.keys", &keys_up_to(0x16)).await;
    server.build("matching").await;

    let platforms = server.lab.runner.platforms.lock().unwrap().clone();
    assert_eq!(platforms, [TargetOs::Windows, TargetOs::Linux].repeat(3));
    for (id, warnings) in [("unknown", 0), ("older", 1), ("matching", 0)] {
        let log = server.lab.log_of(id).await;
        assert_eq!(log.matches(WARNING).count(), warnings, "{id}: {log}");
    }
    let log = server.lab.log_of("older").await;
    assert!(log.contains("it needs master_key_16, and the newest key is master_key_15"), "{log}");
}

#[tokio::test]
async fn all_the_builds_of_a_job_know_the_same_about_the_keys() {
    let server = FirmwareLab::new(200 * GB).await;
    let lab = &server.lab;
    let mut settings = lab.settings.get_settings().await.unwrap();
    settings.target_os.linux = true;
    settings.target_os.windows = true;
    lab.settings.save_settings(&settings).await.unwrap();
    server.upload(&firmware_of(0x17), None).await;
    server.upload_keys("prod.keys", &keys_up_to(0x15)).await;
    lab.add_game("game").await;
    lab.enqueue("game").await;
    lab.wait_until_started(1).await;
    server.upload_keys("prod.keys", &keys_up_to(0x16)).await;
    lab.runner.permits.add_permits(2);
    lab.wait_for_status("game", GameStatus::Ready).await;
    lab.runner.permits.add_permits(1);
    server.build("next").await;
    let known: Vec<_> = lab.runner.firmware_keys.lock().unwrap().iter().map(|k| k.status).collect();
    assert_eq!(known, [Mismatch, Mismatch, Match, Match]);
    let first = lab.runner.firmware_keys.lock().unwrap()[0].clone();
    assert_eq!(first.needed_key.as_deref(), Some("master_key_16"));
}

#[test]
fn debug_hides_the_keys() {
    let dir = TempDir::new().unwrap();
    std::fs::write(dir.path().join("prod.keys"), keys_up_to(3)).unwrap();
    let keys = SwitchKeys::read(dir.path());
    assert_eq!(keys.header_key().as_ref(), Some(&*HEADER_KEY));
    let text = format!("{keys:?}");
    assert!(text.contains("[REDACTED]") && !text.contains(&hex::encode(*HEADER_KEY)[..8]), "{text}");
    assert!(!text.contains(&master_key(3)[..8]), "{text}");
}
