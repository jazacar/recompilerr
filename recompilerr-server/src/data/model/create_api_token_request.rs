use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CreateApiTokenRequest {
    pub name: String,
    /// Optional RFC 3339 expiration timestamp, or omitted for a non-expiring token.
    #[serde(default)]
    pub expires_at: Option<String>,
    /// Optional lifetime in days (alternative to `expires_at`).
    #[serde(default)]
    pub expires_in_days: Option<u32>,
}
