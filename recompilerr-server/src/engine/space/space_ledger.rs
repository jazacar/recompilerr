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
/// reading the disks: what is written in between then counts twice, and whoever asks waits. After
/// other changes the snapshot is wrong, so ask the ledger before using the result: `needs_more_than`
/// to accept a request, and `needs_less_than` to refuse it.
#[derive(Clone, Default)]
pub(super) struct LedgerState {
    next_id: u64,
    /// Changes that need more space than before. Bytes that are only written are not one.
    increases: u64,
    /// Changes that free space, or that make it possible later
    decreases: u64,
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
    /// Bytes of its folder when it was last read, or `None` if it was not measured yet. Reading it
    /// takes too long to do it for each request. So what the build deletes counts as free, and not as
    /// something that it can write again, until the next read: the watch is there for that.
    pub folder_bytes: Option<u64>,
    /// The most of all its reads
    pub peak_bytes: u64,
    pub started_at: Instant,
    /// Free bytes of its disk when it started, or `None` if they cannot be read
    pub free_at_start: Option<u64>,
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
        self.freed.notify_one();
    }

    /// For the space of a cache, which is not in the ledger. Call it once the files are deleted and
    /// before the size of the cache is forgotten, or nobody notices a refusal that saw neither.
    pub fn mark_cache_deleted(&self) {
        self.state().decreases += 1;
    }

    /// Whether something reserved, or has to write again, more than the snapshot says.
    pub fn needs_more_than(&self, snapshot: &LedgerState) -> bool {
        self.state().increases != snapshot.increases
    }

    /// Whether something needs less than the snapshot says, or gives back more at its end.
    pub fn needs_less_than(&self, snapshot: &LedgerState) -> bool {
        self.state().decreases != snapshot.decreases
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
        state.note_change(None, Some(EntryNeeds::of(&entry)));
        state.next_id += 1;
        let id = state.next_id;
        state.entries.insert(id, entry);
        id
    }

    pub fn remove(&self, id: u64) {
        let removed = {
            let mut state = self.state();
            let removed = state.entries.remove(&id);
            if let Some(entry) = &removed {
                state.note_change(Some(EntryNeeds::of(entry)), None);
            }
            removed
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
            let before = EntryNeeds::of(entry);
            change(entry);
            let after = EntryNeeds::of(entry);
            state.note_change(Some(before), Some(after));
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
        let needs = |plan: &SpacePlan| DiskPlace::ALL.map(|place| plan.need_on(&[place]));
        let after = needs(&build.plan);
        let previous = state.waiting.insert(game_id.to_string(), build);
        // The same build asks again all the time: that is not a change
        let before = previous.as_ref().map_or(Default::default(), |build| needs(&build.plan));
        state.increases += u64::from(is_any_larger(&after, &before));
        state.decreases += u64::from(is_any_larger(&before, &after));
        previous.is_none_or(|previous| previous.reason != reason)
    }

    /// Returns the games that it forgets.
    pub fn retain_waiting(&self, keep: impl Fn(&str) -> bool) -> Vec<String> {
        let mut state = self.state();
        let removed: Vec<String> =
            state.waiting.extract_if(|game_id, _| !keep(game_id)).map(|(id, _)| id).collect();
        state.decreases += u64::from(!removed.is_empty());
        removed
    }
}

/// What an entry means for the others, in each place.
#[derive(Default)]
struct EntryNeeds {
    planned: [u64; DiskPlace::ALL.len()],
    unwritten: [u64; DiskPlace::ALL.len()],
    returned: [u64; DiskPlace::ALL.len()],
}

impl EntryNeeds {
    fn of(entry: &LedgerEntry) -> Self {
        Self {
            planned: DiskPlace::ALL.map(|place| entry.plan.need_on(&[place])),
            unwritten: DiskPlace::ALL.map(|place| entry.unwritten_on(&[place])),
            returned: DiskPlace::ALL.map(|place| entry.returned_on(&[place])),
        }
    }
}

fn is_any_larger(left: &[u64], right: &[u64]) -> bool {
    left.iter().zip(right).any(|(left, right)| left > right)
}

impl LedgerState {
    fn note_change(&mut self, before: Option<EntryNeeds>, after: Option<EntryNeeds>) {
        let is_removed = after.is_none();
        let (before, after) = (before.unwrap_or_default(), after.unwrap_or_default());
        if is_any_larger(&after.unwritten, &before.unwritten) {
            self.increases += 1;
        }
        if is_removed
            || is_any_larger(&before.planned, &after.planned)
            || is_any_larger(&after.returned, &before.returned)
        {
            self.decreases += 1;
        }
    }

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

    /// Whether a running build uses these places.
    pub fn has_build_on(&self, places: &[DiskPlace], own: Option<u64>) -> bool {
        let mut others = self.entries.iter().filter(|(id, _)| Some(**id) != own);
        others.any(|(_, entry)| entry.build.is_some() && entry.uses(places))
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
