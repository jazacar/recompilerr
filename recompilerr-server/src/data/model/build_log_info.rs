use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// The complete log of one build job, stored in a file.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BuildLogInfo {
    pub id: String,
    pub started_at: String,
    pub size_bytes: u64,
}
