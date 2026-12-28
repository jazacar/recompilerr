use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StorageStats {
    /// Total capacity of the filesystem holding `data_dir`.
    pub total_bytes: u64,
    pub roms_bytes: u64,
    pub builds_bytes: u64,
    pub cache_bytes: u64,
    /// Bytes of the build caches of all games, in the work folder and in the one of the build
    /// worker. Saving `build_cache_mode: "minimal"` deletes them. Missing until they are measured
    /// after the server starts, and for regular users.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_cache_bytes: Option<u64>,
    /// Non-Recompilerr usage on the `data_dir` filesystem (OS, Docker images, other host files,
    /// filesystem reserved blocks, and server metadata outside the measured folders).
    #[serde(default)]
    pub other_bytes: u64,
    /// Available space on the `data_dir` filesystem.
    pub free_bytes: u64,
    /// Whether `roms_dir` lives on the same filesystem as `data_dir`.
    #[serde(default = "default_true")]
    pub roms_same_disk: bool,
    /// Whether `builds_dir` lives on the same filesystem as `data_dir`.
    #[serde(default = "default_true")]
    pub builds_same_disk: bool,
    /// Whether `work_dir` lives on the same filesystem as `data_dir`.
    #[serde(default = "default_true")]
    pub work_same_disk: bool,
    /// Bytes used inside `RECOMPILERR_WORKER_DIR`, when a build worker is configured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_bytes: Option<u64>,
    /// Total capacity of the filesystem holding `RECOMPILERR_WORKER_DIR`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_total_bytes: Option<u64>,
    /// Available space on the filesystem holding `RECOMPILERR_WORKER_DIR`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_free_bytes: Option<u64>,
    /// Non-worker usage on the `RECOMPILERR_WORKER_DIR` filesystem when it is a separate disk.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_other_bytes: Option<u64>,
    /// Whether `RECOMPILERR_WORKER_DIR` lives on the same filesystem as `data_dir`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_same_disk: Option<bool>,
    /// Minimum free space kept on the worker disk (`RECOMPILERR_WORKER_MIN_FREE_GB`; 0 disables).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_min_free_bytes: Option<u64>,
    pub data_dir: String,
    pub roms_dir: String,
    pub builds_dir: String,
    pub work_dir: String,
    /// Path to `RECOMPILERR_WORKER_DIR` when configured (omitted for regular users).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_dir: Option<String>,
}
