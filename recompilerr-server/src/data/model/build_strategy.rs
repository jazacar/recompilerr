use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BuildStrategy {
    pub deps: String,
    pub command: String,
    pub packaging: String,
}
