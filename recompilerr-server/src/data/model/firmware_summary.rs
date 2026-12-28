use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// The firmware archive that is saved for a console.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct FirmwareSummary {
    /// System files of the console in the archive
    pub file_count: usize,
    /// Size of the archive
    pub size_bytes: u64,
    pub uploaded_at: String,
}
