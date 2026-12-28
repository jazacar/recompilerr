use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DetectionSignalKind {
    TitleId,
    /// Extension of a game file, without the dot
    Format,
    /// Name of a console in the name of a file or folder
    Tag,
}

impl DetectionSignalKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TitleId => "title_id",
            Self::Format => "format",
            Self::Tag => "tag",
        }
    }
}
