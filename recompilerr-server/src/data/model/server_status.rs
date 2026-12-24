use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::storage_stats::StorageStats;
use super::target_os_flags::TargetOsFlags;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ServerStatus {
    pub version: String,
    pub mode: String,
    pub cpu_assigned: u32,
    pub cpu_total: u32,
    pub concurrency: u32,
    pub queue_count: usize,
    pub active_jobs: usize,
    pub quiet_active: bool,
    pub quiet_resume_time: Option<String>,
    pub runner_mode: String,
    /// Platforms that a full build produces.
    pub target_os: TargetOsFlags,
    pub storage: StorageStats,
}
