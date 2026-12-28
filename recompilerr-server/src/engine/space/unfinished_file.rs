use std::future::Future;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use crate::engine::space::space_ledger::SpaceLedger;
use crate::util::file_progress::{FileProgress, DISK_ALMOST_FULL};

const READ_SIZE_EVERY: Duration = Duration::from_secs(1);

/// A file that a build is writing outside its folder. Until this is dropped, the watch can stop it
/// to free its space.
pub struct UnfinishedFile {
    ledger: Arc<SpaceLedger>,
    id: u64,
    progress: FileProgress,
}

impl UnfinishedFile {
    pub(super) fn new(ledger: Arc<SpaceLedger>, id: u64, progress: FileProgress) -> Self {
        Self { ledger, id, progress }
    }

    /// For what writes the file.
    pub fn progress(&self) -> &FileProgress {
        &self.progress
    }

    pub fn is_stopped(&self) -> bool {
        self.progress.is_stopped()
    }

    /// For what cannot use `progress`: reads the size of the file, and drops `writing` if it has to
    /// stop.
    pub async fn follow<T>(
        &self,
        path: &Path,
        writing: impl Future<Output = Result<T, String>>,
    ) -> Result<T, String> {
        tokio::pin!(writing);
        loop {
            tokio::select! {
                biased;
                _ = self.progress.stopped() => return Err(DISK_ALMOST_FULL.to_string()),
                result = &mut writing => return result,
                _ = tokio::time::sleep(READ_SIZE_EVERY) => {}
            }
            if let Ok(meta) = tokio::fs::metadata(path).await {
                self.progress.set_written(meta.len());
            }
        }
    }
}

impl Drop for UnfinishedFile {
    fn drop(&mut self) {
        self.ledger.update(self.id, |entry| entry.unfinished = None);
    }
}
