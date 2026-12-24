use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OpenCodeModelsResponse {
    pub models: Vec<String>,
    pub current_model: String,
    pub source: String,
}
