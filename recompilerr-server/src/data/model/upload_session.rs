use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::console_id::ConsoleId;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UploadSession {
    pub id: String,
    pub file_name: String,
    pub game_name: Option<String>,
    pub console_id: ConsoleId,
    pub uploaded_bytes: u64,
    pub total_bytes: u64,
    pub chunk_size: u64,
    pub auto_recompile: bool,
    #[serde(skip_serializing, default)]
    #[schema(ignore)]
    pub temp_path: String,
    pub created_at: String,
}
