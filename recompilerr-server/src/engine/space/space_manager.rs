//! Decides who can use the disks, and deletes build caches when somebody needs their space.
//!
//! Lock order: the work lock of the game that asks, then `planning`, and other work locks only with
//! `try_lock`. The locks of the ledger and of the cache sizes are held only to read or change them.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use tokio::sync::{Mutex, Notify};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::config::ServerConfig;
use crate::data::model::game::Game;
use crate::data::model::game_disk_usage::GameDiskUsage;
use crate::data::repo::disk_usage_repository::DiskUsageRepository;
use crate::data::repo::game_repository::GameRepository;
use crate::engine::builder::build_runner::BuildRunner;
use crate::engine::builder::work_cleaner;
use crate::engine::scheduler::work_locks::{WorkLock, WorkLocks};
use crate::engine::space::cache_sizes::CacheSizes;
use crate::engine::space::disk_meter::DiskMeter;
use crate::engine::space::disk_place::DiskPlace;
use crate::engine::space::disk_probe::DiskProbe;
use crate::engine::space::disk_reservation::DiskReservation;
use crate::engine::space::disk_state::DiskState;
use crate::engine::space::place_bytes::PlaceBytes;
use crate::engine::space::space_holder::SpaceHolder;
use crate::engine::space::space_ledger::{
    BuildEntry, GoFirst, LedgerEntry, LedgerState, Shortage, SpaceLedger,
};
use crate::engine::space::space_plan::SpacePlan;
use crate::engine::space::space_refusal::{RefusalReason, SpaceRefusal};
use crate::engine::space::space_request::SpaceRequest;
use crate::engine::space::space_watch::WatchState;
use crate::util::app_logger;
use crate::util::gigabytes::{gigabytes, gigabytes_rounded_up};

/// Some file systems free the space of deleted files a moment later.
const FREED_SPACE_WAIT: Duration = Duration::from_secs(2);
const FREED_SPACE_CHECK: Duration = Duration::from_millis(100);
/// Times that a request is compared again because something changed meanwhile.
const MAX_COMPARISONS_AGAIN: u32 = 3;
/// A folder with less than this has no cache, only empty folders.
const NO_CACHE_BYTES: u64 = 16 * 1024 * 1024;
/// A build whose size is a guess waits for files that free at least this part of it, even if that is
/// not enough. Less than that is nothing compared with the error of the guess.
const WORTH_WAITING_PART: u64 = 10;

pub struct SpaceManager {
    config: Arc<ServerConfig>,
    game_repo: Arc<dyn GameRepository>,
    usage_repo: Arc<dyn DiskUsageRepository>,
    pub(super) build_runner: Arc<dyn BuildRunner>,
    work_locks: Arc<WorkLocks>,
    meter: Arc<dyn DiskMeter>,
    probe: DiskProbe,
    pub(super) ledger: Arc<SpaceLedger>,
    pub(super) caches: Arc<CacheSizes>,
    has_read_caches: AtomicBool,
    /// Held while a request is compared with the disks, so that two never count on the same bytes.
    planning: Mutex<()>,
    pub(super) watch: Mutex<WatchState>,
}

impl std::fmt::Debug for SpaceManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SpaceManager").finish_non_exhaustive()
    }
}

/// The folder of a game that is not the one that asks for space.
pub(super) struct IdleCache {
    pub game_id: String,
    pub title: String,
    pub bytes: PlaceBytes,
    /// False while something uses it
    pub can_delete: bool,
    last_used: (String, String),
}

impl IdleCache {
    /// Nothing for an almost empty folder, because deleting it makes no room.
    pub fn bytes_on(&self, places: &[DiskPlace]) -> u64 {
        Some(self.bytes.sum_on(places)).filter(|bytes| *bytes >= NO_CACHE_BYTES).unwrap_or(0)
    }
}

/// How a plan can fit.
enum NextStep {
    Fits,
    /// Delete the cache at this index
    Delete(usize),
    /// Delete the cache of the game that asks
    DeleteOwn,
    /// The disks where not even the caches are enough, the worst one first. Never empty.
    Impossible(Vec<Shortage>),
}

/// Plans that are alternatives: with the cache of the game that asks, or deleting it.
struct Options<'a> {
    ledger: &'a LedgerState,
    plan: &'a SpacePlan,
    without_cache: Option<&'a SpacePlan>,
    own_cache: PlaceBytes,
    own_entry: Option<u64>,
    first: GoFirst<'a>,
}

