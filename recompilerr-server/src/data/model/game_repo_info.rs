use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct GameRepoInfo {
    pub name: String,
    pub url: String,
    pub commit_hash: String,
    pub version: String,
    pub last_check_at: Option<String>,
    pub next_check_at: Option<String>,
}
