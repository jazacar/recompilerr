//! Who has or waits for disk space. It only keeps numbers: `SpaceManager` compares them with the
//! disks. Its lock is never held while waiting for another one.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};

use tokio::sync::Notify;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::engine::space::disk_place::DiskPlace;
use crate::engine::space::disk_state::DiskState;
use crate::engine::space::place_bytes::PlaceBytes;
use crate::engine::space::space_holder::SpaceHolder;
use crate::engine::space::space_plan::SpacePlan;
use crate::util::file_progress::FileProgress;

#[derive(Default)]
pub(super) struct SpaceLedger {
    state: Mutex<LedgerState>,
    /// Told when space may have been freed. Its only consumer is the loop of the queue.
    freed: Arc<Notify>,
}

/// The numbers at one moment. To compare them with the disks, take a `SpaceLedger::snapshot` before
/// reading the disks: what is written or deleted in between then counts twice, and whoever asks
/// waits. The other way round it would not count at all.
#[derive(Clone, Default)]
pub(super) struct LedgerState {
    next_id: u64,
    /// Grows with every change that can move bytes between the ledger, the caches and the disks
    changes: u64,
    entries: HashMap<u64, LedgerEntry>,
    /// Queued builds without space, by game
    waiting: HashMap<String, WaitingBuild>,
}

#[derive(Debug, Clone)]
pub(super) struct LedgerEntry {
    pub holder: SpaceHolder,
    pub plan: SpacePlan,
    /// Told by the holder
    pub written: PlaceBytes,
    /// The file that a build is writing now outside its folder
    pub unfinished: Option<(DiskPlace, FileProgress)>,
    pub build: Option<BuildEntry>,
}

#[derive(Debug, Clone)]
pub(super) struct BuildEntry {
    pub game_id: String,
    pub place: DiskPlace,
    /// Bytes of the copies for the build worker, as far as they are written
    pub input_bytes: u64,
    /// Bytes of its folder when it started
    pub cache_bytes: u64,
    /// Bytes of its folder now, or `None` if it was not measured yet
    pub folder_bytes: Option<u64>,
    pub peak_bytes: u64,
    pub started_at: Instant,
    pub read_at: Option<Instant>,
    /// Cancelled when the build has to stop
    pub stop: CancellationToken,
    pub stop_reason: Option<String>,
    pub stopped_at: Option<Instant>,
}

#[derive(Debug, Clone)]
struct WaitingBuild {
    title: String,
    plan: SpacePlan,
    /// What it waits for, to tell it only when it changes
    reason: String,
}

/// What a disk lacks for a request.
#[derive(Debug, Clone)]
pub(super) struct Shortage {
    pub disk: DiskState,
    pub needed_bytes: u64,
    pub missing_bytes: u64,
}

/// Which waiting builds go before a request.
#[derive(Clone, Copy)]
pub(super) enum GoFirst<'a> {
    All,
    Only(&'a HashSet<String>),
    Nobody,
}

impl GoFirst<'_> {
    fn includes(&self, game_id: &str) -> bool {
        match self {
            Self::All => true,
            Self::Only(games) => games.contains(game_id),
            Self::Nobody => false,
        }
    }
}

impl BuildEntry {
    pub fn growth(&self) -> u64 {
        self.folder_bytes.unwrap_or(0).saturating_sub(self.cache_bytes)
    }

    fn written_on(&self, places: &[DiskPlace]) -> u64 {
        if places.contains(&self.place) {
            self.growth().saturating_add(self.input_bytes)
        } else {
            0
        }
    }
}

impl LedgerEntry {
    pub fn written_on(&self, places: &[DiskPlace]) -> u64 {
        let build = self.build.as_ref().map_or(0, |build| build.written_on(places));
        let unfinished = self.unfinished.as_ref().filter(|(place, _)| places.contains(place));
        let unfinished = unfinished.map_or(0, |(_, file)| file.written());
        self.written.sum_on(places).saturating_add(build).saturating_add(unfinished)
    }

    /// What goes away if the build is stopped: all that it has written but its finished packages.
    pub fn temporary_on(&self, places: &[DiskPlace]) -> u64 {
        let packages = PlaceBytes::of(DiskPlace::Builds, self.written.get(DiskPlace::Builds));
        self.written_on(places).saturating_sub(packages.sum_on(places))
    }

    pub fn uses(&self, places: &[DiskPlace]) -> bool {
        self.plan.need_on(places) > 0 || self.written_on(places) > 0
    }

    /// Stops the build because the disk of these places is almost full. A file that it is writing
    /// to another disk goes on: it can be the package of a build that has just finished.
    pub fn stop_build(&mut self, places: &[DiskPlace], reason: String) {
        let Some(build) = &mut self.build else {
            return;
        };
        build.stop_reason = Some(reason);
        build.stopped_at = Some(Instant::now());
        build.stop.cancel();
        if let Some((_, file)) = self.unfinished.as_ref().filter(|(place, _)| places.contains(place)) {
            file.stop();
        }
    }

    pub fn unwritten_on(&self, places: &[DiskPlace]) -> u64 {
        self.plan.need_on(places).saturating_sub(self.written_on(places))
    }

    /// Space that can come back at the end. All that it may have written, because what a build
    /// writes is not measured all the time. If a file stays instead, whoever waits for its space
    /// finds out when this ends.
    fn returned_on(&self, places: &[DiskPlace]) -> u64 {
        self.plan.need_on(places).max(self.written_on(places))
    }
}

