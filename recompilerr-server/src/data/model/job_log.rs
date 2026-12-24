use chrono::Utc;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct JobLog {
    pub level: String,
    pub ts: String,
    pub msg: String,
}

/// Log lines kept per game
pub const MAX_GAME_LOGS: usize = 500;

impl JobLog {
    pub fn append_capped(logs: &mut Vec<JobLog>, new_logs: impl IntoIterator<Item = JobLog>) {
        logs.extend(new_logs);
        let excess = logs.len().saturating_sub(MAX_GAME_LOGS);
        logs.drain(0..excess);
    }

    pub fn now(level: &str, msg: impl Into<String>) -> Self {
        Self {
            level: level.to_string(),
            ts: Utc::now().format("%H:%M:%S").to_string(),
            msg: msg.into(),
        }
    }
}
