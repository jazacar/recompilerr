use serde::{Deserialize, Serialize};

use super::console_id::ConsoleId;

/// The console of a new ROM, as the client asks for it: `auto`, or the ID of a console.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConsoleChoice {
    /// The one that the names in the archive tell
    #[serde(rename = "auto")]
    Auto,
    #[serde(untagged)]
    Console(ConsoleId),
}

impl From<ConsoleId> for ConsoleChoice {
    fn from(id: ConsoleId) -> Self {
        Self::Console(id)
    }
}
