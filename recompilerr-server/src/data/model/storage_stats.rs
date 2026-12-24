use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StorageStats {
    pub total_bytes: u64,
    pub roms_bytes: u64,
    pub builds_bytes: u64,
    pub cache_bytes: u64,
    pub free_bytes: u64,
    pub data_dir: String,
    pub roms_dir: String,
    pub builds_dir: String,
    pub work_dir: String,
}
