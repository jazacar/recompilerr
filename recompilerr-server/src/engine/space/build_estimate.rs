use crate::config::{DEFAULT_BUILD_SIZE_GB, GIB};
use crate::data::model::game_disk_usage::GameDiskUsage;

/// Extracted and decrypted game data, the staged build and its zip, measured on a real build.
const TYPICAL_ROM_MULTIPLE: u64 = 4;

/// Most that the folder of a game will use in its next build, without the copies of the ROM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuildEstimate {
    pub peak_bytes: u64,
    /// The same if the build starts without caches
    pub clean_peak_bytes: u64,
    /// Nobody has measured or configured it, so it must not stop a build that could fit.
    pub is_guess: bool,
}

impl BuildEstimate {
    pub fn new(usage: Option<&GameDiskUsage>, rom_bytes: u64, configured: Option<u64>) -> Self {
        if let Some(usage) = usage.filter(|usage| usage.is_complete) {
            return Self {
                peak_bytes: usage.peak_bytes,
                clean_peak_bytes: usage.clean_peak_bytes.unwrap_or(usage.peak_bytes),
                is_guess: false,
            };
        }
        // A build that did not end would have used more
        let seen = usage.map_or(0, |usage| usage.peak_bytes.saturating_add(usage.peak_bytes / 4));
        let size = match configured {
            Some(bytes) => bytes,
            None => (DEFAULT_BUILD_SIZE_GB * GIB)
                .max(rom_bytes.saturating_mul(TYPICAL_ROM_MULTIPLE)),
        };
        let peak = size.max(seen);
        Self { peak_bytes: peak, clean_peak_bytes: peak, is_guess: configured.is_none() }
    }

    /// For builds that write nothing.
    pub fn nothing() -> Self {
        Self { peak_bytes: 0, clean_peak_bytes: 0, is_guess: false }
    }
}
