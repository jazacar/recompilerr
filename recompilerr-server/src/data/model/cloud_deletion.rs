use chrono::{DateTime, Utc};

use crate::data::model::trash_use::TrashUse;

/// A file of the cloud that the server has to delete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudDeletion {
    /// `cloud://<provider>/<file>`
    pub uri: String,
    pub trash: TrashUse,
    /// Times that it failed
    pub attempts: u32,
    pub next_attempt_at: DateTime<Utc>,
    pub last_error: Option<String>,
    pub created_at: DateTime<Utc>,
}
