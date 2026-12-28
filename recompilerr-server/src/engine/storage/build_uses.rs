use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The builds that an export reads or that somebody deletes, in memory. Both never happen at once to
/// the same build, because an export needs its file until the end.
#[derive(Default)]
pub struct BuildUses {
    uses: Mutex<HashMap<String, Use>>,
}

enum Use {
    Reading(usize),
    Deleting,
}

/// Ends the use when it is dropped.
pub struct BuildUse {
    owner: Arc<BuildUses>,
    id: String,
}

impl BuildUses {
    /// `None` if the build is being deleted. Look for the build again afterwards: its deletion can have
    /// ended just before.
    pub fn read(self: &Arc<Self>, id: &str) -> Option<BuildUse> {
        match self.lock().entry(id.to_string()).or_insert(Use::Reading(0)) {
            Use::Reading(readers) => *readers += 1,
            Use::Deleting => return None,
        }
        Some(self.used(id))
    }

    /// `None` if something uses the build.
    pub fn delete(self: &Arc<Self>, id: &str) -> Option<BuildUse> {
        let mut uses = self.lock();
        if uses.contains_key(id) {
            return None;
        }
        uses.insert(id.to_string(), Use::Deleting);
        Some(self.used(id))
    }

    fn used(self: &Arc<Self>, id: &str) -> BuildUse {
        BuildUse { owner: Arc::clone(self), id: id.to_string() }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Use>> {
        self.uses.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for BuildUse {
    fn drop(&mut self) {
        let mut uses = self.owner.lock();
        match uses.get_mut(&self.id) {
            Some(Use::Reading(readers)) if *readers > 1 => *readers -= 1,
            _ => {
                uses.remove(&self.id);
            }
        }
    }
}
