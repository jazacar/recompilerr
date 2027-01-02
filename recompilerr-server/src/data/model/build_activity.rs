use chrono::Utc;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::gpu_vendor::GpuVendor;
use super::target_os::TargetOs;

/// Shows that a running build is alive. Clients compute the elapsed times from these timestamps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct BuildActivity {
    pub started_at: String,
    /// When the build printed its last line
    pub last_activity_at: String,
    /// The current step does not say how far it is: `progress` is only the last known value
    pub indeterminate: bool,
    /// Platform currently being compiled
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_os: Option<TargetOs>,
    /// Target GPU vendor for the platform currently being compiled
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_vendor: Option<GpuVendor>,
    /// 1-based position of the current platform in the job
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_index: Option<u32>,
    /// Total number of platforms requested in the job
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_total: Option<u32>,
}

impl BuildActivity {
    pub fn starting_now() -> Self {
        let now = Utc::now().to_rfc3339();
        Self {
            started_at: now.clone(),
            last_activity_at: now,
            indeterminate: false,
            target_os: None,
            gpu_vendor: None,
            target_index: None,
            target_total: None,
        }
    }

    pub fn set_target(
        &mut self,
        target_os: TargetOs,
        gpu_vendor: Option<GpuVendor>,
        index: usize,
        total: usize,
    ) {
        self.target_os = Some(target_os);
        self.gpu_vendor = gpu_vendor;
        self.target_index = Some(index as u32);
        self.target_total = Some(total as u32);
    }
}
