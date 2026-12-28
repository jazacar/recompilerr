use std::fs::File;
use std::path::Path;

use uuid::Uuid;

use crate::engine::space::disk_meter::DiskMeter;
use crate::util::file_storage::{allocated_bytes, measure_volume, DiskVolume};

/// The disks of this machine.
pub struct SystemDiskMeter;

impl DiskMeter for SystemDiskMeter {
    fn volume(&self, path: &Path) -> Option<DiskVolume> {
        measure_volume(path)
    }

    fn folder_bytes(&self, dir: &Path, skip: &str) -> u64 {
        allocated_bytes(dir, skip)
    }

    fn can_move(&self, from: &Path, to: &Path) -> bool {
        // A name that the cleanup of uploads and ROMs knows, in case the server stops in between
        let name = format!("up-{}.part", Uuid::new_v4().simple());
        let (source, target) = (from.join(&name), to.join(&name));
        let moved = std::fs::create_dir_all(to)
            .and_then(|_| File::create_new(&source))
            .and_then(|_| std::fs::rename(&source, &target));
        let _ = std::fs::remove_file(if moved.is_ok() { &target } else { &source });
        moved.is_ok()
    }
}
