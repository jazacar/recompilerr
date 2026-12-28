//! Watches the disks during builds, because a build can need more than expected. It reads only the
//! free space. The folder of a build is read when its disk has lost space, and rarely without that,
//! because it takes long. Uploads and imports are not watched: they reserve the size of their file,
//! and cannot grow without asking.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use tokio::time::Instant;

use crate::config::GIB;
use crate::engine::space::disk_place::DiskPlace;
use crate::engine::space::disk_state::DiskState;
use crate::engine::space::space_ledger::{BuildEntry, LedgerEntry};
use crate::engine::space::space_manager::{free_bytes_of, SpaceManager};
use crate::util::app_logger;
use crate::util::gigabytes::gigabytes;

const CHECK_EVERY: Duration = Duration::from_secs(10);
const CHECK_LOW_EVERY: Duration = Duration::from_secs(3);
/// Caches are deleted before the free space is really low.
const EARLY_BYTES: u64 = 2 * GIB;
/// Low readings in a row before a build is stopped
const LOW_READINGS: u32 = 3;
/// Below this part of the minimum there is no time for more readings.
const CRITICAL_PART: u64 = 4;
/// A build that was stopped needs a moment to end and free its space.
const STOP_WAIT: Duration = Duration::from_secs(60);
const READ_FOLDER_EVERY: Duration = Duration::from_secs(5 * 60);
/// Before stopping a build, if the last read is older than this
const READ_AGAIN: Duration = Duration::from_secs(60);
/// A disk that lost this much since the last read of a build may have a larger folder of it.
const READ_FOLDER_LOSS: u64 = GIB / 2;
/// Reading the folder of a build takes at most 1/20 of the time.
const READ_FOLDER_REST: u32 = 20;
const MIN_FOLDER_REST: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(super) struct WatchState {
    /// Low readings in a row of each disk, by its first place
    low_readings: HashMap<DiskPlace, u32>,
    folder_reads: HashMap<u64, FolderReads>,
}

/// When to read the folder of a build.
struct FolderReads {
    /// Also if the disk has not changed
    next: Instant,
    /// Not before, whatever happens
    rest_until: Instant,
    /// The most free bytes of its disk since the last read, so that a build that deletes files and
    /// writes others is read again
    most_free: Option<u64>,
}

impl SpaceManager {
    /// Checks the disks of the running builds once, and returns when to do it again. Do not call it
    /// twice at the same time.
    pub async fn watch_builds(self: &Arc<Self>) -> Duration {
        let mut state = self.watch.lock().await;
        self.read_inputs();
        let builds = self.ledger.builds();
        state.folder_reads.retain(|id, _| builds.iter().any(|(known, _)| known == id));
        if builds.is_empty() {
            state.low_readings.clear();
            return CHECK_EVERY;
        }
        let mut disks = self.disks().await;
        self.read_folders(&mut state, &disks);
        disks.retain(|disk| {
            self.margin(&disk.places) > 0
                && builds.iter().any(|(_, entry)| entry.uses(&disk.places))
        });
        state.low_readings.retain(|place, _| disks.iter().any(|disk| disk.places[0] == *place));
        let mut next = CHECK_EVERY;
        for disk in disks {
            let margin = self.margin(&disk.places);
            if disk.free_bytes >= margin.saturating_add(EARLY_BYTES) {
                state.low_readings.remove(&disk.places[0]);
                continue;
            }
            next = CHECK_LOW_EVERY;
            let free = self.delete_caches_on(&disk, margin.saturating_add(EARLY_BYTES)).await;
            if free >= margin {
                state.low_readings.remove(&disk.places[0]);
                continue;
            }
            let readings = state.low_readings.entry(disk.places[0]).or_default();
            *readings += 1;
            let must_stop = *readings >= LOW_READINGS || free < margin / CRITICAL_PART;
            if must_stop && self.stop_one_build(&disk, free).await {
                state.low_readings.remove(&disk.places[0]);
            }
        }
        next
    }

    /// The runner knows this without reading any folder.
    fn read_inputs(&self) {
        for (id, entry) in self.ledger.builds() {
            let Some(game_id) = entry.build.map(|build| build.game_id) else {
                continue;
            };
            let bytes = self.build_runner.input_bytes(&game_id);
            self.ledger.update(id, |entry| {
                if let Some(build) = &mut entry.build {
                    build.input_bytes = bytes;
                }
            });
        }
    }

