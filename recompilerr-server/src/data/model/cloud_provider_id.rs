use std::fmt;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum CloudProviderId {
    #[default]
    GoogleDrive,
    Dropbox,
    Onedrive,
    Webdav,
}

impl CloudProviderId {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::GoogleDrive => "google_drive",
            Self::Dropbox => "dropbox",
            Self::Onedrive => "onedrive",
            Self::Webdav => "webdav",
        }
    }

    pub fn from_storage_value(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "google_drive" | "gdrive" | "drive" => Some(Self::GoogleDrive),
            "dropbox" => Some(Self::Dropbox),
            "onedrive" => Some(Self::Onedrive),
            "webdav" => Some(Self::Webdav),
            _ => None,
        }
    }
}

impl fmt::Display for CloudProviderId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
