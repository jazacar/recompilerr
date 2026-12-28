use std::path::Path;

use crate::data::model::coded_error::CodedError;
use crate::data::model::console_id::ConsoleId;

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
    /// True if a dump can only be for this console, from its title ID and the names of its files.
    /// False when it could also be for another one.
    fn recognizes_dump(&self, _title_id: &str, _file_names: &[&str]) -> bool {
        false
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
    ) -> Result<RomInspection, CodedError>;
    fn validate_aux_key_file(&self, file_name: &str, bytes: &[u8]) -> Result<String, CodedError>;
}
