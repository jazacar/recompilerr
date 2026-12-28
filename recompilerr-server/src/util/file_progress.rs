use std::io::{Error, Read, Result, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use tokio_util::sync::CancellationToken;

pub const DISK_ALMOST_FULL: &str = "stopped, because the disk is almost full";

/// The size of a large file while it is written, and a way to end it early. Clones refer to the same
/// file.
#[derive(Debug, Clone, Default)]
pub struct FileProgress {
    written: Arc<AtomicU64>,
    stop: CancellationToken,
}

impl FileProgress {
    pub fn written(&self) -> u64 {
        self.written.load(Ordering::SeqCst)
    }

    pub fn set_written(&self, bytes: u64) {
        self.written.store(bytes, Ordering::SeqCst);
    }

    /// Whatever writes the file fails soon after this.
    pub fn stop(&self) {
        self.stop.cancel();
    }

    pub fn is_stopped(&self) -> bool {
        self.stop.is_cancelled()
    }

    pub async fn stopped(&self) {
        self.stop.cancelled().await;
    }

    /// Like `std::io::copy`. `path` is the file where `to` writes, for its size.
    pub fn copy(&self, from: &mut impl Read, to: &mut impl Write, path: &Path) -> Result<()> {
        const PART: u64 = 16 * 1024 * 1024;
        loop {
            if self.is_stopped() {
                return Err(Error::other(DISK_ALMOST_FULL));
            }
            let copied = std::io::copy(&mut from.by_ref().take(PART), to)?;
            if let Ok(meta) = std::fs::metadata(path) {
                self.set_written(meta.len());
            }
            if copied == 0 {
                return Ok(());
            }
        }
    }
}
