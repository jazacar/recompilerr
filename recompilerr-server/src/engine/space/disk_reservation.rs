use std::sync::Arc;

use tokio_util::sync::CancellationToken;

use crate::engine::space::disk_place::DiskPlace;
use crate::engine::space::space_ledger::SpaceLedger;
use crate::engine::space::unfinished_file::UnfinishedFile;
use crate::util::file_progress::FileProgress;

/// Disk space that nobody else can use. It ends with `release`, or when it is dropped: that must be
/// after deleting the files, or once they are in their final place.
pub struct DiskReservation {
    ledger: Arc<SpaceLedger>,
    id: u64,
    notes: Vec<String>,
    warning: Option<String>,
}

impl DiskReservation {
    pub(super) fn new(
        ledger: Arc<SpaceLedger>,
        id: u64,
        notes: Vec<String>,
        warning: Option<String>,
    ) -> Self {
        Self { ledger, id, notes, warning }
    }

    pub(super) fn id(&self) -> u64 {
        self.id
    }

    /// What was done to make room, for the log of a build.
    pub fn notes(&self) -> &[String] {
        &self.notes
    }

    /// Set if the space may not be enough.
    pub fn warning(&self) -> Option<&str> {
        self.warning.as_deref()
    }

    /// Bytes of the task that are already in this place, so they are no longer free space. Without
    /// this they count twice, and other tasks wait for longer than needed.
    pub fn set_written(&self, place: DiskPlace, bytes: u64) {
        self.ledger.update(self.id, |entry| entry.written.set(place, bytes));
    }

    /// For a file that a build writes outside its folder, one at a time. When it ends, drop the
    /// result before telling its size with `set_written`, or its bytes count twice.
    pub fn start_file(&self, place: DiskPlace) -> UnfinishedFile {
        let progress = FileProgress::default();
        self.ledger.update(self.id, |entry| {
            if entry.build.as_ref().is_some_and(|build| build.stop_reason.is_some()) {
                progress.stop();
            }
            entry.unfinished = Some((place, progress.clone()));
        });
        UnfinishedFile::new(Arc::clone(&self.ledger), self.id, progress)
    }

    /// Frees what only the first step of the plan needed. `written` is what the task keeps in this
    /// place for the next one.
    pub fn finish_step(&self, place: DiskPlace, written: u64) {
        self.ledger.update(self.id, |entry| {
            entry.plan.finish_step();
            entry.written.set(place, written);
        });
        self.ledger.notify_freed();
    }

    /// Sets what stops a build if its disk is almost full.
    pub fn stop_with(&self, token: CancellationToken) {
        self.ledger.update(self.id, |entry| {
            let Some(build) = &mut entry.build else {
                return;
            };
            if build.stop_reason.is_some() {
                token.cancel();
            }
            build.stop = token;
        });
    }

    pub fn stop_reason(&self) -> Option<String> {
        self.ledger.get(self.id)?.build?.stop_reason
    }

    pub fn release(&self) {
        self.ledger.remove(self.id);
    }
}

impl Drop for DiskReservation {
    fn drop(&mut self) {
        self.release();
    }
}

impl std::fmt::Debug for DiskReservation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiskReservation").field("id", &self.id).finish()
    }
}
