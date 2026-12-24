use serde::{Deserialize, Serialize};

use super::worker_build::WorkerBuild;

/// From the server to the worker, which also passes the first two to the process of the job.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerMessage {
    Build(Box<WorkerBuild>),
    /// Ends the job: stops everything, cleans the folder of the game and restarts the worker.
    Clean { game_id: String },
    /// Stops the running build. It is answered with the end of that build.
    Stop,
    Ping,
}
