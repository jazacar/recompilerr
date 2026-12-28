//! Console of an archive from its names. All the TitleIDs are made up.

use recompilerr_server::data::model::console_detection::ConsoleDetection;
use recompilerr_server::data::model::console_id::ConsoleId::{self, N64, Switch, Switch2, Xbox360};
use recompilerr_server::data::model::detection_confidence::DetectionConfidence::{
    self, Likely, None as Unknown, Strong,
};
use recompilerr_server::engine::console::console_detector::detect_console;

fn detect(file_name: &str, entries: &[&str]) -> ConsoleDetection {
    detect_console(file_name, entries.iter().copied())
}

#[track_caller]
fn assert_detected(
    file_name: &str,
    entries: &[&str],
    expected: (Option<ConsoleId>, DetectionConfidence),
) {
    let found = detect(file_name, entries);
    assert_eq!((found.console_id, found.confidence), expected, "{file_name} {entries:?}: {found:?}");
}

#[test]
fn a_switch_2_title_id_alone_is_strong() {
    let expected = (Some(Switch2), Strong);
    assert_detected("Game [04000000DEAD0000].zip", &[], expected);
    assert_detected("dump.zip", &["04000000dead0000.nup"], expected);
    assert_detected("dump.zip", &["Game/updates/04000000DEAD0800/romfs/a.bin"], expected);
    // Even if the format is one of Switch 1
    assert_detected("dump.zip", &["Game [04000000DEAD0000].nsp"], expected);
}

#[test]
fn a_switch_1_title_id_is_likely_because_a_switch_2_edition_has_it_too() {
    let found = detect("Game [01000000DEAD0000].zip", &["game.xci", "Game [01000000DEAD0800].nsp"]);
    assert_eq!((found.console_id, found.confidence), (Some(Switch), Likely));
    assert_eq!(found.alternatives, [Switch2]);

    let edition = "Game - Nintendo Switch 2 Edition [01000000DEAD0000].zip";
    assert_detected(edition, &["game.nsp"], (Some(Switch2), Likely));
}

#[test]
fn a_nup_does_not_prove_switch_2() {
    assert_detected("dump.zip", &["game.nup"], (Some(Switch2), Likely));
    assert_detected("game.nup.zip", &[], (Some(Switch2), Likely));
    let with_id = detect("dump.zip", &["Game [01000000DEAD0000].nup"]);
    assert_eq!((with_id.console_id, with_id.confidence), (None, Unknown));
    assert_eq!(with_id.alternatives, [Switch, Switch2]);
}

#[test]
fn the_ids_of_both_consoles_need_a_choice_unless_one_is_the_program_of_an_edition() {
    let update = ["01000000DEAD0000.nsp", "04000000DEAD0800.nsp"];
    assert_detected("dump.zip", &update, (None, Unknown));

    let edition = ["base/04000000DEAD0001/exefs/main", "dlc/01000000DEAD1001/0/romfs/a.bin"];
    assert_detected("dump.zip", &edition, (Some(Switch2), Likely));

    let two_games = ["01000000DEAD0000.nsp", "04000000BEEF0001.nup"];
    assert_detected("dump.zip", &two_games, (None, Unknown));
}

#[test]
fn hints_without_a_title_id_are_likely() {
    for name in ["Game (Switch 2).zip", "Game_switch2.zip", "Game-SW2.zip", "Game [NS2].ZIP"] {
        assert_detected(name, &["game.nsp"], (Some(Switch2), Likely));
    }
    for entry in ["game.nsp2", "game.xci2", "game.nx2", "04010000DEAD0000.bin"] {
        assert_detected("dump.zip", &[entry], (Some(Switch2), Likely));
    }
    for entry in ["game.nsp", "a/game.NSZ", "game.xci", "game.xcz", "01010000DEAD0000.bin"] {
        assert_detected("dump.zip", &[entry], (Some(Switch), Likely));
    }
}

#[test]
fn similar_names_are_not_hints() {
    for name in ["Game Switch 2.0.zip", "Game Switch 24.zip", "Kswitch 2.zip", "Answ2.zip", ".zip", ""] {
        assert_detected(name, &["readme.txt"], (None, Unknown));
    }
    // A hash and a longer number are not TitleIDs
    let entries = ["04000000DEAD00000.bin", "04000000dead000004000000dead0000.nca"];
    assert_detected("dump.zip", &entries, (None, Unknown));
}

