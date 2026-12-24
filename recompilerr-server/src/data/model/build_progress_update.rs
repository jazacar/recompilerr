use super::job_log::JobLog;

/// Progress of a running build since the last write to the database. Never serialized.
#[derive(Debug, Clone)]
pub struct BuildProgressUpdate {
    pub progress: u8,
    pub progress_label: Option<String>,
    pub phase_index: u8,
    /// See `BuildActivity::indeterminate`
    pub indeterminate: bool,
    /// Set by the `BuildProgressWriter`
    pub last_activity_at: Option<String>,
    pub stalled_since: Option<String>,
    /// Only the lines that are not stored yet
    pub new_logs: Vec<JobLog>,
}
