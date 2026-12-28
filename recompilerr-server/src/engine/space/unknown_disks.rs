use std::path::Path;

use crate::engine::space::disk_meter::DiskMeter;
use crate::util::file_storage::{allocated_bytes, DiskVolume};

/// Disks that cannot be measured, so nothing waits or fails for their space.
pub struct UnknownDisks;

impl DiskMeter for UnknownDisks {
    fn volume(&self, _path: &Path) -> Option<DiskVolume> {
        None
    }

    fn folder_bytes(&self, dir: &Path, skip: &str) -> u64 {
        allocated_bytes(dir, skip)
    }

    fn can_move(&self, _from: &Path, _to: &Path) -> bool {
        true
    }
}
