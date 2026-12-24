use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

pub use super::target_os_flags::TargetOsFlags;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum TargetOs {
    Windows,
    Linux,
    Steamdeck,
    Macos,
}

impl TargetOs {
    pub fn as_str(&self) -> &'static str {
        match self {
            TargetOs::Windows => "windows",
            TargetOs::Linux => "linux",
            TargetOs::Steamdeck => "steamdeck",
            TargetOs::Macos => "macos",
        }
    }

    pub fn from_storage_value(raw: &str) -> Self {
        match raw.trim().to_lowercase().as_str() {
            "linux" => TargetOs::Linux,
            "steamdeck" | "steam_deck" | "steamos" => TargetOs::Steamdeck,
            "macos" => TargetOs::Macos,
            _ => TargetOs::Windows,
        }
    }

    pub fn short_label(&self) -> &'static str {
        match self {
            TargetOs::Windows => "Win64",
            TargetOs::Linux => "Linux64",
            TargetOs::Steamdeck => "SteamDeck",
            TargetOs::Macos => "macOS",
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            TargetOs::Windows => "Windows x64",
            TargetOs::Linux => "Linux x86_64",
            TargetOs::Steamdeck => "Steam Deck (SteamOS · Zen 2)",
            TargetOs::Macos => "macOS",
        }
    }

    pub fn is_linux_based(&self) -> bool {
        matches!(self, TargetOs::Linux | TargetOs::Steamdeck)
    }
}
