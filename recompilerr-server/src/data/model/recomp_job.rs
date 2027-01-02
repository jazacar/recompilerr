use super::gpu_vendor::GpuVendor;
use super::target_os::TargetOs;

/// A build job that is waiting or running, as stored to survive a restart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecompJob {
    pub game_id: String,
    /// Runs during quiet hours too.
    pub force: bool,
    /// Platforms to build, or `None` for every enabled one.
    pub targets: Option<Vec<TargetOs>>,
    /// Optional target GPU vendor requested for the build.
    pub gpu_vendor: Option<GpuVendor>,
    /// Times it was started. It is deleted when it ends, so after a restart these are interruptions.
    pub starts: u32,
    /// User who requested the build (`None` for scheduled/system jobs using the global AI config).
    pub requested_by_user_id: Option<String>,
}

/// The platforms that satisfy both requests. `None` is every enabled platform.
pub fn merge_targets(
    a: Option<Vec<TargetOs>>,
    b: Option<Vec<TargetOs>>,
) -> Option<Vec<TargetOs>> {
    let (mut merged, more) = (a?, b?);
    for target in more {
        if !merged.contains(&target) {
            merged.push(target);
        }
    }
    Some(merged)
}