#[derive(Default)]
struct Room {
    notes: Vec<String>,
    warning: Option<String>,
    is_cache_deleted: bool,
}

impl SpaceManager {
    pub fn new(
        config: Arc<ServerConfig>,
        game_repo: Arc<dyn GameRepository>,
        usage_repo: Arc<dyn DiskUsageRepository>,
        build_runner: Arc<dyn BuildRunner>,
        work_locks: Arc<WorkLocks>,
        meter: Arc<dyn DiskMeter>,
    ) -> Self {
        let caches =
            CacheSizes::new(Arc::clone(&config), Arc::clone(&meter), Arc::clone(&build_runner));
        Self {
            probe: DiskProbe::new(Arc::clone(&meter), &config),
            config,
            game_repo,
            usage_repo,
            build_runner,
            work_locks,
            meter,
            ledger: Arc::default(),
            caches: Arc::new(caches),
            has_read_caches: AtomicBool::new(false),
            planning: Mutex::default(),
            watch: Mutex::default(),
        }
    }

    /// Reserves disk space, after deleting the caches of other games if it is needed.
    pub async fn reserve(
        &self,
        request: SpaceRequest<'_>,
    ) -> Result<DiskReservation, SpaceRefusal> {
        let _planning = self.planning.lock().await;
        let room = self.make_room(&request, None).await?;
        let disks = if request.build.is_some() { self.disks().await } else { Vec::new() };
        let build = request.build.as_ref().map(|build| {
            let cache = self.caches.get(build.game_id).unwrap_or_default();
            BuildEntry {
                game_id: build.game_id.to_string(),
                place: build.place,
                input_bytes: 0,
                cache_bytes: cache.get(build.place),
                folder_bytes: None,
                peak_bytes: cache.get(build.place),
                started_at: Instant::now(),
                free_at_start: free_bytes_of(&disks, build.place),
                read_at: None,
                stop: CancellationToken::new(),
                stop_reason: None,
                stopped_at: None,
            }
        });
        let plan = match &request.build {
            Some(build) if room.is_cache_deleted => build.plan_without_cache.clone(),
            _ => request.plan,
        };
        let id = self.ledger.add(LedgerEntry {
            holder: request.holder,
            plan,
            written: PlaceBytes::default(),
            unfinished: None,
            build,
        });
        Ok(DiskReservation::new(Arc::clone(&self.ledger), id, room.notes, room.warning))
    }

    /// Changes the size of a reservation. If it does not fit, the reservation stays as it was.
    pub async fn resize(
        &self,
        reservation: &DiskReservation,
        plan: SpacePlan,
    ) -> Result<(), SpaceRefusal> {
        let _planning = self.planning.lock().await;
        let id = reservation.id();
        let Some(entry) = self.ledger.get(id) else {
            return Ok(());
        };
        let grows = |place: &DiskPlace| plan.need_on(&[*place]) > entry.plan.need_on(&[*place]);
        if DiskPlace::ALL.iter().any(grows) {
            let request = SpaceRequest {
                holder: entry.holder,
                known: plan.clone(),
                plan: plan.clone(),
                build: None,
            };
            self.make_room(&request, Some(id)).await?;
        }
        self.ledger.update(id, |entry| entry.plan = plan);
        self.ledger.notify_freed();
        Ok(())
    }

    /// For a file that already exists and goes away later, such as a package that waits for its
    /// upload. Builds that need its space wait for it. Drop the result after deleting the file.
    pub fn hold_existing(
        &self,
        holder: SpaceHolder,
        place: DiskPlace,
        bytes: u64,
    ) -> DiskReservation {
        let written = PlaceBytes::of(place, bytes);
        let id = self.ledger.add(LedgerEntry {
            holder,
            plan: SpacePlan::single(written),
            written,
            unfinished: None,
            build: None,
        });
        DiskReservation::new(Arc::clone(&self.ledger), id, Vec::new(), None)
    }

    /// Whoever uses or cleans the folder of a game needs its lock.
    pub fn work_locks(&self) -> Arc<WorkLocks> {
        Arc::clone(&self.work_locks)
    }

    /// Told when space may have been freed. Only for the loop of the queue.
    pub fn freed(&self) -> Arc<Notify> {
        self.ledger.freed()
    }

