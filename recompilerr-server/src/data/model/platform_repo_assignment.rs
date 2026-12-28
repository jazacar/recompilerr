use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::build_strategy::BuildStrategy;
use super::game_repo_info::GameRepoInfo;
use super::platform_repo_status::PlatformRepoStatus;
use super::target_os::TargetOs;
use super::upstream_project_metadata::UpstreamProjectMetadata;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PlatformRepoAssignment {
    pub target_os: TargetOs,
    pub status: PlatformRepoStatus,
    pub repo: Option<GameRepoInfo>,
    pub strategy: Option<BuildStrategy>,
    pub selection_reason: Option<String>,
    pub compatibility_note: Option<String>,
    #[serde(default)]
    pub improvements: Vec<String>,
    #[serde(default)]
    pub upstream: Option<UpstreamProjectMetadata>,
    /// A build refused the project of this platform and there was no other one. The next build that a
    /// user asks for searches for one first, once.
    #[serde(default)]
    pub search_pending: bool,
}

impl PlatformRepoAssignment {
    pub fn without_project(target_os: TargetOs) -> Self {
        Self {
            target_os,
            status: PlatformRepoStatus::NoProjectFound,
            repo: None,
            strategy: None,
            selection_reason: None,
            compatibility_note: None,
            improvements: Vec::new(),
            upstream: None,
            search_pending: false,
        }
    }
}
