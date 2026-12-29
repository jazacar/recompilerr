//! Whether the saved keys of a Switch open its saved firmware, from the headers of its system files.

use std::path::Path;

use crate::data::model::firmware_keys_check::FirmwareKeysCheck;
use crate::data::model::firmware_keys_status::FirmwareKeysStatus;
use crate::engine::console::firmware_archive::read_file_starts;
use crate::engine::console::switch_keys::{master_key_name, SwitchKeys};
use crate::util::nca_header::{NcaHeader, NCA_START_BYTES};

/// They match only if there is a key for every header. It does not check that the values are right.
pub fn check_switch_firmware_keys(firmware: &Path, keys_dir: &Path) -> FirmwareKeysCheck {
    let keys = SwitchKeys::read(keys_dir);
    let unknown = FirmwareKeysCheck::default();
    let Some(header_key) = keys.header_key().filter(|_| keys.has_revisions()) else {
        return unknown;
    };
    let mut all_read = true;
    let mut any_read = false;
    let mut newest_missing: Option<u8> = None;
    read_file_starts::<NCA_START_BYTES>(firmware, is_nca_start, |start| {
        let Some(header) = start.and_then(|start| NcaHeader::read(start, &header_key)) else {
            all_read = false;
            return;
        };
        any_read = true;
        if !keys.open(header) {
            newest_missing = newest_missing.max(Some(header.key_revision));
        }
    });
    match newest_missing {
        Some(missing) => FirmwareKeysCheck {
            status: FirmwareKeysStatus::Mismatch,
            needed_key: Some(master_key_name(missing)),
            // A newer one would not explain what is missing
            newest_key: keys.newest_master_key().filter(|key| *key < missing).map(master_key_name),
        },
        // A file that was not read could need another key
        None if any_read && all_read => {
            FirmwareKeysCheck { status: FirmwareKeysStatus::Match, ..unknown }
        }
        None => unknown,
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
