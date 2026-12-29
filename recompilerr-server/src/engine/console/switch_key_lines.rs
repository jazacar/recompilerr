//! Which lines of a `.keys` file of a Switch no tool can use. The names and lengths are the ones that
//! hactool reads (`extkeys.c` and `settings.h` in <https://github.com/SciresM/hactool>), which stops at
//! the first value with another length, also if nothing needs that key.

use crate::engine::console::key_line::KeyLine;

/// 16 bytes. The names that end in `_` have a revision of two hexadecimal digits after it.
const KEYS_OF_32_DIGITS: [&str; 39] = [
    "aes_kek_generation_source",
    "aes_key_generation_source",
    "header_kek_source",
    "key_area_key_application_",
    "key_area_key_application_source",
    "key_area_key_ocean_",
    "key_area_key_ocean_source",
    "key_area_key_system_",
    "key_area_key_system_source",
    "keyblob_key_",
    "keyblob_key_source_",
    "keyblob_mac_key_",
    "keyblob_mac_key_source",
    "mariko_aes_class_key_",
    "mariko_bek",
    "mariko_kek",
    "mariko_master_kek_source_",
    "master_kek_",
    "master_kek_source_",
    "master_key_",
    "master_key_source",
    "package1_kek",
    "package1_key_",
    "package1_mac_kek",
    "package1_mac_key_",
    "package2_key_",
    "package2_key_source",
    "per_console_key_source",
    "save_mac_kek_source",
    "save_mac_key_source",
    "sd_card_kek_source",
    "secure_boot_key",
    "titlekek_",
    "titlekek_source",
    "tsec_auth_signature_",
    "tsec_key",
    "tsec_root_kek",
    "tsec_root_key_",
    "xci_header_key",
];
const OTHER_KEYS: [(&str, usize); 7] = [
    ("header_key", 64),
    ("header_key_source", 64),
    ("sd_card_nca_key_source", 64),
    ("sd_card_save_key_source", 64),
    ("keyblob_", 288),
    ("encrypted_keyblob_", 352),
    ("beta_nca0_exponent", 512),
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
    // Without its revision, if it has one
    let kind = match name.rsplit_once('_') {
        Some((kind, revision)) if is_hex(revision, 2) => &name[..=kind.len()],
        _ => name,
    };
    if KEYS_OF_32_DIGITS.contains(&kind) {
        return Some(32);
    }
    OTHER_KEYS.iter().find(|(name, _)| *name == kind).map(|(_, digits)| *digits)
}

fn is_hex(text: &str, digits: usize) -> bool {
    text.len() == digits && text.bytes().all(|b| b.is_ascii_hexdigit())
}
