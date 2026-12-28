use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::cloud_package::CloudPackage;
use super::target_os::TargetOs;

/// A build that is finished, and whose package is on the disk of the server until it is in the cloud.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PendingUpload {
    /// Also the ID of the build, once it is stored
    pub id: String,
    pub target_os: TargetOs,
    pub version: String,
    pub commit_hash: String,
    pub file_name: String,
    /// Disk space of the server that it takes meanwhile. Other builds can have to wait for it
    pub size_bytes: u64,
    /// Times that the upload failed. With 0 it is the first one, which can be running now
    pub attempts: u32,
    /// In the past while it is being uploaded, or if its storage is not connected
    pub next_attempt_at: String,
    /// Only for administrators
    pub last_error: Option<String>,
}

impl From<CloudPackage> for PendingUpload {
    fn from(package: CloudPackage) -> Self {
        let build = package.build;
        Self {
            id: build.id,
            target_os: build.target_os,
            version: build.version,
            commit_hash: build.commit_hash,
            file_name: build.file_name,
            size_bytes: build.size_bytes,
            attempts: package.attempts,
            next_attempt_at: package.next_attempt_at.to_rfc3339(),
            last_error: package.last_error,
        }
    }
}
