use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::api_token::ApiToken;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CreateApiTokenResponse {
    /// Raw API token secret (`rcp_...`). Returned only once at creation time.
    pub token: String,
    pub api_token: ApiToken,
}