#[test]
fn the_files_of_the_game_itself_do_not_count() {
    let entries = [
        "01000000DEAD0000/exefs/main",
        "01000000DEAD0000/romfs/classics/one.gba",
        "01000000DEAD0000/RomFS/04000000BEEF0000.bin",
        "01000000DEAD0000/a/b/c/switch2/two.nds",
    ];
    assert_detected("dump.zip", &entries, (Some(Switch), Likely));
    assert_detected("dump.zip", &["romfs/one.gba", "a/b/c/d/two.nds"], (None, Unknown));
}

#[test]
fn formats_of_other_consoles() {
    assert_detected("dump.zip", &["game.z64"], (Some(N64), Strong));
    assert_detected("dump.zip", &["Game/default.xex"], (Some(Xbox360), Strong));
    for format in ["3ds", "cia", "nds", "gba", "rvz", "wbfs"] {
        let entry = format!("Game/game.{}", format.to_uppercase());
        let found = detect("dump.zip", &[&entry]);
        assert_eq!((found.console_id, found.confidence), (None, Unknown));
        assert_eq!(found.unsupported_format.as_deref(), Some(format));
    }
    let with_switch = detect("dump.zip", &["extra.gba", "Game [01000000DEAD0000].nsp"]);
    assert_eq!(with_switch.console_id, Some(Switch));
    assert_eq!(with_switch.unsupported_format, None);
    // A folder has no format
    assert_eq!(detect("dump.zip", &["game.3ds/"]).unsupported_format, None);
}

#[test]
fn only_a_strong_detection_or_an_unsupported_format_contradicts_a_choice() {
    let switch2 = detect("dump.zip", &["04000000DEAD0000.nup"]);
    assert!(switch2.contradicts(Switch));
    assert!(!switch2.contradicts(Switch2));
    let switch = detect("dump.zip", &["01000000DEAD0000.nsp"]);
    assert!(!switch.contradicts(Switch2));
    assert!(!detect("dump.zip", &[]).contradicts(Switch));
    assert!(detect("dump.zip", &["game.3ds"]).contradicts(Switch));
}

#[test]
fn signals_are_not_repeated_and_have_a_limit() {
    let repeated = detect("dump.zip", &["04000000DEAD0000/a.bin", "04000000dead0000/b.bin"]);
    assert_eq!(repeated.signals.len(), 1);
    assert_eq!(
        serde_json::to_value(&repeated).unwrap(),
        serde_json::json!({
            "console_id": "switch2",
            "confidence": "strong",
            "signals": [{ "kind": "title_id", "value": "04000000DEAD0000" }],
            "alternatives": [],
            "unsupported_format": null,
            "has_game": true,
        })
    );
    let names: Vec<String> = (0..50).map(|n| format!("0400{n:08X}0000.nup")).collect();
    let many = detect_console("dump.zip", names.iter().map(String::as_str));
    assert_eq!(many.signals.len(), 8);
}

#[test]
fn only_an_archive_of_other_files_has_no_game() {
    for entries in [
        &["notes.txt"][..],
        &["Game [01000000DEAD0000]/", "Game [01000000DEAD0000]/Readme.TXT", "cover.jpg"],
        &["__MACOSX/._game.nsp", "Folder/.DS_Store", "Thumbs.db"],
        &["Folder/"],
    ] {
        assert!(!detect("Game [01000000DEAD0000].zip", entries).has_game, "{entries:?}");
    }
    for entries in [
        &[][..],
        &["readme.txt", "game.nsp"],
        &["game"],
        &["dump.001"],
        &["Game v1.0"],
        &["game.7z"],
        &["game.3ds"],
        &["a/b/c/d/e/data.bin"],
        &["Game/RomFS/info.txt"],
        &["exefs/notes.txt"],
        &["a\\romfs\\text.txt"],
    ] {
        assert!(detect("dump.zip", entries).has_game, "{entries:?}");
    }
}

#[test]
fn odd_names_do_not_panic() {
    for name in ["é.zip", "日本語", "añ.ip", "switch", "switch ", "ǅswitch 2é", "/", "\\\\", "..", "a."] {
        detect(name, &[name]);
    }
}
