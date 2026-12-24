use std::io::Read;
use std::path::Path;

use sha2::{Digest, Sha256};
use sysinfo::Disks;

use crate::config::ServerConfig;
use crate::data::model::storage_stats::StorageStats;

pub fn dir_size_bytes(path: &Path) -> u64 {
    if !path.exists() {
        return 0;
    }
    let mut total = 0u64;
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if let Ok(meta) = entry.metadata() {
            if meta.is_dir() {
                total = total.saturating_add(dir_size_bytes(&p));
            } else if meta.is_file() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

pub fn compute_storage_stats(config: &ServerConfig) -> StorageStats {
    let roms_bytes = dir_size_bytes(&config.roms_dir);
    let builds_bytes = dir_size_bytes(&config.builds_dir);
    let cache_bytes = dir_size_bytes(&config.work_dir);

    let canonical_data = std::fs::canonicalize(&config.data_dir)
        .unwrap_or_else(|_| config.data_dir.clone());

    let disks = Disks::new_with_refreshed_list()
        .map(Vec::from)
        .unwrap_or_default();
    let mut best_match: Option<(usize, u64, u64)> = None;
    for disk in &disks {
        // sysinfo lists mounts whose size could not be read as 0 bytes.
        if disk.total_space() == 0 {
            continue;
        }
        let mount = disk.mount_point();
        if canonical_data.starts_with(mount) {
            let depth = mount.as_os_str().len();
            if best_match.map(|(d, _, _)| depth > d).unwrap_or(true) {
                best_match = Some((depth, disk.total_space(), disk.available_space()));
            }
        }
    }

    let (total_bytes, free_bytes) = best_match
        .map(|(_, total, free)| (total, free))
        .unwrap_or_else(|| {
            let used = roms_bytes.saturating_add(builds_bytes).saturating_add(cache_bytes);
            (used.saturating_add(100 * 1024 * 1024 * 1024), 100 * 1024 * 1024 * 1024)
        });

    StorageStats {
        total_bytes,
        roms_bytes,
        builds_bytes,
        cache_bytes,
        free_bytes,
        data_dir: config.data_dir.display().to_string(),
        roms_dir: config.roms_dir.display().to_string(),
        builds_dir: config.builds_dir.display().to_string(),
        work_dir: config.work_dir.display().to_string(),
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
