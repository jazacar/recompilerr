use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::gpu_vendor::GpuVendor;
use super::target_os::TargetOs;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BuildArtifact {
    pub id: String,
    pub game_id: String,
    pub version: String,
    pub commit_hash: String,
    pub target_os: TargetOs,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_vendor: Option<GpuVendor>,
    pub file_name: String,
    #[serde(skip_serializing, default)]
    #[schema(ignore)]
    pub file_path: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub is_current: bool,
    pub created_at: String,
    /// Whether the file has the ZIP password
    #[serde(default)]
    pub encrypted: bool,
    #[serde(default)]
    pub repo_name: Option<String>,
    #[serde(default)]
    pub repo_url: Option<String>,
}
