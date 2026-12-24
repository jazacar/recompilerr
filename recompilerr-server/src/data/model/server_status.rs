use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::storage_stats::StorageStats;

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
    pub storage: StorageStats,
}
