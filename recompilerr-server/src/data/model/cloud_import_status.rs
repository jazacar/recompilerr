use serde::Serialize;
use utoipa::ToSchema;

/// Of an import or an export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CloudImportStatus {
    Running,
    /// The game is in the library, or the export is in the storage
    Completed,
    Failed,
    /// The server stopped before the end. It can be started again. Never of an export: the server forgets
    /// those when it stops
    Interrupted,
}

impl CloudImportStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Interrupted => "interrupted",
        }
    }

    pub fn from_storage_value(raw: &str) -> Self {
        match raw {
            "running" => Self::Running,
            "completed" => Self::Completed,
            "failed" => Self::Failed,
            _ => Self::Interrupted,
        }
    }
}
