use std::cell::OnceCell;
use std::collections::HashSet;
use std::fs::Metadata;
use std::io::Read;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use sysinfo::{Disk, Disks};

use crate::config::ServerConfig;
use crate::data::model::storage_stats::StorageStats;

const FALLBACK_FREE_BYTES: u64 = 100 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VolumeId {
    #[cfg(unix)]
    Unix { dev: u64, fsid: u64 },
    MountPoint(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskVolume {
    pub id: VolumeId,
    pub total_bytes: u64,
    pub free_bytes: u64,
}

impl DiskVolume {
    pub fn same_disk(&self, other: &Self) -> bool {
        match (&self.id, &other.id) {
            #[cfg(unix)]
            (
                VolumeId::Unix { dev: dev_a, fsid: fsid_a },
                VolumeId::Unix { dev: dev_b, fsid: fsid_b },
            ) => {
                if dev_a == dev_b {
                    return true;
                }
                // Btrfs subvolumes on the same filesystem report distinct st_dev values while
                // sharing the filesystem UUID (`f_fsid`) and total pool size.
                *fsid_a != 0 && fsid_a == fsid_b && self.total_bytes == other.total_bytes
            }
            (VolumeId::MountPoint(a), VolumeId::MountPoint(b)) => a == b,
            #[cfg(unix)]
            _ => false,
        }
    }
}

pub fn dir_size_bytes(path: &Path) -> u64 {
    dir_size_bytes_excluding(path, &[])
}

/// Recursively sums file sizes under `path`, skipping symlinks and any directory matching
/// `excluded` (to prevent double-counting nested configured directories).
pub fn dir_size_bytes_excluding(path: &Path, excluded: &[PathBuf]) -> u64 {
    if !path.exists() {
        return 0;
    }
    let root = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let canonical_excluded: Vec<PathBuf> = excluded
        .iter()
        .filter_map(|p| std::fs::canonicalize(p).ok())
        .collect();
    walk_dir_size(&root, &canonical_excluded)
}

fn walk_dir_size(dir: &Path, excluded: &[PathBuf]) -> u64 {
    if excluded.iter().any(|ex| ex == dir) {
        return 0;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        // Never follow symlinks (prevents loops and hostile links inside work/worker folders).
        if file_type.is_symlink() {
            continue;
        }
        let child = entry.path();
        if excluded.iter().any(|ex| ex == &child) {
            continue;
        }
        if file_type.is_dir() {
            total = total.saturating_add(walk_dir_size(&child, excluded));
        } else if file_type.is_file() {
            if let Ok(meta) = entry.metadata() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

fn existing_ancestor(path: &Path) -> Option<PathBuf> {
    let mut current = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(path)
    };
    loop {
        if current.exists() {
            return Some(current);
        }
        if !current.pop() {
            return None;
        }
    }
}

#[cfg(unix)]
#[allow(clippy::unnecessary_cast)]
fn probe_unix_volume(path: &Path) -> Option<DiskVolume> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;

    let target = existing_ancestor(path)?;
    let meta = std::fs::metadata(&target).ok()?;
    let c_path = CString::new(target.as_os_str().as_bytes()).ok()?;

    let mut vfs: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c_path` is a valid NUL-terminated path and `vfs` is a valid out-pointer.
    let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut vfs) };
    if rc != 0 {
        return None;
    }

    let frsize = vfs.f_frsize as u64;
    let bsize = vfs.f_bsize as u64;
    let block_size = if frsize > 0 { frsize } else { bsize };
    let total_bytes = (vfs.f_blocks as u64).saturating_mul(block_size);
    if total_bytes == 0 {
        return None;
    }
    // `f_bavail` reflects space available to unprivileged processes (matching `df` Avail and the
    // unprivileged build worker user).
    let free_bytes = (vfs.f_bavail as u64).saturating_mul(block_size).min(total_bytes);
    Some(DiskVolume {
        id: VolumeId::Unix {
            dev: meta.dev() as u64,
            fsid: vfs.f_fsid as u64,
        },
        total_bytes,
        free_bytes,
    })
}

fn probe_sysinfo_volume(path: &Path, disks: &[Disk]) -> Option<DiskVolume> {
    let target = existing_ancestor(path)?;
    let canonical = std::fs::canonicalize(&target).unwrap_or(target);
    let mut best_match: Option<(usize, &Disk)> = None;
    for disk in disks {
        // sysinfo lists mounts whose size could not be read as 0 bytes.
        if disk.total_space() == 0 {
            continue;
        }
        let mount = disk.mount_point();
        if canonical.starts_with(mount) {
            let depth = mount.as_os_str().len();
            if best_match.map(|(d, _)| depth > d).unwrap_or(true) {
                best_match = Some((depth, disk));
            }
        }
    }
    best_match.map(|(_, disk)| {
        let total = disk.total_space();
        DiskVolume {
            id: VolumeId::MountPoint(disk.mount_point().to_path_buf()),
            total_bytes: total,
            free_bytes: disk.available_space().min(total),
        }
    })
}

fn probe_volume(path: &Path, disks_cache: &OnceCell<Vec<Disk>>) -> Option<DiskVolume> {
    #[cfg(unix)]
    if let Some(vol) = probe_unix_volume(path) {
        return Some(vol);
    }
    let disks = disks_cache.get_or_init(|| {
        Disks::new_with_refreshed_list()
            .map(Vec::from)
            .unwrap_or_default()
    });
    probe_sysinfo_volume(path, disks)
}

/// The disk that holds `path`, or `None` if it cannot be measured. A network disk can take long.
pub fn measure_volume(path: &Path) -> Option<DiskVolume> {
    // The list of mounts could give another disk for a path that the system cannot measure
    #[cfg(unix)]
    return probe_unix_volume(path);
    #[cfg(not(unix))]
    probe_volume(path, &OnceCell::new())
}

/// Space that the files below `dir` take on its disk, without following links. `skip` is a name
/// directly inside `dir`. Not recursive: a build can nest folders deep enough to overflow the stack.
pub fn allocated_bytes(dir: &Path, skip: &str) -> u64 {
    let mut total = 0u64;
    let mut linked = HashSet::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(folder) = pending.pop() {
        // `symlink_metadata`, because `dir` or a folder that was just listed can be a link now
        if !std::fs::symlink_metadata(&folder).is_ok_and(|meta| meta.is_dir()) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            if folder == dir && !skip.is_empty() && entry.file_name() == skip {
                continue;
            }
            // Of the entry itself, also if it is a link
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            total = total.saturating_add(file_bytes(&meta, &mut linked));
            if meta.is_dir() {
                pending.push(entry.path());
            }
        }
    }
    total
}

/// A file with several names takes its space once.
#[cfg(unix)]
fn file_bytes(meta: &Metadata, linked: &mut HashSet<(u64, u64)>) -> u64 {
    use std::os::unix::fs::MetadataExt;
    let is_repeated =
        meta.is_file() && meta.nlink() > 1 && !linked.insert((meta.dev(), meta.ino()));
    if is_repeated { 0 } else { meta.blocks().saturating_mul(512) }
}

#[cfg(not(unix))]
fn file_bytes(meta: &Metadata, _linked: &mut HashSet<(u64, u64)>) -> u64 {
    if meta.is_file() { meta.len() } else { 0 }
}

/// Computes exclusion lists for `[roms, builds, worker, work]` so nested or identical paths are
/// never double-counted. Earlier entries win when two paths resolve to the exact same folder.
fn exclusions_for(target_idx: usize, paths: &[Option<PathBuf>]) -> Vec<PathBuf> {
    let Some(target) = paths[target_idx].as_ref() else {
        return Vec::new();
    };
    let mut excluded = Vec::new();
    for (idx, other) in paths.iter().enumerate() {
        if idx == target_idx {
            continue;
        }
        let Some(other_path) = other.as_ref() else {
            continue;
        };
        let same_owned_by_earlier = other_path == target && idx < target_idx;
        let nested_child = other_path != target && other_path.starts_with(target);
        if same_owned_by_earlier || nested_child {
            excluded.push(other_path.clone());
        }
    }
    excluded
}

pub fn compute_storage_stats(config: &ServerConfig) -> StorageStats {
    let disks_cache = OnceCell::new();
    compute_storage_stats_with(config, |path| probe_volume(path, &disks_cache))
}

pub fn compute_storage_stats_with<F>(config: &ServerConfig, probe: F) -> StorageStats
where
    F: Fn(&Path) -> Option<DiskVolume>,
{
    let worker_dir_opt = config.effective_worker_dir();

    let canonical_dirs = [
        std::fs::canonicalize(&config.roms_dir).ok(),
        std::fs::canonicalize(&config.builds_dir).ok(),
        worker_dir_opt.and_then(|p| std::fs::canonicalize(p).ok()),
        std::fs::canonicalize(&config.work_dir).ok(),
    ];

    let roms_bytes = dir_size_bytes_excluding(&config.roms_dir, &exclusions_for(0, &canonical_dirs));
    let builds_bytes =
        dir_size_bytes_excluding(&config.builds_dir, &exclusions_for(1, &canonical_dirs));
    let worker_bytes =
        worker_dir_opt.map(|p| dir_size_bytes_excluding(p, &exclusions_for(2, &canonical_dirs)));
    let cache_bytes =
        dir_size_bytes_excluding(&config.work_dir, &exclusions_for(3, &canonical_dirs));

    let data_vol = probe(&config.data_dir);
    let roms_vol = probe(&config.roms_dir);
    let builds_vol = probe(&config.builds_dir);
    let work_vol = probe(&config.work_dir);
    let worker_vol = worker_dir_opt.and_then(&probe);

    let same_as_data = |vol: &Option<DiskVolume>| -> bool {
        match (&data_vol, vol) {
            (Some(data), Some(other)) => data.same_disk(other),
            // If probing failed for either path, fall back to assuming the same disk.
            _ => true,
        }
    };

    let roms_same_disk = same_as_data(&roms_vol);
    let builds_same_disk = same_as_data(&builds_vol);
    let work_same_disk = same_as_data(&work_vol);
    let worker_same_disk = worker_dir_opt.map(|_| same_as_data(&worker_vol));

    let mut recompilerr_on_data_disk = 0u64;
    if roms_same_disk {
        recompilerr_on_data_disk = recompilerr_on_data_disk.saturating_add(roms_bytes);
    }
    if builds_same_disk {
        recompilerr_on_data_disk = recompilerr_on_data_disk.saturating_add(builds_bytes);
    }
    if work_same_disk {
        recompilerr_on_data_disk = recompilerr_on_data_disk.saturating_add(cache_bytes);
    }
    if worker_same_disk == Some(true) {
        recompilerr_on_data_disk =
            recompilerr_on_data_disk.saturating_add(worker_bytes.unwrap_or(0));
    }

    let (total_bytes, free_bytes, other_bytes) = match &data_vol {
        Some(vol) => {
            let free = vol.free_bytes.min(vol.total_bytes);
            let total_used = vol.total_bytes.saturating_sub(free);
            let other = total_used.saturating_sub(recompilerr_on_data_disk);
            (vol.total_bytes, free, other)
        }
        None => (
            recompilerr_on_data_disk.saturating_add(FALLBACK_FREE_BYTES),
            FALLBACK_FREE_BYTES,
            0,
        ),
    };

    let (worker_total_bytes, worker_free_bytes, worker_other_bytes) =
        match (worker_same_disk, &worker_vol, worker_bytes) {
            (Some(true), _, _) => (Some(total_bytes), Some(free_bytes), None),
            (Some(false), Some(vol), Some(wb)) => {
                let free = vol.free_bytes.min(vol.total_bytes);
                let used = vol.total_bytes.saturating_sub(free);
                (Some(vol.total_bytes), Some(free), Some(used.saturating_sub(wb)))
            }
            _ => (None, None, None),
        };

    StorageStats {
        total_bytes,
        roms_bytes,
        builds_bytes,
        cache_bytes,
        build_cache_bytes: None, // `SpaceManager` knows it
        other_bytes,
        free_bytes,
        roms_same_disk,
        builds_same_disk,
        work_same_disk,
        worker_bytes,
        worker_total_bytes,
        worker_free_bytes,
        worker_other_bytes,
        worker_same_disk,
        worker_min_free_bytes: worker_dir_opt.map(|_| config.worker_min_free_bytes),
        data_dir: config.data_dir.display().to_string(),
        roms_dir: config.roms_dir.display().to_string(),
        builds_dir: config.builds_dir.display().to_string(),
        work_dir: config.work_dir.display().to_string(),
        worker_dir: worker_dir_opt.map(|p| p.display().to_string()),
    }
}

pub fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file =
        std::fs::File::open(path).map_err(|e| format!("failed to open {:?}: {}", path, e))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("failed to read {:?}: {}", path, e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}
