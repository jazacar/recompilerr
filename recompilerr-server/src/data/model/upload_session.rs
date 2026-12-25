use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::console_id::ConsoleId;
use crate::engine::storage::storage_scope::StorageScope;

/// An upload without new data for this long does not block a change of storage mode: its client may
/// be gone, and nothing else removes it.
pub const UPLOAD_IDLE_LIMIT: Duration = Duration::from_secs(10 * 60);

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
    /// Where the ROM will be stored: the active scope when the upload was accepted.
    #[serde(skip)]
    pub storage_scope: StorageScope,
    /// When the last data arrived.
    #[serde(skip, default = "Instant::now")]
    pub last_activity: Instant,
}

impl UploadSession {
    pub fn is_in_progress(&self) -> bool {
        self.last_activity.elapsed() < UPLOAD_IDLE_LIMIT
    }
}
