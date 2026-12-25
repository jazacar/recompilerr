use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ApiToken {
    pub id: String,
    pub user_id: String,
    #[serde(default)]
    pub owner_username: Option<String>,
    pub name: String,
    pub token_prefix: String,
    #[serde(skip_serializing, default)]
    #[schema(ignore)]
    pub token_hash: String,
    pub created_at: String,
    pub last_used_at: Option<String>,
    pub expires_at: Option<String>,
    #[serde(skip_serializing, default)]
    #[schema(ignore)]
    pub revoked_at: Option<String>,
}
