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
    /// Whether builds are kept apart from the data of the server. Only for administrators.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub builds_isolated: Option<bool>,
    /// Whether the build worker is connected, if there is one. Only for administrators.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worker_online: Option<bool>,
    /// Platforms that a full build produces.
    pub target_os: TargetOsFlags,
    pub storage: StorageStats,
}

impl ServerStatus {
    /// Without what helps to attack the server.
    pub fn redact_for_user(mut self) -> Self {
        self.builds_isolated = None;
        self.worker_online = None;
        self
    }
}
