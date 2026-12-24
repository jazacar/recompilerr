use chrono::Utc;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct JobLog {
    pub level: String,
    pub ts: String,
    pub msg: String,
}

impl JobLog {
    pub fn now(level: &str, msg: impl Into<String>) -> Self {
        Self {
            level: level.to_string(),
            ts: Utc::now().format("%H:%M:%S").to_string(),
            msg: msg.into(),
        }
    }
}
