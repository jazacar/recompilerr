use std::sync::Arc;

use tokio::sync::Semaphore;

use crate::util::crypto::{decoy_password_hash, hash_password, verify_password};

/// Each Argon2 run takes about 19 MiB and one core for tens of milliseconds.
const MAX_CONCURRENT: usize = 2;

/// Runs Argon2 outside the async threads and only a few at a time, so that a burst of requests
/// cannot take all the CPU. Every password check or hash of a request must go through it.
#[derive(Clone)]
pub struct PasswordWorker {
    slots: Arc<Semaphore>,
}

impl PasswordWorker {
    pub fn new() -> Self {
        Self {
            slots: Arc::new(Semaphore::new(MAX_CONCURRENT)),
        }
    }

    pub async fn hash(&self, password: String) -> Result<String, String> {
        self.run(move || hash_password(&password)).await?
    }

    /// Without a hash (unknown user), does the same work against a decoy and returns `false`.
    pub async fn verify(&self, password: String, hash: Option<String>) -> Result<bool, String> {
        self.run(move || {
            // Created on first use, which costs one extra hash. Do it for every user, so that the
            // first login after a restart does not reveal an unknown one.
            let decoy = decoy_password_hash();
            let matches = verify_password(&password, hash.as_deref().unwrap_or(decoy));
            matches && hash.is_some()
        })
        .await
    }

    /// Every later call fails, for tests
    pub fn close(&self) {
        self.slots.close();
    }

    async fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, String> {
        let slot = Arc::clone(&self.slots)
            .acquire_owned()
            .await
            .map_err(|e| format!("password worker closed: {}", e))?;
        tokio::task::spawn_blocking(move || {
            // Released here: the work goes on even if the request that waits for it is dropped.
            let _slot = slot;
            work()
        })
        .await
        .map_err(|e| format!("password worker failed: {}", e))
    }
}

impl Default for PasswordWorker {
    fn default() -> Self {
        Self::new()
    }
}
