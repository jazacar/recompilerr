use std::path::Path;

use crate::data::model::coded_error::CodedError;
use crate::data::model::console_id::ConsoleId;
use crate::data::model::firmware_keys_check::FirmwareKeysCheck;
use crate::engine::console::dump_match::DumpMatch;
use crate::util::zip_crypto::{inspect_zip_archive, ZipInspectSummary};

#[derive(Debug, Clone)]
pub struct RomInspection {
    pub title_id: String,
    pub inferred_title: Option<String>,
    pub entry_count: usize,
    pub total_uncompressed_bytes: u64,
    pub detected_files: Vec<String>,
    /// With the password that it was inspected with
    pub encrypted: bool,
    pub summary: String,
}

pub trait ConsoleAdapter: Send + Sync {
    fn id(&self) -> ConsoleId;
    fn name(&self) -> &'static str;
    fn short_name(&self) -> &'static str;
    fn enabled(&self) -> bool;
    fn future(&self) -> bool;
    /// Whether a dump is for this console, from its title ID and the names of its files.
    fn match_dump(&self, _title_id: &str, _file_names: &[&str]) -> DumpMatch {
        DumpMatch::None
    }
    /// The title ID that a game gets if its dump has none. It is made up from the name of its file.
    fn made_up_title_id(&self, _file_name: &str) -> Option<String> {
        None
    }
    fn default_aux_status(&self) -> &'static str;
    fn default_aux_summary(&self) -> &'static str;
    fn inspect_rom_archive(
        &self,
        zip_path: &Path,
        original_file_name: &str,
    ) -> Result<RomInspection, CodedError> {
        self.inspect_rom_archive_with_password(zip_path, original_file_name, None)
    }
    fn inspect_rom_archive_with_password(
        &self,
        zip_path: &Path,
        original_file_name: &str,
        password: Option<&str>,
    ) -> Result<RomInspection, CodedError> {
        self.describe_rom_archive(&inspect_zip_archive(zip_path, password)?, original_file_name)
    }
    /// What a `.zip` is, from its list of files. It does not need the file itself, which can be in
    /// another server.
    fn describe_rom_archive(
        &self,
        zip: &ZipInspectSummary,
        original_file_name: &str,
    ) -> Result<RomInspection, CodedError>;
    /// Whether a file in a firmware archive is a system file of this console, by its path there.
    fn is_firmware_file(&self, _name: &str) -> bool {
        false
    }
    /// The name of the key in a line of a `.keys` file that no tool can use. Builds get the keys without
    /// it. `None` for a line that is right or that the server does not know.
    fn unusable_key_name(&self, _line: &str) -> Option<String> {
        None
    }
    /// Whether the keys in a folder open a firmware archive. It is unknown for a format that the server
    /// does not know.
    fn check_firmware_keys(&self, _firmware: &Path, _keys_dir: &Path) -> FirmwareKeysCheck {
        FirmwareKeysCheck::default()
    }
    fn validate_aux_key_file(&self, file_name: &str, bytes: &[u8]) -> Result<String, CodedError>;
}
