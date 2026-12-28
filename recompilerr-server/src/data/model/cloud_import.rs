use chrono::{DateTime, Utc};
use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

use super::cloud_import_status::CloudImportStatus;
use super::cloud_import_step::CloudImportStep;
use super::coded_error::CodedError;

/// An import of a game from the WebDAV account. It goes on without the request that started it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct CloudImport {
    pub id: String,
    /// The `storage-id` of the WebDAV storage
    #[serde(skip)]
    pub storage_id: Uuid,
    /// Path of the source file in the account
    pub file_id: String,
    pub file_name: String,
    /// Unknown until the file is inspected
    pub size_bytes: Option<u64>,
    pub status: CloudImportStatus,
    /// The last one that it reached. A `completed` import that ended in `copying` was not downloaded
    pub step: CloudImportStep,
    /// Of a `completed` import. The game can have been deleted later
    pub game_id: Option<String>,
    /// Of a `failed` import, as the body of any other error
    pub error: Option<CodedError>,
    /// An import without a game left a file in the storage, which waits to be deleted. After a restart
    /// or a copy without an answer it can also be one that does not exist: the server could still be
    /// copying it, so this stays for 12 hours
    pub cleanup_pending: bool,
    /// The file of the game, since it starts to exist
    #[serde(skip)]
    pub rom_path: Option<String>,
    /// Whether a client got the game as the answer of its request, or will look for it in the list
    #[serde(skip)]
    pub is_delivered: bool,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

impl CloudImport {
    pub fn new(storage_id: Uuid, file_id: String, file_name: String) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            storage_id,
            file_id,
            file_name,
            size_bytes: None,
            status: CloudImportStatus::Running,
            step: CloudImportStep::Inspecting,
            game_id: None,
            error: None,
            cleanup_pending: false,
            rom_path: None,
            is_delivered: false,
            started_at: Utc::now(),
            finished_at: None,
        }
    }
}
