//! The copy of the keys that a build gets. Every key here is made up.

#[allow(dead_code)]
mod fakes;

use std::path::{Path, PathBuf};

use recompilerr_server::data::model::console_id::ConsoleId;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::engine::console::build_keys::copy_build_keys;
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use tempfile::TempDir;

use fakes::firmware_lab::FirmwareLab;
use fakes::sample_nca::{keys_up_to, master_key};
use fakes::space_lab::GB;

const NOTE: &str = "a copy of the console keys without";

/// A made-up value with that many digits.
fn value(digits: usize) -> String {
    "0123456789abcdef".repeat(digits / 16 + 1)[..digits].to_string()
}

/// What the build gets of one file, and the names of what is left out.
fn copy_of(console: ConsoleId, name: &str, content: &[u8]) -> (Vec<u8>, Vec<String>) {
    let dir = TempDir::new().unwrap();
    let (from, to) = (dir.path().join("from"), dir.path().join("to"));
    std::fs::create_dir(&from).unwrap();
    std::fs::write(from.join(name), content).unwrap();
    let adapter = ConsoleRegistry::new_default().get(console).unwrap();
    let names = copy_build_keys(&from, &to, adapter.as_ref()).unwrap();
    assert_eq!(std::fs::read(from.join(name)).unwrap(), content, "the original changed");
    (std::fs::read(to.join(name)).unwrap(), names)
}

#[test]
fn only_the_lines_that_no_tool_can_use_are_left_out() {
    let good = [
        "; a comment = 12".to_string(),
        "# another one".to_string(),
        String::new(),
        format!("master_key_00 = {}", value(32)),
        format!("  MASTER_KEY_0A={}  ", value(32).to_uppercase()),
        format!("master_kek_source_0b , {}", value(32)),
        format!("key_area_key_application_0c = {}", value(32)),
        format!("key_area_key_application_source = {}", value(32)),
        format!("header_key = {}", value(64)),
        format!("sd_card_save_key_source = {}", value(64)),
        format!("keyblob_00 = {}", value(288)),
        format!("keyblob_key_00 = {}", value(32)),
        format!("encrypted_keyblob_00 = {}", value(352)),
        format!("beta_nca0_exponent = {}", value(512)),
        format!("{} = {}", value(32), value(32)),
        // Not known, so nothing says how long they are
        format!("made_up_modulus_00 = {}", value(512)),
        format!("made_up_key = {}", value(34)),
        format!("eticket_rsa_keypair = {}", value(1056)),
        "made_up_version = 1.0".to_string(),
        "not a key".to_string(),
    ];
    let bad = [
        ("master_kek_source_0e", format!("master_kek_source_0e = {}", value(34))),
        ("mariko_master_kek_source_0e", format!("mariko_master_kek_source_0E={}", value(34))),
        ("master_key_02", format!("master_key_02 = {}", value(31))),
        ("master_key_03", "master_key_03 =".to_string()),
        ("titlekek_04", format!("titlekek_04 = {}x", value(31))),
        ("header_key", format!("header_key = {}", value(32))),
        ("keyblob_05", format!("keyblob_05 = {}", value(32))),
        ("a title key", format!("{} = {}", value(32), value(34))),
    ];
    for end in ["\n", "\r\n"] {
        let expected: String = good.iter().map(|line| format!("{line}{end}")).collect();
        let mut all = expected.clone();
        // At the start, in the middle and at the end, which has no line ending
        all.insert_str(0, &format!("{}{end}", bad[0].1));
        let middle = all.find("header_key").unwrap();
        for (_, line) in &bad[1..7] {
            all.insert_str(middle, &format!("{line}{end}"));
        }
        all += &bad[7].1;
        let (copy, mut names) = copy_of(ConsoleId::Switch, "prod.keys", all.as_bytes());
        assert_eq!(String::from_utf8(copy).unwrap(), expected);
        let mut expected_names = bad.each_ref().map(|(name, _)| name.to_string());
        names.sort();
        expected_names.sort();
        assert_eq!(names, expected_names);
    }
}

/// hactool takes the comment as a part of the value and stops, but the key is good.
#[test]
fn a_comment_after_a_good_value_is_left_out_and_the_key_stays() {
    for end in ["", "\n", "\r\n"] {
        for name in ["header_key".to_string(), "Master_Key_01".to_string(), value(32)] {
            let digits = if name == "header_key" { 64 } else { 32 };
            for comment in [" ; made up", "# 1 = 2", "\t;\u{f1}", ";"] {
                let good = format!(" {name} = {}", value(digits));
                let (copy, names) =
                    copy_of(ConsoleId::Switch, "prod.keys", format!("{good}{comment}{end}").as_bytes());
                assert_eq!(String::from_utf8(copy).unwrap(), format!("{good}{end}"));
                assert!(names.is_empty());
            }
        }
    }
    let odd = format!("master_key_01 = {} ; made up\n", value(34));
    let expected = (Vec::new(), vec!["master_key_01".to_string()]);
    assert_eq!(copy_of(ConsoleId::Switch, "prod.keys", odd.as_bytes()), expected);
    let unknown = format!("made_up_key = {} ; made up\n", value(32));
    assert_eq!(copy_of(ConsoleId::Switch, "prod.keys", unknown.as_bytes()).0, unknown.as_bytes());
}

