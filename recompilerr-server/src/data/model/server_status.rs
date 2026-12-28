use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use super::ai_config_mode::AiConfigMode;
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
    /// Whether builds are kept apart from the data of the server. Only for administrators.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub builds_isolated: Option<bool>,
    /// Whether the build worker is connected, if there is one. Only for administrators.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worker_online: Option<bool>,
    /// Platforms that a full build produces.
    pub target_os: TargetOsFlags,
    pub storage: StorageStats,
    /// Active storage mode. The server only shows the games stored in it.
    #[serde(default)]
    pub storage_backend: StorageBackendMode,
    /// Provider that stores the games, or null in local mode.
    #[serde(default)]
    pub active_cloud_provider: Option<CloudProviderId>,
    /// The WebDAV storage that has the games, or null with any other. When it changes, so do all the
    /// games, although the mode and the provider are the same.
    #[serde(default)]
    #[schema(value_type = Option<String>)]
    pub storage_id: Option<Uuid>,
    /// Whether the selected cloud provider is connected, also in local mode.
    #[serde(default)]
    pub cloud_connected: bool,
    /// Whether AI settings are enforced globally by admins or configured per user.
    #[serde(default)]
    pub ai_config_mode: AiConfigMode,
}

impl ServerStatus {
    /// Regular users do not need to know the folders of the server, nor whether builds are isolated,
    /// which would help to attack it.
    pub fn redact_for_user(mut self) -> Self {
        self.builds_isolated = None;
        self.worker_online = None;
        if self.storage.worker_same_disk == Some(true) {
            if let Some(worker_bytes) = self.storage.worker_bytes {
                self.storage.other_bytes = self.storage.other_bytes.saturating_add(worker_bytes);
            }
        }
        self.storage.data_dir = String::new();
        self.storage.roms_dir = String::new();
        self.storage.builds_dir = String::new();
        self.storage.work_dir = String::new();
        self.storage.worker_dir = None;
        self.storage.build_cache_bytes = None;
        self.storage.worker_bytes = None;
        self.storage.worker_total_bytes = None;
        self.storage.worker_free_bytes = None;
        self.storage.worker_other_bytes = None;
        self.storage.worker_same_disk = None;
        self.storage.worker_min_free_bytes = None;
        self
    }
}
