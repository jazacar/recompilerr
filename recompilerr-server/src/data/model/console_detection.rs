use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::console_id::ConsoleId;
use super::detection_confidence::DetectionConfidence;
use super::detection_signal::DetectionSignal;

/// The console of an archive, as its names tell it
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ConsoleDetection {
    /// It can be a console that is not enabled yet. `null` if somebody has to choose
    pub console_id: Option<ConsoleId>,
    pub confidence: DetectionConfidence,
    /// The first ones that were found
    pub signals: Vec<DetectionSignal>,
    /// Other consoles that are possible too
    pub alternatives: Vec<ConsoleId>,
    /// Extension of the game file, if it is of a console that Recompilerr does not know
    pub unsupported_format: Option<String>,
}

impl ConsoleDetection {
    /// Whether `chosen` is almost certainly a mistake.
    pub fn contradicts(&self, chosen: ConsoleId) -> bool {
        let is_other = self.confidence == DetectionConfidence::Strong && self.console_id != Some(chosen);
        is_other || self.unsupported_format.is_some()
    }
}
