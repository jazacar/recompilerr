//! Whether the saved keys of a Switch open its saved firmware, from the headers of its system files.

use std::path::Path;

use crate::data::model::firmware_keys_check::FirmwareKeysCheck;
use crate::data::model::firmware_keys_status::FirmwareKeysStatus;
use crate::engine::console::firmware_archive::read_file_starts;
use crate::engine::console::switch_keys::{master_key_name, SwitchKeys};
use crate::util::nca_header::{NcaHeader, NCA_START_BYTES};

/// Compares the newest key that the firmware needs. The older ones prove nothing: a firmware also has
/// files that every console opens.
pub fn check_switch_firmware_keys(firmware: &Path, keys_dir: &Path) -> FirmwareKeysCheck {
    let keys = SwitchKeys::read(keys_dir);
    let unknown = FirmwareKeysCheck::default();
    let (Some(header_key), Some(newest)) = (keys.header_key(), keys.newest_revision()) else {
        return unknown;
    };
    let mut all_read = true;
    let mut needed: Option<u8> = None;
    let mut opened = true;
    read_file_starts::<NCA_START_BYTES>(firmware, is_nca_start, |start| {
        let Some(header) = start.and_then(|start| NcaHeader::read(start, &header_key)) else {
            all_read = false;
            return;
        };
        if needed.is_none_or(|needed| header.key_revision > needed) {
            (needed, opened) = (Some(header.key_revision), true);
        }
        if needed == Some(header.key_revision) {
            opened &= keys.open(header);
        }
    });
    match needed {
        Some(needed) if !opened => FirmwareKeysCheck {
            status: FirmwareKeysStatus::Mismatch,
            needed_key: Some(master_key_name(needed)),
            newest_key: Some(master_key_name(newest)),
        },
        // A file that was not read could need a newer key
        Some(_) if all_read => FirmwareKeysCheck { status: FirmwareKeysStatus::Match, ..unknown },
        _ => unknown,
    }
}

/// Whether a file in the archive has the start of an NCA: the file itself, or the first part in a
/// folder with its name.
fn is_nca_start(name: &str) -> bool {
    let is_nca = |part: &str| part.to_ascii_lowercase().ends_with(".nca");
    let (folder, file) = name.rsplit_once('/').unwrap_or(("", name));
    // macOS adds a `._` file for each one
    !file.starts_with("._") && (is_nca(file) || (file == "00" && is_nca(folder)))
}
