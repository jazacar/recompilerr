use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::console_id::ConsoleId;
use super::firmware_summary::FirmwareSummary;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ConsoleInfo {
    pub id: ConsoleId,
    pub name: String,
    pub short_name: String,
    pub enabled: bool,
    pub future: bool,
    pub aux_status: String,
    pub aux_file_summary: String,
    /// `configured`, `missing`, or `pending` if the console is not supported yet
    pub firmware_status: String,
    /// Only if it is configured
    pub firmware_summary: Option<FirmwareSummary>,
    pub game_count: usize,
}