    /// Keeps the space of a queued build from files that come later. Returns whether its reason to
    /// wait has changed.
    pub fn set_waiting(
        &self,
        game: &Game,
        plan: SpacePlan,
        refusal: &SpaceRefusal,
    ) -> bool {
        let holders: Vec<&str> = refusal.holders.iter().map(|(name, _)| name.as_str()).collect();
        let reason = format!("{}: {}", refusal.place.name(), holders.join("; "));
        self.ledger.set_waiting(&game.id, &game.title, plan, reason)
    }

    /// Forgets the builds that no longer wait, and returns their games.
    pub fn retain_waiting(&self, keep: impl Fn(&str) -> bool) -> Vec<String> {
        self.ledger.retain_waiting(keep)
    }

    /// Whether finished uploads can be moved to this folder of ROMs without copying them.
    pub async fn can_move_to(&self, roms_dir: std::path::PathBuf) -> bool {
        let (meter, uploads) = (Arc::clone(&self.meter), self.config.uploads_dir());
        tokio::task::spawn_blocking(move || meter.can_move(&uploads, &roms_dir))
            .await
            .unwrap_or(false)
    }

    pub async fn usage(&self, game_id: &str) -> Option<GameDiskUsage> {
        self.usage_repo.find(game_id).await.unwrap_or_else(|err| {
            app_logger::warn("SpaceManager::usage", &err.to_string());
            None
        })
    }

    pub fn build_place(&self, game_id: &str) -> DiskPlace {
        self.caches.build_place(game_id)
    }

    /// Size of the folder of a game. Needs its work lock if it was never read.
    pub async fn cache_size(&self, game_id: &str) -> PlaceBytes {
        if let Some(bytes) = self.caches.get(game_id) {
            return bytes;
        }
        let bytes = self.caches.read(game_id).await;
        self.caches.set(game_id, bytes);
        bytes
    }

    /// Bytes of all build caches, or `None` until they are read after the server starts.
    pub fn cache_bytes(&self) -> Option<u64> {
        self.has_read_caches.load(Ordering::SeqCst).then(|| self.caches.total())
    }

    /// Reads the size of every cache. It can take minutes, so run it in the background.
    pub async fn read_caches(&self) {
        for game in self.games().await {
            // The job that uses it reads it at its end
            if self.caches.get(&game.id).is_none() && !self.work_locks.is_held(&game.id) {
                let bytes = self.caches.read(&game.id).await;
                self.caches.set_if_unknown(&game.id, bytes);
            }
        }
        self.has_read_caches.store(true, Ordering::SeqCst);
    }

    pub fn forget_game(&self, game_id: &str) {
        self.ledger.mark_cache_deleted();
        self.caches.forget(game_id);
        self.ledger.notify_freed();
    }

    /// Stores what a build used, for the estimate of the next one. Call it when its processes have
    /// ended and before its folder is cleaned. `reads_folder` is false if it must not take long.
    pub async fn record_build(
        &self,
        reservation: &DiskReservation,
        finished_all: bool,
        reads_folder: bool,
    ) {
        let build = || self.ledger.get(reservation.id()).and_then(|entry| entry.build);
        let Some(game_id) = build().map(|build| build.game_id) else {
            return;
        };
        if reads_folder {
            self.read_build(reservation.id(), &game_id).await;
        }
        let Some(build) = build() else {
            return;
        };
        let usage = GameDiskUsage::after_build(
            self.usage(&game_id).await,
            &game_id,
            build.peak_bytes,
            build.cache_bytes < NO_CACHE_BYTES,
            finished_all && reads_folder,
            Utc::now().to_rfc3339(),
        );
        if let Err(err) = self.usage_repo.save(&usage).await {
            app_logger::warn("SpaceManager::record_build", &err.to_string());
        }
    }

    /// Reads the folder of a running build.
    pub(super) async fn read_build(&self, id: u64, game_id: &str) {
        let bytes = self.caches.read(game_id).await;
        self.ledger.update(id, |entry| {
            if let Some(build) = &mut entry.build {
                let folder = bytes.get(build.place);
                build.folder_bytes = Some(folder);
                build.read_at = Some(Instant::now());
                build.peak_bytes = build.peak_bytes.max(folder);
            }
        });
        self.ledger.notify_freed();
    }

