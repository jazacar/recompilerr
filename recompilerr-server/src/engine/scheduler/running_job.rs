use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use tokio::sync::{Mutex, MutexGuard, OwnedRwLockReadGuard, RwLock};
use tokio_util::sync::CancellationToken;

use crate::engine::builder::build_log::BuildLog;
use crate::engine::scheduler::recomp_scheduler::QueuedJob;
use crate::engine::space::disk_reservation::DiskReservation;

/// A job taken from the queue. Clones refer to the same job, but `request` is a copy.
#[derive(Debug, Clone)]
pub(super) struct RunningJob {
    /// Its `targets` lose the platforms that are already built.
    pub request: QueuedJob,
    /// Asks the job to stop.
    pub cancel: CancellationToken,
    /// Asks only the build to stop: also fires if the disk is almost full.
    pub cancel_build: CancellationToken,
    /// The disk space of the job, or why it can never have enough
    pub space: Arc<Result<DiskReservation, String>>,
    /// Set if every platform was built
    pub finished_all: Arc<AtomicBool>,
    /// Fires once the game has the status that this job leaves.
    pub settled: CancellationToken,
    /// Set if a request that was waiting for this job is cancelled with it.
    waiting_cancelled: Arc<AtomicBool>,
    /// Set once the status of a cancelled job is stored, and its stored job deleted.
    released: Arc<AtomicBool>,
    /// Held while the job saves the game.
    saving: Arc<Mutex<()>>,
    /// Set once the build starts.
    pub full_log: Arc<OnceLock<Arc<BuildLog>>>,
    work: Arc<RwLock<()>>,
    /// The package that the job is uploading
    package: Arc<std::sync::Mutex<Option<String>>>,
}

impl RunningJob {
    pub fn new(request: QueuedJob, space: Result<DiskReservation, String>) -> Self {
        let cancel = CancellationToken::new();
        let cancel_build = cancel.child_token();
        if let Ok(space) = &space {
            space.stop_with(cancel_build.clone());
        }
        Self {
            request,
            cancel,
            cancel_build,
            space: Arc::new(space),
            finished_all: Arc::default(),
            settled: CancellationToken::new(),
            waiting_cancelled: Arc::default(),
            released: Arc::default(),
            saving: Arc::default(),
            full_log: Arc::default(),
            work: Arc::default(),
            package: Arc::default(),
        }
    }

    /// For tasks that must reach their end even if the job is cancelled: keep the result until then.
    pub fn hold(&self) -> Option<OwnedRwLockReadGuard<()>> {
        Arc::clone(&self.work).try_read_owned().ok()
    }

    pub fn set_package(&self, id: Option<String>) {
        *self.package.lock().unwrap() = id;
    }

    pub fn take_package(&self) -> Option<String> {
        self.package.lock().unwrap().take()
    }

    /// Why the build was stopped, if its disk was almost full.
    pub fn stop_reason(&self) -> Option<String> {
        self.space.as_ref().as_ref().ok()?.stop_reason()
    }

    /// Waits until every `hold` is released.
    pub async fn wait_for_work(&self) {
        let _all = self.work.write().await;
    }

    pub fn cancel(&self, with_waiting: bool) {
        self.waiting_cancelled.fetch_or(with_waiting, Ordering::SeqCst);
        self.cancel.cancel();
    }

    /// Needed to save a status of the job. Returns `None` if it is cancelled. Never wait for the
    /// `owners` lock while holding it.
    pub async fn start_saving(&self) -> Option<MutexGuard<'_, ()>> {
        let saving = self.saving.lock().await;
        (!self.cancel.is_cancelled()).then_some(saving)
    }

    /// Waits for the save in progress. A cancelled job does not start another one.
    pub async fn wait_for_saves(&self) {
        let _saved = self.saving.lock().await;
    }

    pub fn is_waiting_cancelled(&self) -> bool {
        self.waiting_cancelled.load(Ordering::SeqCst)
    }

    pub fn set_released(&self) {
        self.released.store(true, Ordering::SeqCst);
        self.settled.cancel();
    }

    pub fn is_released(&self) -> bool {
        self.released.load(Ordering::SeqCst)
    }
}
