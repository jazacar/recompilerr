use crate::engine::space::build_estimate::BuildEstimate;
use crate::engine::space::disk_place::DiskPlace;
use crate::engine::space::place_bytes::PlaceBytes;
use crate::engine::space::space_plan::SpacePlan;

/// Below this not even a small project can be cloned and compiled.
pub const MIN_BUILD_BYTES: u64 = 512 * 1024 * 1024;

/// What a build writes, to turn it into the space that it has to reserve.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildNeeds {
    /// Copy of a ROM that is in the cloud
    pub download_bytes: u64,
    /// Copy of an encrypted ROM without its encryption
    pub decrypted_bytes: u64,
    /// Copies of the ROM and the firmware for the build worker
    pub input_bytes: u64,
    pub build_place: DiskPlace,
    pub packages: PlaceBytes,
    pub estimate: BuildEstimate,
    /// Bytes that the folder of the builds of the game has now
    pub cache_bytes: u64,
    /// The pipeline is simulated, so only the copies are written
    pub is_simulated: bool,
}

impl BuildNeeds {
    pub fn plan(&self) -> SpacePlan {
        self.plan_for(self.estimate.peak_bytes.saturating_sub(self.cache_bytes), self.packages)
    }

    /// If the cache of the game is deleted first
    pub fn plan_without_cache(&self) -> SpacePlan {
        self.plan_for(self.estimate.clean_peak_bytes, self.packages)
    }

    /// Without the parts that are only a guess
    pub fn known(&self) -> SpacePlan {
        if self.estimate.is_guess { self.smallest() } else { self.plan() }
    }

    pub fn known_without_cache(&self) -> SpacePlan {
        if self.estimate.is_guess { self.smallest() } else { self.plan_without_cache() }
    }

    fn smallest(&self) -> SpacePlan {
        self.plan_for(MIN_BUILD_BYTES, PlaceBytes::default())
    }

    /// Copy of the ROM that stays until the end of the build.
    pub fn kept_copy_bytes(&self) -> u64 {
        if self.decrypted_bytes > 0 { self.decrypted_bytes } else { self.download_bytes }
    }

    fn plan_for(&self, growth: u64, packages: PlaceBytes) -> SpacePlan {
        let copies = self.download_bytes.saturating_add(self.decrypted_bytes);
        let mut build = PlaceBytes::of(DiskPlace::Work, self.kept_copy_bytes());
        if !self.is_simulated {
            build = build
                .plus(DiskPlace::Worker, self.input_bytes)
                .plus(self.build_place, growth.max(MIN_BUILD_BYTES))
                .plus(DiskPlace::Work, packages.get(DiskPlace::Work))
                .plus(DiskPlace::Builds, packages.get(DiskPlace::Builds));
        }
        SpacePlan::in_steps(vec![PlaceBytes::of(DiskPlace::Work, copies), build])
    }
}
