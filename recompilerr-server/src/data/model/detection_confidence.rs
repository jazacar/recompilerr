use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// How much the names of an archive say about its console
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DetectionConfidence {
    /// Another console would be a mistake
    Strong,
    /// The best guess, but another console is possible
    Likely,
    /// Somebody has to choose
    None,
}

impl DetectionConfidence {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Strong => "strong",
            Self::Likely => "likely",
            Self::None => "none",
        }
    }
}
