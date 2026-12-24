use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::target_os::TargetOs;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct TargetOsFlags {
    #[serde(default)]
    pub windows: bool,
    #[serde(default)]
    pub linux: bool,
    #[serde(default)]
    pub steamdeck: bool,
    #[serde(default)]
    pub macos: bool,
}

impl Default for TargetOsFlags {
    fn default() -> Self {
        Self {
            windows: true,
            linux: false,
            steamdeck: false,
            macos: false,
        }
    }
}

impl TargetOsFlags {
    pub fn empty() -> Self {
        Self {
            windows: false,
            linux: false,
            steamdeck: false,
            macos: false,
        }
    }

    pub fn any_enabled(&self) -> bool {
        self.windows || self.linux || self.steamdeck || self.macos
    }

    pub fn enabled_targets(&self) -> Vec<TargetOs> {
        let mut out = Vec::new();
        if self.windows {
            out.push(TargetOs::Windows);
        }
        if self.linux {
            out.push(TargetOs::Linux);
        }
        if self.steamdeck {
            out.push(TargetOs::Steamdeck);
        }
        if self.macos {
            out.push(TargetOs::Macos);
        }
        out
    }

    pub fn get_os(&self, os: TargetOs) -> bool {
        match os {
            TargetOs::Windows => self.windows,
            TargetOs::Linux => self.linux,
            TargetOs::Steamdeck => self.steamdeck,
            TargetOs::Macos => self.macos,
        }
    }

    pub fn set_os(&mut self, os: TargetOs, ready: bool) {
        match os {
            TargetOs::Windows => self.windows = ready,
            TargetOs::Linux => self.linux = ready,
            TargetOs::Steamdeck => self.steamdeck = ready,
            TargetOs::Macos => self.macos = ready,
        }
    }
}