    /// Call it when the job of a game has ended and its folder is clean: reads what is left, or
    /// deletes it too.
    pub async fn settle_cache(&self, game_id: &str, lock: &WorkLock, keeps_cache: bool) {
        if keeps_cache {
            let bytes = self.caches.read(game_id).await;
            self.caches.set(game_id, bytes);
        } else if let Err(err) = self.delete_own_cache(game_id, lock).await {
            app_logger::warn("SpaceManager::settle_cache", &err);
        }
    }

    /// Deletes the cache of every game that nothing is using. Their next builds start from zero.
    pub async fn delete_idle_caches(&self) {
        for cache in self.idle_caches(None, &HashSet::new(), true).await {
            if cache.can_delete && cache.bytes.total() >= NO_CACHE_BYTES {
                self.delete_cache(&cache).await;
            }
        }
    }

    pub(super) fn margin(&self, places: &[DiskPlace]) -> u64 {
        let minimum = |place: &DiskPlace| match place {
            DiskPlace::Worker => self.config.worker_min_free_bytes,
            _ => self.config.min_free_bytes,
        };
        places.iter().map(minimum).max().unwrap_or(0)
    }

    pub(super) async fn disks(&self) -> Vec<DiskState> {
        self.probe.disks().await
    }

    async fn games(&self) -> Vec<Game> {
        // Of every storage mode, because all of them share the disk
        self.game_repo.list(None, None, None, None).await.unwrap_or_else(|err| {
            app_logger::warn("SpaceManager::games", &err.to_string());
            Vec::new()
        })
    }

    /// The folders of the other games, from the least to the most recently used. The ones with an
    /// unknown size are read or left out.
    pub(super) async fn idle_caches(
        &self,
        asking: Option<&str>,
        ignored: &HashSet<String>,
        reads_unknown: bool,
    ) -> Vec<IdleCache> {
        let usages = self.usage_repo.list().await.unwrap_or_default();
        let mut caches = Vec::new();
        for game in self.games().await {
            if Some(game.id.as_str()) == asking || ignored.contains(&game.id) {
                continue;
            }
            let is_held = self.work_locks.is_held(&game.id);
            let bytes = match self.caches.get(&game.id) {
                Some(bytes) => bytes,
                None if is_held || !reads_unknown => continue,
                None => {
                    let bytes = self.caches.read(&game.id).await;
                    self.caches.set_if_unknown(&game.id, bytes);
                    bytes
                }
            };
            let used = usages.iter().find(|usage| usage.game_id == game.id);
            let used = used.map(|usage| usage.last_used_at.clone());
            caches.push(IdleCache {
                can_delete: !is_held && !self.build_runner.is_cleaning(&game.id),
                last_used: (
                    used.or(game.latest_build_at).unwrap_or_default(),
                    game.id.clone(), // so that the order is always the same
                ),
                game_id: game.id,
                title: game.title,
                bytes,
            });
        }
        caches.sort_by(|a, b| a.last_used.cmp(&b.last_used));
        caches
    }

    /// Deletes the folder of a game that nothing uses. Returns false if it could not be deleted, or
    /// `None` if a job has just started to use it.
    pub(super) async fn delete_cache(&self, cache: &IdleCache) -> Option<bool> {
        let lock = self.work_locks.try_lock(&cache.game_id)?;
        let before = self.disks().await;
        let (config, runner) = (Arc::clone(&self.config), Arc::clone(&self.build_runner));
        let game_id = cache.game_id.clone();
        // In its own task: if the client that needs the space goes away, the lock must still be
        // held until the end
        let deletion = tokio::spawn(async move {
            let deleted = delete_folders(config, runner, &game_id).await;
            drop(lock);
            deleted
        });
        let deleted = deletion.await.unwrap_or_else(|e| Err(e.to_string()));
        self.ledger.mark_cache_deleted();
        if let Err(err) = deleted {
            app_logger::warn("SpaceManager::delete_cache", &err);
            self.caches.forget(&cache.game_id);
            return Some(false);
        }
        self.caches.set(&cache.game_id, PlaceBytes::default());
        app_logger::info(
            "SpaceManager::delete_cache",
            &format!("deleted the build cache of {} ({})", cache.game_id, gigabytes(cache.bytes.total())),
        );
        self.wait_for_freed_space(&before, cache.bytes.total()).await;
        self.ledger.mark_cache_deleted(); // again, because the disk can tell it only now
        self.ledger.notify_freed();
        Some(true)
    }

