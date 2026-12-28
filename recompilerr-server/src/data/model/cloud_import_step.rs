use serde::Serialize;
use utoipa::ToSchema;

/// What an import or an export does. After `inspecting`, it is either `copying` until the end, or the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CloudImportStep {
    /// Looks at the source file. An import also reads the files of its `.zip` and checks its password
    Inspecting,
    /// The WebDAV server copies the file. It needs no download, no upload and no local disk
    Copying,
    Downloading,
    /// Only if the new file gets the ZIP password and the source does not have it
    Encrypting,
    Uploading,
}

impl CloudImportStep {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Inspecting => "inspecting",
            Self::Copying => "copying",
            Self::Downloading => "downloading",
            Self::Encrypting => "encrypting",
            Self::Uploading => "uploading",
        }
    }

    pub fn from_storage_value(raw: &str) -> Self {
        match raw {
            "copying" => Self::Copying,
            "downloading" => Self::Downloading,
            "encrypting" => Self::Encrypting,
            "uploading" => Self::Uploading,
            _ => Self::Inspecting,
        }
    }
}
