//! Watches the disks during builds, because a build can need more than expected. It reads only the
//! free space; the folders of the builds are read rarely, because that takes long.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use tokio::time::Instant;

use crate::config::GIB;
use crate::engine::space::disk_place::DiskPlace;
use crate::engine::space::disk_state::DiskState;
use crate::engine::space::space_ledger::{BuildEntry, LedgerEntry};
use crate::engine::space::space_manager::{SpaceManager, NO_CACHE_BYTES};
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
/// Reading the folders takes at most 1/20 of the time.
const READ_FOLDER_REST: u32 = 20;

#[derive(Default)]
pub(super) struct WatchState {
    /// Low readings in a row of each disk, by its first place
    low_readings: HashMap<DiskPlace, u32>,
    stopped_at: Option<Instant>,
    next_folder_read: HashMap<u64, Instant>,
}

impl SpaceManager {
    /// Checks the disks of the running builds once, and returns when to do it again. Do not call it
    /// twice at the same time.
    pub async fn watch_builds(self: &Arc<Self>) -> Duration {
        let mut state = self.watch.lock().await;
        let builds = self.ledger.builds();
        state.next_folder_read.retain(|id, _| builds.iter().any(|(known, _)| known == id));
        if builds.is_empty() {
            state.low_readings.clear();
            return CHECK_EVERY;
        }
        self.read_folders(&mut state);

        let is_watched = |disk: &DiskState| {
            let used = builds.iter().filter_map(|(_, entry)| entry.build.as_ref());
            self.margin(&disk.places) > 0
                && used.into_iter().any(|build| disk.places.contains(&build.place))
        };
        let mut next = CHECK_EVERY;
        for disk in self.disks().await.into_iter().filter(is_watched) {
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
            if *readings >= LOW_READINGS || free < margin / CRITICAL_PART {
                self.stop_one_build(&mut state, &disk, free).await;
            }
        }
        next
    }

    /// Starts to read the folder of a build in the background if it is time.
    fn read_folders(self: &Arc<Self>, state: &mut WatchState) {
        let now = Instant::now();
        for (id, entry) in self.ledger.builds() {
            let Some(build) = entry.build else {
                continue;
            };
            let next = state
                .next_folder_read
                .entry(id)
                .or_insert(build.started_at + READ_FOLDER_EVERY);
            if now < *next {
                continue;
            }
            *next = now + READ_FOLDER_EVERY; // set again when it ends
            let space = Arc::clone(self);
            tokio::spawn(async move {
                let started = Instant::now();
                space.read_build(id, &build.game_id).await;
                let rest = (started.elapsed() * READ_FOLDER_REST).max(READ_FOLDER_EVERY);
                let mut state = space.watch.lock().await;
                if let Some(next) = state.next_folder_read.get_mut(&id) {
                    *next = Instant::now() + rest;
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
            if !cache.can_delete || cache.bytes.sum_on(&disk.places) < NO_CACHE_BYTES {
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

    /// Stops the build that has used the most over its estimate. Only one that has written to this
    /// disk, or stopping it would not free anything.
    async fn stop_one_build(&self, state: &mut WatchState, disk: &DiskState, free: u64) {
        if state.stopped_at.is_some_and(|at| at.elapsed() < STOP_WAIT) {
            return;
        }
        let on_disk = |build: &BuildEntry| {
            disk.places.contains(&build.place) && build.stop_reason.is_none()
        };
        for (id, entry) in self.ledger.builds() {
            let is_old = |build: &BuildEntry| {
                build.read_at.is_none_or(|at| at.elapsed() >= READ_AGAIN)
            };
            if let Some(build) = entry.build.filter(|build| on_disk(build) && is_old(build)) {
                self.read_build(id, &build.game_id).await;
            }
        }
        let mut builds = self.ledger.builds();
        builds.retain(|(_, entry)| {
            entry.build.as_ref().is_some_and(|build| on_disk(build) && build.growth() > 0)
        });
        let over_estimate = |entry: &LedgerEntry| {
            let growth = entry.build.as_ref().map_or(0, |build| build.growth());
            let reserved = entry.plan.need_on(&disk.places);
            (growth.saturating_sub(reserved), growth)
        };
        let chosen = builds.iter().max_by_key(|(_, entry)| over_estimate(entry));
        let Some((id, entry)) = chosen else {
            return;
        };
        let place = entry.build.as_ref().map_or(disk.places[0], |build| build.place);
        let reason = format!(
            "The build was stopped because the disk of the {} was almost full: {} free, and the server \
             keeps at least {}. Free up space and try again.",
            place.name(),
            gigabytes(free),
            gigabytes(self.margin(&disk.places))
        );
        app_logger::warn("SpaceManager::stop_one_build", &format!("{}: {}", entry.holder, reason));
        state.stopped_at = Some(Instant::now());
        self.ledger.update(*id, |entry| {
            if let Some(build) = &mut entry.build {
                build.stop_reason = Some(reason);
                build.stop.cancel();
            }
        });
    }
}
