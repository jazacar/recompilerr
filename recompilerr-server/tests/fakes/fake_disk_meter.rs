use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use recompilerr_server::engine::space::disk_meter::DiskMeter;
use recompilerr_server::util::file_storage::{DiskVolume, VolumeId};

/// Disks with any size. They hold the files that really exist below their folder, each one with its
/// real size or with a declared one, so only a real deletion frees space.
pub struct FakeDiskMeter {
    disks: Mutex<Vec<FakeDisk>>,
    declared: Mutex<HashMap<PathBuf, u64>>,
    folder_reads: AtomicUsize,
    /// Reading a folder waits while a test holds this.
    pub reading: tokio::sync::Mutex<()>,
    /// Called each time that the free space of a disk is going to be read
    pub before_disk_read: Mutex<Option<Box<dyn FnMut() + Send>>>,
}

struct FakeDisk {
    root: PathBuf,
    total_bytes: u64,
    /// Used by something outside the server
    other_bytes: u64,
    is_readable: bool,
}

impl FakeDiskMeter {
    /// A single disk for everything below `root`.
    pub fn new(root: &Path, total_bytes: u64) -> Self {
        let meter = Self {
            disks: Mutex::default(),
            declared: Mutex::default(),
            folder_reads: AtomicUsize::new(0),
            reading: Default::default(),
            before_disk_read: Mutex::default(),
        };
        meter.mount(root, total_bytes);
        meter
    }

    /// Another disk, for a folder of the first one.
    pub fn mount(&self, root: &Path, total_bytes: u64) {
        self.disks.lock().unwrap().push(FakeDisk {
            root: root.to_path_buf(),
            total_bytes,
            other_bytes: 0,
            is_readable: true,
        });
    }

    /// Creates a small file that takes `bytes` in its disk.
    pub fn put(&self, path: PathBuf, bytes: u64) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"x").unwrap();
        self.declared.lock().unwrap().insert(path, bytes);
    }

    /// Sets what something outside the server uses.
    pub fn set_other_bytes(&self, root: &Path, bytes: u64) {
        self.change(root, |disk| disk.other_bytes = bytes);
    }

    pub fn set_readable(&self, root: &Path, is_readable: bool) {
        self.change(root, |disk| disk.is_readable = is_readable);
    }

    pub fn free_bytes(&self, path: &Path) -> u64 {
        self.volume(path).unwrap().free_bytes
    }

    pub fn folder_reads(&self) -> usize {
        self.folder_reads.load(Ordering::SeqCst)
    }

    fn change(&self, root: &Path, change: impl FnOnce(&mut FakeDisk)) {
        let mut disks = self.disks.lock().unwrap();
        change(disks.iter_mut().find(|disk| disk.root == root).unwrap());
    }

    fn root_of(&self, path: &Path) -> PathBuf {
        let disks = self.disks.lock().unwrap();
        let roots = disks.iter().map(|disk| &disk.root).filter(|root| path.starts_with(root));
        roots.max_by_key(|root| root.components().count()).unwrap().clone()
    }

    /// Never follows links, and leaves out `skipped` folders.
    fn used_bytes(&self, dir: &Path, skipped: &[PathBuf]) -> u64 {
        let declared = self.declared.lock().unwrap().clone();
        let mut pending = vec![dir.to_path_buf()];
        let mut used = 0;
        while let Some(dir) = pending.pop() {
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = entry.path();
                let Ok(meta) = std::fs::symlink_metadata(&path) else {
                    continue;
                };
                if skipped.contains(&path) {
                    continue;
                }
                if meta.is_dir() {
                    pending.push(path);
                } else {
                    used += declared.get(&path).copied().unwrap_or(meta.len());
                }
            }
        }
        used
    }
}

impl DiskMeter for FakeDiskMeter {
    fn volume(&self, path: &Path) -> Option<DiskVolume> {
        let root = self.root_of(path);
        let (total_bytes, other_bytes, mounts) = {
            let disks = self.disks.lock().unwrap();
            let disk = disks.iter().find(|disk| disk.root == root).unwrap();
            if !disk.is_readable {
                return None;
            }
            let mounts: Vec<PathBuf> = disks.iter().map(|disk| disk.root.clone()).collect();
            (disk.total_bytes, disk.other_bytes, mounts)
        };
        if let Some(call) = self.before_disk_read.lock().unwrap().as_mut() {
            call();
        }
        let used = other_bytes + self.used_bytes(&root, &mounts);
        Some(DiskVolume {
            id: VolumeId::MountPoint(root),
            total_bytes,
            free_bytes: total_bytes.saturating_sub(used),
        })
    }

    fn folder_bytes(&self, dir: &Path, skip: &str) -> u64 {
        self.folder_reads.fetch_add(1, Ordering::SeqCst);
        let _turn = self.reading.blocking_lock();
        self.used_bytes(dir, &[dir.join(skip)])
    }

    fn can_move(&self, from: &Path, to: &Path) -> bool {
        self.root_of(from) == self.root_of(to)
    }
}
