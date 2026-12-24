use std::io::Write;

use recompilerr_server::engine::console::console_adapter::{ConsoleAdapter, RomInspection};
use recompilerr_server::engine::console::switch_adapter::SwitchAdapter;
use tempfile::TempDir;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

const BASE: &str = "Super Mario Odyssey [0100000000010000][v0].nsp";
const UPDATE: &str = "SUPER MARIO ODYSSEY [0100000000010800][v393216][Update v1.4.1].nsp";
const OLD_UPDATE: &str = "Super Mario Odyssey [0100000000010800][v262144].nsp";
const DLC: &str = "Super Mario Odyssey [0100000000011001][v0][DLC].nsp";

fn inspect(file_name: &str, entries: &[&str]) -> RomInspection {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("upload.zip");
    let mut zw = ZipWriter::new(std::fs::File::create(&path).unwrap());
    for entry in entries {
        zw.start_file(*entry, SimpleFileOptions::default()).unwrap();
        zw.write_all(b"synthetic").unwrap();
    }
    zw.finish().unwrap();
    SwitchAdapter.inspect_rom_archive(&path, file_name).unwrap()
}

#[test]
fn test_base_title_id_wins_in_any_entry_order() {
    for entries in [
        [UPDATE, BASE, OLD_UPDATE, DLC],
        [BASE, UPDATE, DLC, OLD_UPDATE],
        [DLC, OLD_UPDATE, UPDATE, BASE],
    ] {
        let info = inspect("game.zip", &entries);
        assert_eq!(info.title_id, "0100000000010000", "{:?}", entries);
        assert_eq!(info.inferred_title.as_deref(), Some("Super Mario Odyssey"));
    }

    // A base ID found as such beats the one derived from another game's update
    let info = inspect("game.zip", &["[010093801237C800].nsp", BASE]);
    assert_eq!(info.title_id, "0100000000010000");
}

#[test]
fn test_update_or_dlc_alone_resolves_to_the_base_title_id() {
    for entry in [UPDATE, DLC] {
        assert_eq!(inspect("game.zip", &[entry]).title_id, "0100000000010000");
    }
}

#[test]
fn test_title_id_in_the_zip_name() {
    for name in [
        "Game [0100000000010000].zip",
        "Game [0100000000010800].zip",
        "Game [0100000000010800] [0100000000010000].zip",
        // Multi-byte characters before the ID
        "Pokémon é [0100000000010000].zip",
    ] {
        assert_eq!(inspect(name, &["game.nsp"]).title_id, "0100000000010000", "{}", name);
    }

    // With two base IDs, the zip name has priority over its entries
    let info = inspect("Game [010093801237C000].zip", &[BASE]);
    assert_eq!(info.title_id, "010093801237C000");
}

#[test]
fn test_other_identifiers_are_kept_only_as_a_last_resort() {
    let other = "05AbCdEf12345678.bin";
    assert_eq!(inspect("game.zip", &[other]).title_id, "05ABCDEF12345678");
    assert_eq!(inspect("game.zip", &[other, UPDATE]).title_id, "0100000000010000");

    // Longer hexadecimal names, such as NCA hashes, are not TitleIDs
    let hash = inspect("game.zip", &["01000000000108000100000000010800.nca"]).title_id;
    assert_ne!(hash, "0100000000010000");
}

#[test]
fn test_base_title_id_mapping() {
    for (id, base) in [
        ("01007EF00011E000", Some("01007EF00011E000")),
        ("01007EF00011E800", Some("01007EF00011E000")),
        // DLC IDs start at base + 0x1000
        ("01007EF00011F001", Some("01007EF00011E000")),
        ("01007ef00011f0ff", Some("01007EF00011E000")),
        ("05ABCDEF12345000", None),
        ("0100ZZ", None),
    ] {
        assert_eq!(SwitchAdapter::base_title_id(id).as_deref(), base, "{}", id);
    }
}
