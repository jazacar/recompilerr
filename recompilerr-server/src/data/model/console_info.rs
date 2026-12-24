use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::console_id::ConsoleId;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ConsoleInfo {
    pub id: ConsoleId,
    pub name: String,
    pub short_name: String,
    pub enabled: bool,
    pub future: bool,
    pub aux_status: String,
    pub aux_file_summary: String,
    pub game_count: usize,
}
