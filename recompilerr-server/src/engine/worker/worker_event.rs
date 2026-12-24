use serde::{Deserialize, Serialize};

use crate::engine::builder::build_runner::BuildProgress;

/// From the process of a job.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerEvent {
    /// A line of a tool, as it was printed
    Output(String),
    Step(BuildProgress),
    /// The last one
    Result { error: Option<String> },
}
