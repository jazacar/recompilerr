//! Which lines of a `.keys` file of a Switch no tool can use. The names and lengths are the ones that
//! hactool reads (`extkeys.c` and `settings.h` in <https://github.com/SciresM/hactool>), which stops at
//! the first value with another length, also if nothing needs that key.

use std::ops::RangeInclusive;

use crate::engine::console::key_line::KeyLine;

/// 16 bytes
const KEYS_OF_32_DIGITS: [&str; 22] = [
    "aes_kek_generation_source",
    "aes_key_generation_source",
    "header_kek_source",
    "key_area_key_application_source",
    "key_area_key_ocean_source",
    "key_area_key_system_source",
    "keyblob_mac_key_source",
    "mariko_bek",
    "mariko_kek",
    "master_key_source",
    "package1_kek",
    "package1_mac_kek",
    "package2_key_source",
    "per_console_key_source",
    "save_mac_kek_source",
    "save_mac_key_source",
    "sd_card_kek_source",
    "secure_boot_key",
    "titlekek_source",
    "tsec_key",
    "tsec_root_kek",
    "xci_header_key",
];
const OTHER_KEYS: [(&str, usize); 5] = [
    ("header_key", 64),
    ("header_key_source", 64),
    ("sd_card_nca_key_source", 64),
    ("sd_card_save_key_source", 64),
    ("beta_nca0_exponent", 512),
];
/// Keys with a revision of two hexadecimal digits after the name: the digits of the value, and the
/// revisions that hactool reads. It ignores the others, so they stop nothing.
const KEYS_BY_REVISION: [(&str, usize, RangeInclusive<u8>); 19] = [
    ("encrypted_keyblob_", 352, 0x00..=0x05),
    ("key_area_key_application_", 32, 0x00..=0x1f),
    ("key_area_key_ocean_", 32, 0x00..=0x1f),
    ("key_area_key_system_", 32, 0x00..=0x1f),
    ("keyblob_", 288, 0x00..=0x05),
    ("keyblob_key_", 32, 0x00..=0x05),
    ("keyblob_key_source_", 32, 0x00..=0x05),
    ("keyblob_mac_key_", 32, 0x00..=0x05),
    ("mariko_aes_class_key_", 32, 0x00..=0x0b),
    ("mariko_master_kek_source_", 32, 0x00..=0x1f),
    ("master_kek_", 32, 0x00..=0x1f),
    ("master_kek_source_", 32, 0x06..=0x1f),
    ("master_key_", 32, 0x00..=0x1f),
    ("package1_key_", 32, 0x00..=0x1f),
    ("package1_mac_key_", 32, 0x06..=0x1f),
    ("package2_key_", 32, 0x00..=0x1f),
    ("titlekek_", 32, 0x00..=0x1f),
    ("tsec_auth_signature_", 32, 0x00..=0x19),
    ("tsec_root_key_", 32, 0x00..=0x19),
];
/// A title key has the ID of its rights as name, which says the game
const TITLE_KEY_NAME: &str = "a title key";

/// Comments, names that are not known, and everything that is not clear stay as they are.
pub fn check_key_line(line: &str) -> KeyLine {
    let Some((name, value)) = line.split_once(['=', ',']) else {
        return KeyLine::Keep;
    };
    let value_start = line.len() - value.len();
    let name = name.trim().to_ascii_lowercase();
    // With another kind of line ending, this could be more than one line
    let value = value.trim_end();
    if value.contains('\r') {
        return KeyLine::Keep;
    }
    let is_title_key = is_hex(&name, 32);
    let Some(digits) = (if is_title_key { Some(32) } else { digits_of(&name) }) else {
        return KeyLine::Keep;
    };
    if is_hex(value.trim(), digits) {
        return KeyLine::Keep;
    }
    // hactool takes a comment after the value as a part of it, but the key is good
    let without_comment = without_comment(value);
    if is_hex(without_comment.trim(), digits) {
        return KeyLine::CutAt(value_start + without_comment.len());
    }
    KeyLine::LeaveOut(if is_title_key { TITLE_KEY_NAME.to_string() } else { name })
}

/// A value without the comment that some files have after it. The check of the firmware uses it too, so
/// that it sees the same keys as a build.
pub fn without_comment(value: &str) -> &str {
    value.split([';', '#']).next().unwrap_or_default().trim_end()
}

/// How many digits the value of a known key has.
fn digits_of(name: &str) -> Option<usize> {
    if KEYS_OF_32_DIGITS.contains(&name) {
        return Some(32);
    }
    if let Some((_, digits)) = OTHER_KEYS.iter().find(|(known, _)| *known == name) {
        return Some(*digits);
    }
    KEYS_BY_REVISION.iter().find_map(|(kind, digits, revisions)| {
        let revision = name.strip_prefix(kind).filter(|revision| is_hex(revision, 2))?;
        revisions.contains(&u8::from_str_radix(revision, 16).ok()?).then_some(*digits)
    })
}

fn is_hex(text: &str, digits: usize) -> bool {
    text.len() == digits && text.bytes().all(|b| b.is_ascii_hexdigit())
}