    async fn delete_own_cache(&self, game_id: &str, _lock: &WorkLock) -> Result<(), String> {
        let before = self.disks().await;
        let bytes = self.caches.get(game_id).unwrap_or_default().total();
        let (config, runner) = (Arc::clone(&self.config), Arc::clone(&self.build_runner));
        delete_folders(config, runner, game_id).await?;
        self.ledger.mark_cache_deleted();
        self.caches.set(game_id, PlaceBytes::default());
        self.wait_for_freed_space(&before, bytes).await;
        Ok(())
    }

    async fn wait_for_freed_space(&self, before: &[DiskState], deleted_bytes: u64) {
        let free = |disks: &[DiskState]| {
            disks.iter().fold(0u64, |sum, disk| sum.saturating_add(disk.free_bytes))
        };
        let expected = free(before).saturating_add(deleted_bytes / 2);
        let deadline = Instant::now() + FREED_SPACE_WAIT;
        while !before.is_empty()
            && Instant::now() < deadline
            && free(&self.disks().await) < expected
        {
            tokio::time::sleep(FREED_SPACE_CHECK).await;
        }
    }

    /// Deletes caches until the request fits. Nothing is deleted if that is not enough.
    async fn make_room(
        &self,
        request: &SpaceRequest<'_>,
        own_entry: Option<u64>,
    ) -> Result<Room, SpaceRefusal> {
        let mut room = Room::default();
        let mut failed: HashSet<String> = HashSet::new();
        let mut comparisons_again = 0;
        let build = request.build.as_ref();
        let asking = build.map(|build| build.game_id);
        let first = build.map_or(GoFirst::All, |build| GoFirst::Only(build.ahead));
        loop {
            let ledger = self.ledger.snapshot(); // before the disks, see `LedgerState`
            let disks = self.disks().await;
            let deleted = room.is_cache_deleted;
            let (plan, known) = match build {
                Some(build) if deleted => (&build.plan_without_cache, &build.known_without_cache),
                _ => (&request.plan, &request.known),
            };
            // Something changed meanwhile, so what was read does not match. After a few times the
            // answer is to wait, never to accept.
            let mut can_compare_again = || {
                comparisons_again += 1;
                comparisons_again <= MAX_COMPARISONS_AGAIN
            };
            if self.shortages(&ledger, &disks, plan, own_entry, first).is_empty() {
                if !self.ledger.needs_more_than(&ledger) {
                    return Ok(room);
                }
                if can_compare_again() {
                    continue;
                }
                return Err(wait_for_changes(&disks, plan));
            }

            let caches = self.idle_caches(asking, &failed, true).await;
            let own_cache = match asking {
                Some(game_id) if !deleted => self.caches.get(game_id).unwrap_or_default(),
                _ => PlaceBytes::default(),
            };
            let other_build = build.filter(|_| own_cache.total() >= NO_CACHE_BYTES);
            let options = Options {
                ledger: &ledger,
                plan,
                without_cache: other_build.map(|build| &build.plan_without_cache),
                own_cache,
                own_entry,
                first,
            };
            let known_options = Options {
                plan: known,
                without_cache: other_build.map(|build| &build.known_without_cache),
                ..options
            };
            let mut step = self.next_step(&disks, &options, &caches);
            if let NextStep::Impossible(short) = &step {
                let is_guess = known != plan;
                let worth_waiting =
                    short.iter().find(|s| is_guess && is_worth_waiting(&options, &caches, s));
                let shortage = worth_waiting.unwrap_or(&short[0]);
                let has_changed = self.ledger.needs_less_than(&ledger);
                if has_changed && can_compare_again() {
                    continue;
                }
                let mut refusal =
                    self.refuse(&disks, &options, &known_options, &caches, shortage, build.is_none());
                if has_changed {
                    // Something still works, so it is too soon to say that it never fits
                    refusal.reason = match refusal.reason {
                        RefusalReason::NeverFits => RefusalReason::InUse,
                        reason => reason,
                    };
                    return Err(refusal);
                }
                if !is_guess || worth_waiting.is_some() || !refusal.can_fit_later() {
                    return Err(refusal);
                }
                // Nothing else will free enough space, and the size is only a guess: try it
                let missing = shortage.missing_bytes;
                let deletable = sum_on(&caches, &shortage.disk.places);
                room.warning = Some(format!(
                    "Disk space may not be enough: about {} are needed in the {}, and about {} seem to be \
                     missing even without the build caches of other games. The size of this build is a \
                     guess, because no build of this game has finished here, so it is tried anyway.",
                    gigabytes(shortage.needed_bytes),
                    refusal.place.name(),
                    gigabytes_rounded_up(missing.saturating_sub(deletable))
                ));
                step = self.next_step(&disks, &known_options, &caches);
                if let NextStep::Impossible(_) = step {
                    return Err(refusal);
                }
            }
            match step {
                NextStep::Fits if !self.ledger.needs_more_than(&ledger) => return Ok(room),
                NextStep::Fits if can_compare_again() => room.warning = None,
                NextStep::Fits => return Err(wait_for_changes(&disks, plan)),
                NextStep::Impossible(_) => {}
                NextStep::Delete(idx) => {
                    let cache = &caches[idx];
                    match self.delete_cache(cache).await {
                        Some(true) => room.notes.push(format!(
                            "Deleted the build cache of {} ({}) to make room.",
                            cache.title,
                            gigabytes(cache.bytes.total())
                        )),
                        Some(false) => {
                            failed.insert(cache.game_id.clone());
                        }
                        None => {}
                    }
                }
                NextStep::DeleteOwn => {
                    let Some(build) = build else {
                        continue;
                    };
                    room.is_cache_deleted = true;
                    match self.delete_own_cache(build.game_id, build.lock).await {
                        Ok(()) => room.notes.push(format!(
                            "Deleted the build cache of this game ({}) to make room, so this build \
                             starts from zero.",
                            gigabytes(own_cache.total())
                        )),
                        Err(err) => app_logger::warn("SpaceManager::make_room", &err),
                    }
                }
            }
        }
    }

