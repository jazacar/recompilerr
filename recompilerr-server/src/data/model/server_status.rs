use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::cloud_provider_id::CloudProviderId;
use super::storage_backend_mode::StorageBackendMode;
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
    /// Active storage mode. The server only shows the games stored in it.
    #[serde(default)]
    pub storage_backend: StorageBackendMode,
    /// Provider that stores the games, or null in local mode.
    #[serde(default)]
    pub active_cloud_provider: Option<CloudProviderId>,
    /// Whether the selected cloud provider is connected, also in local mode.
    #[serde(default)]
    pub cloud_connected: bool,
}

impl ServerStatus {
    /// Regular users do not need to know the folders of the server.
    pub fn redact_for_user(mut self) -> Self {
        self.storage.data_dir = String::new();
        self.storage.roms_dir = String::new();
        self.storage.builds_dir = String::new();
        self.storage.work_dir = String::new();
        self
    }
}
