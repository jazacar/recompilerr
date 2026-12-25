use std::sync::Arc;

use tokio::sync::{OwnedRwLockReadGuard, OwnedRwLockWriteGuard, RwLock};

/// Keeps the storage mode still while something checks it and starts work in it.
///
/// Lock order: this gate, then the discovery owners, then the queue. Do not enter it twice in the
/// same task: a switch that waits in between would block both.
#[derive(Default)]
pub struct StorageGate {
    gate: Arc<RwLock<()>>,
    /// Each clone is an operation in progress.
    work: Arc<()>,
}

/// The storage mode cannot change while this exists. Hold it only for a moment.
pub struct StorageEntry {
    _entry: OwnedRwLockReadGuard<()>,
    work: Arc<()>,
}

/// An operation that needs its storage mode until the end, such as an import or a deletion. A mode change is
/// rejected, instead of waiting, while any exists.
#[derive(Clone)]
pub struct StorageWork {
    _work: Arc<()>,
}

impl StorageGate {
    pub async fn enter(&self) -> StorageEntry {
        StorageEntry {
            _entry: Arc::clone(&self.gate).read_owned().await,
            work: Arc::clone(&self.work),
        }
    }

    /// Waits until nobody is inside, and keeps everybody out.
    pub async fn close(&self) -> OwnedRwLockWriteGuard<()> {
        Arc::clone(&self.gate).write_owned().await
    }

    /// Only reliable while the gate is closed.
    pub fn has_work(&self) -> bool {
        Arc::strong_count(&self.work) > 1
    }
}

impl StorageEntry {
    pub fn start_work(&self) -> StorageWork {
        StorageWork {
            _work: Arc::clone(&self.work),
        }
    }
}
