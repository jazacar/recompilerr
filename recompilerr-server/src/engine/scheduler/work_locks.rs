use std::collections::HashMap;
use std::sync::{Arc, Mutex as SyncMutex, MutexGuard};

use tokio::sync::{Mutex, OwnedMutexGuard};

/// One lock per game, held by whoever uses or cleans its work folder.
#[derive(Default)]
pub struct WorkLocks {
    locks: SyncMutex<HashMap<String, Arc<Mutex<()>>>>,
}

pub struct WorkLock {
    owner: Arc<WorkLocks>,
    game_id: String,
    guard: Option<OwnedMutexGuard<()>>,
}

impl WorkLocks {
    pub async fn lock(self: &Arc<Self>, game_id: &str) -> WorkLock {
        let guard = self.entry(game_id).lock_owned().await;
        self.held(game_id, guard)
    }

    pub fn try_lock(self: &Arc<Self>, game_id: &str) -> Option<WorkLock> {
        let guard = self.entry(game_id).try_lock_owned().ok()?;
        Some(self.held(game_id, guard))
    }

    /// Games with a lock that somebody holds or waits for.
    pub fn len(&self) -> usize {
        self.map().len()
    }

    pub fn is_empty(&self) -> bool {
        self.map().is_empty()
    }

    fn held(self: &Arc<Self>, game_id: &str, guard: OwnedMutexGuard<()>) -> WorkLock {
        WorkLock {
            owner: Arc::clone(self),
            game_id: game_id.to_string(),
            guard: Some(guard),
        }
    }

    /// The only place that copies a lock out of the map, and it does so with the map locked.
    fn entry(&self, game_id: &str) -> Arc<Mutex<()>> {
        Arc::clone(self.map().entry(game_id.to_string()).or_default())
    }

    fn map(&self) -> MutexGuard<'_, HashMap<String, Arc<Mutex<()>>>> {
        self.locks.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Drop for WorkLock {
    fn drop(&mut self) {
        let mut locks = self.owner.map();
        self.guard = None;
        // Nobody can copy it while the map is locked, so a single reference means nobody holds it
        // or waits for it.
        if locks
            .get(&self.game_id)
            .is_some_and(|lock| Arc::strong_count(lock) == 1)
        {
            locks.remove(&self.game_id);
        }
    }
}
