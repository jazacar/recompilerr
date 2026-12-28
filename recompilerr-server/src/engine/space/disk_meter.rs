use std::path::Path;

use crate::util::file_storage::DiskVolume;

/// Reads the disks, so that tests can use one in memory. Calls can block.
pub trait DiskMeter: Send + Sync {
    /// The disk that holds `path`, or `None` if it cannot be measured.
    fn volume(&self, path: &Path) -> Option<DiskVolume>;

    /// Space that a folder takes on its disk, without following links and without `skip`, a name
    /// directly inside it. It reads every folder below, so it can take long.
    fn folder_bytes(&self, dir: &Path, skip: &str) -> u64;

    /// Whether files can be moved from one folder to the other without copying them. Two mounts
    /// cannot, even on the same disk.
    fn can_move(&self, from: &Path, to: &Path) -> bool;
}
