use chrono::Utc;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Shows that a running build is alive. Clients compute the elapsed times from these timestamps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct BuildActivity {
    pub started_at: String,
    /// When the build printed its last line
    pub last_activity_at: String,
    /// The current step does not say how far it is: `progress` is only the last known value
    pub indeterminate: bool,
}

impl BuildActivity {
    pub fn starting_now() -> Self {
        let now = Utc::now().to_rfc3339();
        Self {
            started_at: now.clone(),
            last_activity_at: now,
            indeterminate: false,
        }
    }
}