    fn shortages(
        &self,
        ledger: &LedgerState,
        disks: &[DiskState],
        plan: &SpacePlan,
        own_entry: Option<u64>,
        first: GoFirst<'_>,
    ) -> Vec<Shortage> {
        ledger.shortages(disks, |places| self.margin(places), plan, own_entry, first)
    }

    fn next_step(
        &self,
        disks: &[DiskState],
        options: &Options<'_>,
        caches: &[IdleCache],
    ) -> NextStep {
        let mut short =
            self.shortages(options.ledger, disks, options.plan, options.own_entry, options.first);
        let is_enough = |short: &[Shortage]| {
            short.iter().all(|s| sum_on(caches, &s.disk.places) >= s.missing_bytes)
        };
        if is_enough(&short) {
            let helps = |cache: &IdleCache| {
                cache.can_delete && short.iter().any(|s| cache.bytes_on(&s.disk.places) > 0)
            };
            return caches.iter().position(helps).map_or(NextStep::Fits, NextStep::Delete);
        }
        if let Some(plan) = options.without_cache {
            let mut disks = disks.to_vec();
            for disk in &mut disks {
                let own = options.own_cache.sum_on(&disk.places);
                disk.free_bytes = disk.free_bytes.saturating_add(own);
            }
            if is_enough(&self.shortages(options.ledger, &disks, plan, options.own_entry, options.first)) {
                return NextStep::DeleteOwn;
            }
        }
        short.retain(|s| sum_on(caches, &s.disk.places) < s.missing_bytes);
        short.sort_by_key(|s| std::cmp::Reverse(s.missing_bytes));
        NextStep::Impossible(short)
    }

