use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UpstreamContributor {
    pub login: String,
    pub avatar_url: Option<String>,
    pub profile_url: String,
    pub contributions: u64,
}
