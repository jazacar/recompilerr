use chrono::{DateTime, Utc};
use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

use super::build_artifact::BuildArtifact;
use super::cloud_export_result::CloudExportResult;
use super::cloud_import_status::CloudImportStatus;
use super::cloud_import_step::CloudImportStep;
use super::coded_error::CodedError;

/// An export of a build to the WebDAV storage. It goes on without the request that started it. Only in
/// memory: after a restart of the server it is not in the list, and one without an end left no file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct CloudExport {
    pub id: String,
    /// The `storage-id` of the WebDAV storage
    #[serde(skip)]
    pub storage_id: Uuid,
    pub game_id: String,
    pub artifact_id: String,
    pub file_name: String,
    /// Of the build. The exported file can have another size if it gets the ZIP password
    pub size_bytes: u64,
    pub status: CloudImportStatus,
    /// The last one that it reached. A `completed` export that ended in `copying` was not downloaded
    pub step: CloudImportStep,
    /// Of a `completed` export, as the answer of a request that waits for it
    pub result: Option<CloudExportResult>,
    /// Of a `failed` export, as the body of any other error
    pub error: Option<CodedError>,
    /// Whether new files had the ZIP password when it started
    #[serde(skip)]
    pub encrypts_files: bool,
    /// The users who asked for it. Only they and the administrators see it
    #[serde(skip)]
    pub user_ids: Vec<String>,
    /// Whether a client got the result as the answer of its request, or will look for it in the list
    #[serde(skip)]
    pub is_delivered: bool,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

impl CloudExport {
    pub fn new(storage_id: Uuid, build: &BuildArtifact, encrypts_files: bool, user_id: String) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            storage_id,
            game_id: build.game_id.clone(),
            artifact_id: build.id.clone(),
            file_name: build.file_name.clone(),
            size_bytes: build.size_bytes,
            status: CloudImportStatus::Running,
            step: CloudImportStep::Inspecting,
            result: None,
            error: None,
            encrypts_files,
            user_ids: vec![user_id],
            is_delivered: false,
            started_at: Utc::now(),
            finished_at: None,
        }
    }

    pub fn is_running(&self) -> bool {
        self.status == CloudImportStatus::Running
    }

    /// Whether both put the same file in the same storage, with the same encryption.
    pub fn is_same_file(&self, other: &Self) -> bool {
        self.storage_id == other.storage_id
            && self.artifact_id == other.artifact_id
            && self.encrypts_files == other.encrypts_files
    }
}
