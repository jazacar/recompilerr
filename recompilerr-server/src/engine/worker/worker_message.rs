use serde::{Deserialize, Serialize};

use super::worker_event::WorkerEvent;

/// Changes when an old worker and a new server would not understand each other.
pub const PROTOCOL_VERSION: u32 = 2;

/// From the worker to the server. A build can forge these messages.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerMessage {
    /// Sent before any build has run
    Hello {
        protocol: u32,
        /// The worker could enter a folder that the server had closed: permissions do not work.
        ignores_permissions: bool,
    },
    Event(WorkerEvent),
    /// Ephemeral container CPU usage sample in integer milli-cores (1000 = 1 full core).
    Metrics { cpu_milli_cores: u32 },
    /// The build ended and none of its processes is left.
    Ended { error: Option<String> },
    Cleaned { error: Option<String> },
    Pong,
}