    /// Starts to read the folder of a build in the background if it is time.
    fn read_folders(self: &Arc<Self>, state: &mut WatchState, disks: &[DiskState]) {
        let now = Instant::now();
        for (id, entry) in self.ledger.builds() {
            let Some(build) = entry.build else {
                continue;
            };
            let reads = state.folder_reads.entry(id).or_insert(FolderReads {
                next: build.started_at + READ_FOLDER_EVERY,
                rest_until: build.started_at,
                most_free: build.free_at_start,
            });
            let free = free_bytes_of(disks, build.place);
            reads.most_free = reads.most_free.max(free);
            let lost = free.map_or(0, |free| reads.most_free.unwrap_or(0).saturating_sub(free));
            if now < reads.rest_until || (now < reads.next && lost < READ_FOLDER_LOSS) {
                continue;
            }
            reads.most_free = free;
            reads.next = now + READ_FOLDER_EVERY; // both are set again when it ends
            reads.rest_until = reads.next;
            let space = Arc::clone(self);
            tokio::spawn(async move {
                let started = Instant::now();
                space.read_build(id, &build.game_id).await;
                let rest = started.elapsed() * READ_FOLDER_REST;
                let mut state = space.watch.lock().await;
                if let Some(reads) = state.folder_reads.get_mut(&id) {
                    reads.next = Instant::now() + rest.max(READ_FOLDER_EVERY);
                    reads.rest_until = Instant::now() + rest.max(MIN_FOLDER_REST);
                }
            });
        }
    }

    /// Deletes idle caches of a disk until it has `wanted` bytes. Returns its free bytes.
    async fn delete_caches_on(&self, disk: &DiskState, wanted: u64) -> u64 {
        let mut free = disk.free_bytes;
        for cache in self.idle_caches(None, &HashSet::new(), false).await {
            if free >= wanted {
                break;
            }
            if !cache.can_delete || cache.bytes_on(&disk.places) == 0 {
                continue;
            }
            if self.delete_cache(&cache).await == Some(true) {
                free = self.free_on(disk).await.unwrap_or(free);
            }
        }
        free
    }

    async fn free_on(&self, disk: &DiskState) -> Option<u64> {
        let place = disk.places[0];
        let disks = self.disks().await;
        disks.iter().find(|disk| disk.places.contains(&place)).map(|disk| disk.free_bytes)
    }

    /// Stops the build that has used the most over its estimate. Only one with files on this disk
    /// that go away with it, or stopping it would not free anything. Returns whether one was stopped.
    async fn stop_one_build(&self, disk: &DiskState, free: u64) -> bool {
        let places = disk.places.as_slice();
        let is_ending = |build: &BuildEntry| {
            build.stopped_at.is_some_and(|at| at.elapsed() < STOP_WAIT)
        };
        let mut builds = self.ledger.builds();
        builds.retain(|(_, entry)| entry.temporary_on(places) > 0);
        if builds.iter().filter_map(|(_, entry)| entry.build.as_ref()).any(is_ending) {
            return false;
        }

        for (id, entry) in self.ledger.builds() {
            let is_old = |build: &BuildEntry| {
                places.contains(&build.place)
                    && build.stop_reason.is_none()
                    && build.read_at.is_none_or(|at| at.elapsed() >= READ_AGAIN)
            };
            if let Some(build) = entry.build.filter(is_old) {
                self.read_build(id, &build.game_id).await;
            }
        }
        let mut builds = self.ledger.builds();
        builds.retain(|(_, entry)| {
            entry.build.as_ref().is_some_and(|build| build.stop_reason.is_none())
                && entry.temporary_on(places) > 0
        });
        let over_estimate = |entry: &LedgerEntry| {
            let used = entry.temporary_on(places);
            (used.saturating_sub(entry.plan.need_on(places)), used)
        };
        let chosen = builds.iter().max_by_key(|(_, entry)| over_estimate(entry));
        let Some((id, entry)) = chosen else {
            return false;
        };
        let largest = places.iter().max_by_key(|place| entry.temporary_on(&[**place]));
        let reason = format!(
            "The build was stopped because the disk of the {} was almost full: {} free, and the server \
             keeps at least {}. Free up space and try again.",
            largest.unwrap_or(&places[0]).name(),
            gigabytes(free),
            gigabytes(self.margin(places))
        );
        app_logger::warn("SpaceManager::stop_one_build", &format!("{}: {}", entry.holder, reason));
        self.ledger.update(*id, |entry| entry.stop_build(places, reason));
        true
    }
}
