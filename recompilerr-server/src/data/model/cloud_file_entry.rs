use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CloudFileEntry {
    pub id: String,
    pub name: String,
    pub is_folder: bool,
    pub size_bytes: u64,
    pub mime_type: String,
    pub modified_at: Option<String>,
}