    /// Says why a request does not fit in `shortage.disk`, and whether it can fit later.
    fn refuse(
        &self,
        disks: &[DiskState],
        options: &Options<'_>,
        known: &Options<'_>,
        caches: &[IdleCache],
        shortage: &Shortage,
        is_file: bool,
    ) -> SpaceRefusal {
        let (ledger, own_entry) = (options.ledger, options.own_entry);
        // Missing bytes once everything else has ended, with the disk where they are
        let missing_at_the_end = |plan: &SpacePlan, own_cache: PlaceBytes| {
            let missing = disks.iter().filter_map(|disk| {
                let places = disk.places.as_slice();
                let written = own_entry
                    .and_then(|id| ledger.get(id))
                    .map_or(0, |entry| entry.written_on(places));
                let needed = plan.need_on(places);
                let to_write = needed.saturating_sub(written);
                let all_caches = caches.iter().fold(own_cache.sum_on(places), |sum, cache| {
                    sum.saturating_add(cache.bytes_on(places))
                });
                let available = disk
                    .free_bytes
                    .saturating_add(all_caches)
                    .saturating_add(ledger.returned(places, own_entry));
                let taken = to_write.saturating_add(self.margin(places));
                (to_write > 0 && taken > available)
                    .then(|| (taken - available, needed, disk.clone()))
            });
            missing.max_by_key(|(missing, ..)| *missing)
        };
        let mut never = missing_at_the_end(known.plan, PlaceBytes::default());
        if let (Some(with_cache), Some(plan)) = (&never, known.without_cache) {
            never = match missing_at_the_end(plan, known.own_cache) {
                Some(without) if without.0 > with_cache.0 => never,
                without => without,
            };
        }
        let place_on = |disk: &DiskState, plan: &SpacePlan| {
            let used = disk.places.iter().find(|place| plan.uses(**place));
            used.or(disk.places.first()).copied().unwrap_or(DiskPlace::Work)
        };
        if let Some((missing_bytes, needed_bytes, disk)) = never {
            return SpaceRefusal {
                reason: RefusalReason::NeverFits,
                place: place_on(&disk, known.plan),
                needed_bytes,
                missing_bytes,
                holders: Vec::new(),
            };
        }

        let places = shortage.disk.places.as_slice();
        let mut holders = ledger.holders(places, own_entry);
        let waiting = ledger.waiting_title(places, options.first);
        let without_queue = Options { first: GoFirst::Nobody, ..*options };
        let fits_without_queue = is_file
            && !matches!(
                self.next_step(disks, &without_queue, caches),
                NextStep::Impossible(_)
            );
        let reason = match &waiting {
            Some(title) if fits_without_queue => RefusalReason::BuildWaiting(title.clone()),
            _ => RefusalReason::InUse,
        };
        holders.extend(waiting.map(|title| (format!("the build of {}, which goes first", title), 0)));
        SpaceRefusal {
            reason,
            place: place_on(&shortage.disk, options.plan),
            needed_bytes: shortage.needed_bytes,
            missing_bytes: shortage.missing_bytes,
            holders,
        }
    }
}

pub(super) fn free_bytes_of(disks: &[DiskState], place: DiskPlace) -> Option<u64> {
    disks.iter().find(|disk| disk.places.contains(&place)).map(|disk| disk.free_bytes)
}

/// For a request that seems to fit while other work changes what it needs all the time.
fn wait_for_changes(disks: &[DiskState], plan: &SpacePlan) -> SpaceRefusal {
    let needed = |disk: &DiskState| plan.need_on(&disk.places);
    let disk = disks.iter().max_by_key(|disk| needed(disk));
    let place = disk.and_then(|disk| disk.places.iter().find(|place| plan.uses(**place)));
    SpaceRefusal {
        reason: RefusalReason::DiskBusy,
        place: place.copied().unwrap_or(DiskPlace::Work),
        needed_bytes: disk.map_or(0, needed),
        missing_bytes: 0,
        holders: Vec::new(),
    }
}

/// Bytes of the caches that can be deleted in these places.
fn sum_on(caches: &[IdleCache], places: &[DiskPlace]) -> u64 {
    let deletable = caches.iter().filter(|cache| cache.can_delete);
    deletable.fold(0, |sum, cache| sum.saturating_add(cache.bytes_on(places)))
}

/// Whether a build whose size is a guess should wait for what uses this disk, instead of being tried.
fn is_worth_waiting(options: &Options<'_>, caches: &[IdleCache], shortage: &Shortage) -> bool {
    let places = shortage.disk.places.as_slice();
    let is_cache_in_use =
        caches.iter().any(|cache| !cache.can_delete && cache.bytes_on(places) > 0);
    // A running build counts whatever its size: it can write more than planned, and it always ends.
    // A file can stay for hours, so it counts only for its bytes.
    if is_cache_in_use
        || options.ledger.has_build_on(places, options.own_entry)
        || options.ledger.waiting_title(places, options.first).is_some()
    {
        return true;
    }
    let returned = options.ledger.returned(places, options.own_entry);
    let missing = shortage.missing_bytes.saturating_sub(sum_on(caches, places));
    returned > 0
        && (returned >= missing || returned >= shortage.needed_bytes / WORTH_WAITING_PART)
}

async fn delete_folders(
    config: Arc<ServerConfig>,
    build_runner: Arc<dyn BuildRunner>,
    game_id: &str,
) -> Result<(), String> {
    let id = game_id.to_string();
    let deleted = tokio::task::spawn_blocking(move || work_cleaner::remove_game(&config, &id))
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    build_runner.remove_game(game_id).await;
    deleted
}
