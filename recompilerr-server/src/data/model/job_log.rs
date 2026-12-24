use chrono::Utc;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct JobLog {
    pub level: String,
    pub ts: String,
    pub msg: String,
    /// Raw output of a build tool, dropped before the main steps when the log is full
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub detail: bool,
}

/// Log lines kept per game
pub const MAX_GAME_LOGS: usize = 500;

/// Main steps that raw output cannot push out of the log
const MAX_PROTECTED_STEPS: usize = 200;

impl JobLog {
    /// Adds lines and drops the oldest ones over the limit, raw output first.
    pub fn append_capped(logs: &mut Vec<JobLog>, new_logs: impl IntoIterator<Item = JobLog>) {
        logs.extend(new_logs);
        let mut excess = logs.len().saturating_sub(MAX_GAME_LOGS);
        if excess == 0 {
            return;
        }
        let steps = logs.iter().filter(|l| !l.detail).count();
        let mut old_steps = steps.saturating_sub(MAX_PROTECTED_STEPS);
        logs.retain(|log| {
            if excess == 0 || (!log.detail && old_steps == 0) {
                return true;
            }
            if !log.detail {
                old_steps -= 1;
            }
            excess -= 1;
            false
        });
    }

    pub fn now(level: &str, msg: impl Into<String>) -> Self {
        Self {
            level: level.to_string(),
            ts: Utc::now().format("%H:%M:%S").to_string(),
            msg: msg.into(),
            detail: false,
        }
    }

    pub fn output(level: &str, msg: impl Into<String>) -> Self {
        Self {
            detail: true,
            ..Self::now(level, msg)
        }
    }
}
