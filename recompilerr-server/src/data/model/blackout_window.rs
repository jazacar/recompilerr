use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct BlackoutWindow {
    pub id: String,
    pub start: String,
    pub end: String,
    pub days: Vec<String>,
}