impl SpaceLedger {
    fn state(&self) -> MutexGuard<'_, LedgerState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn freed(&self) -> Arc<Notify> {
        Arc::clone(&self.freed)
    }

    pub fn notify_freed(&self) {
        self.mark_changed();
        self.freed.notify_one();
    }

    /// Call it after deleting a cache and before its size changes, so that a refusal that saw the
    /// new size with the old free space is noticed.
    pub fn mark_changed(&self) {
        self.state().changes += 1;
    }

    pub fn has_changed_since(&self, snapshot: &LedgerState) -> bool {
        self.state().changes != snapshot.changes
    }

    pub fn snapshot(&self) -> LedgerState {
        let mut snapshot = self.state().clone();
        for entry in snapshot.entries.values_mut() {
            if let Some((_, file)) = &mut entry.unfinished {
                // Not the one that still grows
                let written = file.written();
                *file = FileProgress::default();
                file.set_written(written);
            }
        }
        snapshot
    }

    pub fn add(&self, entry: LedgerEntry) -> u64 {
        let mut state = self.state();
        if let Some(build) = &entry.build {
            state.waiting.remove(&build.game_id);
        }
        state.next_id += 1;
        state.changes += 1;
        let id = state.next_id;
        state.entries.insert(id, entry);
        id
    }

    pub fn remove(&self, id: u64) {
        let removed = {
            let mut state = self.state();
            state.changes += 1;
            state.entries.remove(&id)
        };
        if removed.is_some() {
            self.notify_freed();
        }
    }

    pub fn get(&self, id: u64) -> Option<LedgerEntry> {
        self.state().entries.get(&id).cloned()
    }

    /// Nothing happens if the entry was removed.
    pub fn update(&self, id: u64, change: impl FnOnce(&mut LedgerEntry)) {
        let mut state = self.state();
        if let Some(entry) = state.entries.get_mut(&id) {
            change(entry);
            state.changes += 1;
        }
    }

    pub fn builds(&self) -> Vec<(u64, LedgerEntry)> {
        let state = self.state();
        let builds = state.entries.iter().filter(|(_, entry)| entry.build.is_some());
        builds.map(|(id, entry)| (*id, entry.clone())).collect()
    }

    /// Adds or updates a build that waits. Returns whether it waits for something else than before.
    pub fn set_waiting(&self, game_id: &str, title: &str, plan: SpacePlan, reason: String) -> bool {
        let build = WaitingBuild { title: title.to_string(), plan, reason };
        let mut state = self.state();
        let reason = build.reason.clone();
        let previous = state.waiting.insert(game_id.to_string(), build);
        previous.is_none_or(|previous| previous.reason != reason)
    }

    /// Returns the games that it forgets.
    pub fn retain_waiting(&self, keep: impl Fn(&str) -> bool) -> Vec<String> {
        let mut state = self.state();
        state.waiting.extract_if(|game_id, _| !keep(game_id)).map(|(game_id, _)| game_id).collect()
    }
}

impl LedgerState {
    pub fn get(&self, id: u64) -> Option<&LedgerEntry> {
        self.entries.get(&id)
    }

    /// The disks where `plan` does not fit. Disks that it does not use never stop it.
    /// `own` is the entry that `plan` replaces.
    pub fn shortages(
        &self,
        disks: &[DiskState],
        margin: impl Fn(&[DiskPlace]) -> u64,
        plan: &SpacePlan,
        own: Option<u64>,
        first: GoFirst<'_>,
    ) -> Vec<Shortage> {
        let mut shortages = Vec::new();
        for disk in disks {
            let places = disk.places.as_slice();
            let written = own
                .and_then(|id| self.entries.get(&id))
                .map_or(0, |entry| entry.written_on(places));
            let needed = plan.need_on(places).saturating_sub(written);
            if needed == 0 {
                continue;
            }
            let others = self.entries.iter().filter(|(id, _)| Some(**id) != own);
            let reserved = sum(others.map(|(_, entry)| entry.unwritten_on(places)));
            let ahead = self.waiting.iter().filter(|(game_id, _)| first.includes(game_id));
            let claimed = sum(ahead.map(|(_, build)| build.plan.need_on(places)));
            let taken = sum([margin(places), reserved, claimed, needed].into_iter());
            if taken > disk.free_bytes {
                shortages.push(Shortage {
                    disk: disk.clone(),
                    needed_bytes: plan.need_on(places),
                    missing_bytes: taken - disk.free_bytes,
                });
            }
        }
        shortages
    }

    /// Bytes that come back on a disk when all other work ends.
    pub fn returned(&self, places: &[DiskPlace], own: Option<u64>) -> u64 {
        let others = self.entries.iter().filter(|(id, _)| Some(**id) != own);
        sum(others.map(|(_, entry)| entry.returned_on(places)))
    }

    /// Who uses these places, with the bytes of each one. The largest goes first.
    pub fn holders(&self, places: &[DiskPlace], own: Option<u64>) -> Vec<(String, u64)> {
        let mut holders: Vec<(String, u64)> = self
            .entries
            .iter()
            .filter(|(id, _)| Some(**id) != own)
            .map(|(_, entry)| (entry.holder.to_string(), entry.returned_on(places)))
            .filter(|(_, bytes)| *bytes > 0)
            .collect();
        holders.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        holders
    }

    /// Title of a build that waits for space in these places, if it goes first.
    pub fn waiting_title(&self, places: &[DiskPlace], first: GoFirst<'_>) -> Option<String> {
        let mut waiting: Vec<&String> = self
            .waiting
            .iter()
            .filter(|(game_id, build)| first.includes(game_id) && build.plan.need_on(places) > 0)
            .map(|(_, build)| &build.title)
            .collect();
        waiting.sort();
        waiting.first().map(|title| title.to_string())
    }
}

fn sum(values: impl Iterator<Item = u64>) -> u64 {
    values.fold(0, u64::saturating_add)
}
