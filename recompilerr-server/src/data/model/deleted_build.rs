use serde::{Deserialize, Serialize};

use super::target_os::TargetOs;

/// The version of a build that an administrator deleted when it was the newest one of its project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeletedBuild {
    pub target_os: TargetOs,
    pub repo_url: String,
    pub commit_hash: String,
}
