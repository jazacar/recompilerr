use std::path::Path;

use tokio::process::Command;

/// Below this not even a small project can be cloned and compiled.
const MIN_FREE_BYTES: u64 = 512 * 1024 * 1024;
/// Extracted and decrypted game data, the staged build and its zip, measured on a real build.
const TYPICAL_ROM_MULTIPLE: u64 = 4;

#[derive(Debug, PartialEq, Eq)]
pub enum SpaceCheck {
    Enough,
    /// It may fit, depending on how much the project extracts.
    Tight(String),
    NotEnough(String),
}

/// Free bytes of the disk that holds `path`, or `None` if it cannot be read.
pub async fn free_disk_bytes(path: &Path) -> Option<u64> {
    let out = Command::new("df")
        .args(["-k", "--output=size,used"])
        .arg(path)
        .output()
        .await
        .ok()?;
    if !out.status.success() {
        return None;
    }
    parse_df(&String::from_utf8_lossy(&out.stdout))
}

pub fn parse_df(output: &str) -> Option<u64> {
    let mut columns = output.lines().nth(1)?.split_whitespace();
    let size: u64 = columns.next()?.parse().ok()?;
    let used: u64 = columns.next()?.parse().ok()?;
    (size > 0).then(|| size.saturating_sub(used).saturating_mul(1024))
}

/// Only refuses what cannot fit: `copies_bytes` are the ROM copies the server itself is about to
/// write. How much the project needs is unknown beforehand, so that part is only a warning.
pub fn check_space(free: Option<u64>, copies_bytes: u64, rom_bytes: u64) -> SpaceCheck {
    let Some(free) = free else {
        return SpaceCheck::Enough;
    };
    let needed = copies_bytes.saturating_add(MIN_FREE_BYTES);
    if free < needed {
        return SpaceCheck::NotEnough(format!(
            "Not enough disk space to build: {} free in the work folder, at least {} needed. Free up space and try again.",
            gigabytes(free),
            gigabytes(needed)
        ));
    }
    let typical = rom_bytes.saturating_mul(TYPICAL_ROM_MULTIPLE);
    if free < typical {
        return SpaceCheck::Tight(format!(
            "Low disk space: {} free in the work folder. A build of this size can use up to about {}.",
            gigabytes(free),
            gigabytes(typical)
        ));
    }
    SpaceCheck::Enough
}

fn gigabytes(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1e9)
}