/// hactool ignores the other revisions, whatever their value is.
#[test]
fn only_the_revisions_that_hactool_reads_are_left_out() {
    let kinds = [
        ("keyblob_", 0x00, 0x05),
        ("keyblob_key_", 0x00, 0x05),
        ("keyblob_key_source_", 0x00, 0x05),
        ("keyblob_mac_key_", 0x00, 0x05),
        ("encrypted_keyblob_", 0x00, 0x05),
        ("mariko_aes_class_key_", 0x00, 0x0b),
        ("tsec_auth_signature_", 0x00, 0x19),
        ("tsec_root_key_", 0x00, 0x19),
        ("master_kek_source_", 0x06, 0x1f),
        ("package1_mac_key_", 0x06, 0x1f),
        ("mariko_master_kek_source_", 0x00, 0x1f),
        ("master_kek_", 0x00, 0x1f),
        ("master_key_", 0x00, 0x1f),
        ("package1_key_", 0x00, 0x1f),
        ("package2_key_", 0x00, 0x1f),
        ("titlekek_", 0x00, 0x1f),
        ("key_area_key_application_", 0x00, 0x1f),
        ("key_area_key_ocean_", 0x00, 0x1f),
        ("key_area_key_system_", 0x00, 0x1f),
    ];
    for (kind, first, last) in kinds {
        let line = |revision: u32| format!("{kind}{revision:02x} = {}\n", value(34));
        let all: String = (0..=0xff).map(line).collect();
        let stay: String = (0..=0xff).filter(|n| !(first..=last).contains(n)).map(line).collect();
        let (copy, names) = copy_of(ConsoleId::Switch, "prod.keys", all.as_bytes());
        assert_eq!(String::from_utf8(copy).unwrap(), stay, "{kind}");
        let left_out: Vec<_> = (first..=last).map(|n| format!("{kind}{n:02x}")).collect();
        assert_eq!(names, left_out);
    }
}

#[test]
fn everything_else_stays_byte_for_byte() {
    let bad = format!("master_key_00 = {}\n", value(34));
    let same = |console, name, content: &[u8]| {
        assert_eq!(copy_of(console, name, content), (content.to_vec(), vec![]), "{name}");
    };
    same(ConsoleId::Switch, "notes.txt", bad.as_bytes());
    same(ConsoleId::Switch2, "prod.keys", bad.as_bytes());
    // Bytes that are not text, and line endings that would make one line of all
    same(ConsoleId::Switch, "a.keys", b"\xff\xfe = \x00\nmaster_\xff = 12\n");
    let old_endings = format!("master_key_00 = {}\rmaster_key_01 = {}\r", value(34), value(32));
    same(ConsoleId::Switch, "b.keys", old_endings.as_bytes());
    same(ConsoleId::Switch, "c.keys", b"");
}

#[cfg(unix)]
#[test]
fn the_copy_has_the_same_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new().unwrap();
    let (from, to) = (dir.path().join("from"), dir.path().join("to"));
    std::fs::create_dir(&from).unwrap();
    let adapter = ConsoleRegistry::new_default().get(ConsoleId::Switch).unwrap();
    for (name, mode) in [("a.keys", 0o440), ("b.keys", 0o644)] {
        std::fs::write(from.join(name), keys_up_to(1)).unwrap();
        std::fs::set_permissions(from.join(name), PermissionsExt::from_mode(mode)).unwrap();
    }
    copy_build_keys(&from, &to, adapter.as_ref()).unwrap();
    for (name, mode) in [("a.keys", 0o440), ("b.keys", 0o644)] {
        let copy = std::fs::metadata(to.join(name)).unwrap();
        assert_eq!(copy.permissions().mode() & 0o777, mode, "{name}");
    }
}

fn read(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("prod.keys")).unwrap()
}

#[tokio::test]
async fn a_build_gets_the_copy_which_ends_with_the_job() {
    let server = FirmwareLab::new(200 * GB).await;
    let odd = "fedcba98765432100123456789abcdef0f";
    let good = keys_up_to(3);
    let keys = format!("{good}master_kek_source_0e = {odd}\n");
    server.upload_keys("prod.keys", &keys).await;
    let lab = &server.lab;
    let saved = lab.state.config.keys_dir().join("switch");
    let copies = || -> Vec<PathBuf> { lab.runner.keys.lock().unwrap().iter().flatten().cloned().collect() };

    // Ends well
    lab.add_game("ready").await;
    lab.enqueue("ready").await;
    lab.wait_until_started(1).await;
    let copy = copies()[0].clone();
    assert!(copy.starts_with(lab.state.config.work_dir.join("ready")));
    assert_eq!(read(&copy), good);
    lab.runner.permits.add_permits(1);
    lab.wait_for_status("ready", GameStatus::Ready).await;
    lab.wait_until_idle().await;
    assert!(!copy.exists());

    let log = lab.log_of("ready").await;
    assert!(log.contains(&format!("{NOTE} 1 line(s)")), "{log}");
    assert!(log.contains("master_kek_source_0e") && !log.contains(&odd[..8]), "{log}");

    // Cancelled
    lab.add_game("cancelled").await;
    lab.enqueue("cancelled").await;
    lab.wait_until_started(2).await;
    let copy = copies()[1].clone();
    assert_eq!(read(&copy), good);
    lab.state.scheduler.cancel_build("cancelled").await.unwrap();
    lab.wait_until_idle().await;
    assert!(!copy.exists());

    // Without a line to leave out there is nothing to say
    server.upload_keys("prod.keys", &good).await;
    server.build("clean").await;
    assert!(!lab.log_of("clean").await.contains(NOTE));
    assert_eq!(read(&saved), good);
    assert!(good.contains(&master_key(3)));
}
