//! Who gets the disk space, which caches are deleted for it, and when a build is stopped.

#[allow(dead_code)]
mod fakes;

use std::collections::HashSet;
use std::time::Duration;

use recompilerr_server::data::local::database::init_database;
use recompilerr_server::data::model::error_code::ErrorCode;
use recompilerr_server::data::model::game_disk_usage::GameDiskUsage;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::repo::disk_usage_repository::DiskUsageRepository;
use recompilerr_server::data::repo::disk_usage_repository_impl::DiskUsageRepositoryImpl;
use recompilerr_server::data::repo::game_repository::GameRepository;
use recompilerr_server::data::repo::game_repository_impl::GameRepositoryImpl;
use recompilerr_server::engine::space::build_estimate::BuildEstimate;
use recompilerr_server::engine::space::build_needs::BuildNeeds;
use recompilerr_server::engine::space::disk_meter::DiskMeter;
use recompilerr_server::engine::space::disk_place::DiskPlace;
use recompilerr_server::engine::space::disk_reservation::DiskReservation;
use recompilerr_server::engine::space::place_bytes::PlaceBytes;
use recompilerr_server::engine::space::space_holder::SpaceHolder;
use recompilerr_server::engine::space::space_plan::SpacePlan;
use recompilerr_server::engine::space::space_refusal::{RefusalReason, SpaceRefusal};
use recompilerr_server::engine::space::space_request::{BuildDetails, SpaceRequest};
use recompilerr_server::engine::space::system_disk_meter::SystemDiskMeter;
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

use fakes::sample_game::sample_game;
use fakes::space_lab::{SpaceLab, GB};

fn upload(name: &str) -> SpaceHolder {
    SpaceHolder::Upload { file_name: name.to_string() }
}

fn work(bytes: u64) -> SpacePlan {
    SpacePlan::single(PlaceBytes::of(DiskPlace::Work, bytes))
}

/// Sizes of a build. `known` is less than `plan` only if the size is a guess.
struct Sizes {
    plan: u64,
    plan_without_cache: u64,
    known: u64,
}

impl Sizes {
    fn known(bytes: u64) -> Self {
        Self { plan: bytes, plan_without_cache: bytes, known: bytes }
    }
}

async fn reserve_build(
    lab: &SpaceLab,
    game_id: &str,
    sizes: Sizes,
) -> Result<DiskReservation, SpaceRefusal> {
    let lock = lab.state.space.work_locks().try_lock(game_id).expect("the game is in use");
    lab.state.space.cache_size(game_id).await;
    let request = SpaceRequest {
        holder: SpaceHolder::Build { title: format!("Game {game_id}") },
        plan: work(sizes.plan),
        known: work(sizes.known),
        build: Some(BuildDetails {
            game_id,
            lock: &lock,
            place: DiskPlace::Work,
            ahead: &HashSet::new(),
            plan_without_cache: work(sizes.plan_without_cache),
            known_without_cache: work(sizes.known.min(sizes.plan_without_cache)),
        }),
    };
    lab.state.space.reserve(request).await
}

async fn reserve_file(lab: &SpaceLab, bytes: u64) -> Result<DiskReservation, SpaceRefusal> {
    let request = SpaceRequest::temporary(upload("rom.zip"), DiskPlace::Work, bytes);
    lab.state.space.reserve(request).await
}

#[tokio::test]
async fn caches_go_from_the_oldest_and_only_as_many_as_needed() {
    let lab = SpaceLab::new(20 * GB).await;
    lab.add_cache("newest", 4 * GB, "2026-03-01T00:00:00Z").await;
    lab.add_cache("oldest", 4 * GB, "2026-01-01T00:00:00Z").await;
    lab.add_cache("middle", 4 * GB, "2026-02-01T00:00:00Z").await;
    // Data of the user that must stay whatever happens
    let kept = ["roms/switch/rom.zip", "builds/a/build.zip", "covers/a.jpg"];
    for file in kept {
        lab.meter.put(lab.tmp.path().join(file), 1);
    }

    let small = reserve_file(&lab, 5 * GB).await.unwrap();
    assert!(lab.cache_file("oldest").exists(), "nothing was needed");
    drop(small);

    let _space = reserve_file(&lab, 14 * GB).await.unwrap();
    assert!(!lab.cache_file("oldest").exists());
    assert!(!lab.cache_file("middle").exists());
    assert!(lab.cache_file("newest").exists());
    for file in kept {
        assert!(lab.tmp.path().join(file).exists(), "{file}");
    }
}

#[tokio::test]
async fn nothing_is_deleted_if_it_would_not_be_enough() {
    let lab = SpaceLab::new(20 * GB).await;
    lab.add_cache("a", 4 * GB, "2026-01-01T00:00:00Z").await;
    let refusal = reserve_file(&lab, 25 * GB).await.unwrap_err();
    assert_eq!(refusal.reason, RefusalReason::NeverFits);
    assert_eq!(refusal.missing_bytes / GB, 6);
    assert_eq!(refusal.file_error().code, ErrorCode::DiskSpaceInsufficient);
    assert!(lab.cache_file("a").exists());
}

#[tokio::test]
async fn an_almost_empty_folder_is_not_a_cache() {
    const MB: u64 = 1 << 20;
    let lab = SpaceLab::new(20 * GB).await;
    lab.add_cache("empty", 12 * MB, "2026-01-01T00:00:00Z").await;
    lab.add_cache("full", 10 * GB, "2026-02-01T00:00:00Z").await;
    lab.add_game("new").await;
    let space = reserve_build(&lab, "new", Sizes::known(15 * GB)).await.unwrap();
    assert_eq!(space.notes(), ["Deleted the build cache of Game full (10.7 GB) to make room."]);
    assert!(lab.cache_file("empty").exists() && !lab.cache_file("full").exists());
    drop(space);

    // It is not counted either, so nothing waits for its space
    let free = lab.meter.free_bytes(&lab.state.config.work_dir);
    let refusal = reserve_file(&lab, free - GB + 5 * MB).await.unwrap_err();
    assert_eq!(refusal.reason, RefusalReason::NeverFits);
    assert!(lab.cache_file("empty").exists());
}

#[tokio::test]
async fn a_cache_on_another_disk_is_not_deleted_for_its_small_files() {
    let lab = worker_lab().await;
    lab.add_cache("worker", 1 << 20, "2026-01-01T00:00:00Z").await;
    let cache = lab.tmp.path().join("worker/games/worker/a.o");
    lab.meter.put(cache.clone(), 20 * GB);
    lab.runner.worker_games.lock().unwrap().insert("worker".to_string());
    lab.add_cache("server", 10 * GB, "2026-02-01T00:00:00Z").await;
    let _space = reserve_file(&lab, 15 * GB).await.unwrap();
    assert!(cache.exists() && !lab.cache_file("server").exists());
}

#[tokio::test]
async fn a_cache_in_use_is_waited_for_and_not_deleted() {
    let lab = SpaceLab::new(20 * GB).await;
    lab.add_cache("busy", 10 * GB, "2026-01-01T00:00:00Z").await;
    let lock = lab.state.space.work_locks().try_lock("busy").unwrap();
    lab.state.space.cache_size("busy").await;
    let refusal = reserve_file(&lab, 15 * GB).await.unwrap_err();
    assert_eq!(refusal.reason, RefusalReason::InUse);
    assert!(lab.cache_file("busy").exists());
    drop(lock);
    reserve_file(&lab, 15 * GB).await.unwrap();
    assert!(!lab.cache_file("busy").exists());
}

#[tokio::test]
async fn the_cache_of_the_game_itself_goes_last() {
    // Building again needs 1 GB more, or 8 GB from zero
    let sizes = || Sizes { plan: 6 * GB, plan_without_cache: 8 * GB, known: 6 * GB };
    let lab = SpaceLab::new(20 * GB).await;
    lab.add_cache("own", 7 * GB, "2026-01-01T00:00:00Z").await;
    lab.add_cache("other", 7 * GB, "2026-02-01T00:00:00Z").await;
    let space = reserve_build(&lab, "own", sizes()).await.unwrap();
    assert!(lab.cache_file("own").exists());
    assert!(!lab.cache_file("other").exists());
    assert_eq!(space.notes().len(), 1);
    drop(space);

    lab.meter.set_other_bytes(lab.tmp.path(), 7 * GB + GB / 2);
    let space = reserve_build(&lab, "own", sizes()).await.unwrap();
    assert!(!lab.cache_file("own").exists());
    assert!(space.notes()[0].contains("starts from zero"), "{:?}", space.notes());
}

#[tokio::test]
async fn a_guess_warns_but_does_not_stop_a_build() {
    let lab = SpaceLab::new(8 * GB).await;
    lab.add_cache("other", 2 * GB, "2026-01-01T00:00:00Z").await;
    lab.add_game("a").await;
    let sizes = || Sizes { plan: 10 * GB, plan_without_cache: 10 * GB, known: GB };
    let space = reserve_build(&lab, "a", sizes()).await.unwrap();
    let warning = space.warning().unwrap();
    assert!(warning.contains("guess") && warning.contains("3.3 GB seem"), "{warning}");
    drop(space);

    // It waits while something else can still free its space
    let file = reserve_file(&lab, GB).await.unwrap();
    let refusal = reserve_build(&lab, "a", sizes()).await.unwrap_err();
    assert_eq!(refusal.reason, RefusalReason::InUse);
    drop(file);

    // The part that is known does not fit
    lab.meter.set_other_bytes(lab.tmp.path(), 7 * GB);
    let refusal = reserve_build(&lab, "a", sizes()).await.unwrap_err();
    assert_eq!(refusal.reason, RefusalReason::NeverFits);
}

/// A build of 40 GB, which is only a guess, on a disk that has 19 GB for it.
fn large_guess() -> Sizes {
    Sizes { plan: 40 * GB, plan_without_cache: 40 * GB, known: GB }
}

#[tokio::test]
async fn a_guess_waits_only_for_files_that_make_a_difference() {
    const MB: u64 = 1 << 20;
    // Sizes of the files that hold space, and whether the build waits for them
    let cases = [
        (vec![MB], false),
        (vec![GB, GB, GB], false),
        (vec![2 * GB, 2 * GB], true), // not enough, but a tenth of the build
        (vec![15 * GB], true),
    ];
    for (files, waits) in cases {
        let lab = SpaceLab::new(20 * GB).await;
        lab.add_game("a").await;
        let mut held = Vec::new();
        for bytes in &files {
            held.push(reserve_file(&lab, *bytes).await.unwrap());
        }
        let result = reserve_build(&lab, "a", large_guess()).await;
        if waits {
            let refusal = result.unwrap_err();
            assert_eq!(refusal.reason, RefusalReason::InUse, "{files:?}");
            assert_eq!(refusal.holders.len(), files.len());
            drop(held);
            let space = reserve_build(&lab, "a", large_guess()).await.unwrap();
            assert!(space.warning().is_some());
        } else {
            let space = result.unwrap();
            assert!(space.warning().unwrap().contains("tried anyway"), "{files:?}");
        }
    }
}

#[tokio::test]
async fn a_guess_waits_for_a_small_file_that_is_enough() {
    let lab = SpaceLab::new(42 * GB).await;
    lab.add_game("a").await;
    // Less than a tenth of the build
    let file = reserve_file(&lab, 2 * GB).await.unwrap();
    let refusal = reserve_build(&lab, "a", large_guess()).await.unwrap_err();
    assert_eq!((refusal.reason, refusal.missing_bytes / GB), (RefusalReason::InUse, 1));
    drop(file);
    let space = reserve_build(&lab, "a", large_guess()).await.unwrap();
    assert_eq!(space.warning(), None);
}

#[tokio::test]
async fn a_known_size_waits_for_any_file() {
    const MB: u64 = 1 << 20;
    let nearly_all = 19 * GB - MB; // the lab itself has a few small files
    let lab = SpaceLab::new(20 * GB).await;
    lab.add_game("a").await;
    let file = reserve_file(&lab, 2 * MB).await.unwrap();
    let refusal = reserve_build(&lab, "a", Sizes::known(nearly_all)).await.unwrap_err();
    assert_eq!(refusal.reason, RefusalReason::InUse);
    drop(file);
    // The part of a guess that is known, too
    let guess = || Sizes { known: nearly_all, ..large_guess() };
    let file = reserve_file(&lab, 2 * MB).await.unwrap();
    assert!(reserve_build(&lab, "a", guess()).await.is_err());
    drop(file);
    reserve_build(&lab, "a", guess()).await.unwrap();
}

#[tokio::test]
async fn two_guesses_that_would_be_tried_alone_never_run_at_once() {
    let lab = SpaceLab::new(20 * GB).await;
    lab.add_game("a").await;
    lab.add_game("b").await;
    let _file = reserve_file(&lab, 1 << 20).await.unwrap();
    let (a, b) = tokio::join!(
        reserve_build(&lab, "a", large_guess()),
        reserve_build(&lab, "b", large_guess())
    );
    assert_ne!(a.is_ok(), b.is_ok());
    let first = a.or(b).unwrap();
    assert!(first.warning().is_some());
    drop(first);
    reserve_build(&lab, "b", large_guess()).await.unwrap();
}

#[tokio::test]
async fn a_guess_waits_for_a_running_build_of_any_size() {
    let lab = SpaceLab::new(20 * GB).await;
    lab.add_game("small").await;
    lab.add_game("a").await;
    // It can still grow
    let small = reserve_build(&lab, "small", Sizes::known(GB)).await.unwrap();
    let refusal = reserve_build(&lab, "a", large_guess()).await.unwrap_err();
    assert_eq!(refusal.reason, RefusalReason::InUse);
    drop(small);
    reserve_build(&lab, "a", large_guess()).await.unwrap();
}

#[tokio::test]
async fn a_guess_looks_at_the_files_of_each_disk_that_is_short() {
    let lab = worker_lab().await;
    lab.add_game("a").await;
    let plan = || {
        let bytes = PlaceBytes::of(DiskPlace::Work, 30 * GB).plus(DiskPlace::Worker, 100 * GB);
        SpacePlan::single(bytes)
    };
    let lock = lab.state.space.work_locks().try_lock("a").unwrap();
    let nobody = HashSet::new();
    let build = || {
        lab.state.space.reserve(SpaceRequest {
            holder: SpaceHolder::Build { title: "Game a".to_string() },
            plan: plan(),
            known: work(GB),
            build: Some(BuildDetails {
                game_id: "a",
                lock: &lock,
                place: DiskPlace::Worker,
                ahead: &nobody,
                plan_without_cache: plan(),
                known_without_cache: work(GB),
            }),
        })
    };
    // Nothing uses the disk that lacks the most, but the other one gets better
    let file = reserve_file(&lab, 15 * GB).await.unwrap();
    let refusal = build().await.unwrap_err();
    assert_eq!((refusal.place, refusal.holders.len()), (DiskPlace::Work, 1));
    drop(file);

    // A large file on a disk that is not short changes nothing
    lab.meter.mount(&lab.state.config.roms_dir, 50 * GB);
    let rom = SpaceRequest::temporary(upload("rom.zip"), DiskPlace::Roms, 40 * GB);
    let _rom = lab.state.space.reserve(rom).await.unwrap();
    let _small = reserve_file(&lab, 1 << 20).await.unwrap();
    let space = build().await.unwrap();
    assert!(space.warning().unwrap().contains("build worker"), "{:?}", space.warning());
}

#[tokio::test]
async fn two_reservations_never_count_on_the_same_bytes() {
    let lab = SpaceLab::new(20 * GB).await;
    let (a, b) = tokio::join!(reserve_file(&lab, 12 * GB), reserve_file(&lab, 12 * GB));
    assert_ne!(a.is_ok(), b.is_ok());
    let space = a.or(b).unwrap();
    // What is written is no longer free, so it must not count twice
    let file = lab.state.config.work_dir.join("rom.part");
    lab.meter.put(file, 12 * GB);
    assert!(reserve_file(&lab, 5 * GB).await.is_err());
    space.set_written(DiskPlace::Work, 12 * GB);
    reserve_file(&lab, 5 * GB).await.unwrap();
}

#[tokio::test]
async fn a_reservation_that_cannot_grow_stays_as_it_was() {
    let lab = SpaceLab::new(20 * GB).await;
    let space = reserve_file(&lab, 5 * GB).await.unwrap();
    let _other = reserve_file(&lab, 5 * GB).await.unwrap();
    assert!(lab.state.space.resize(&space, work(15 * GB)).await.is_err());
    assert!(reserve_file(&lab, 10 * GB).await.is_err(), "5 GB are still reserved twice");
    lab.state.space.resize(&space, work(12 * GB)).await.unwrap();
    lab.state.space.resize(&space, work(0)).await.unwrap();
    reserve_file(&lab, 13 * GB).await.unwrap();
}

#[tokio::test]
async fn places_on_another_disk_have_their_own_space() {
    let lab = SpaceLab::new(5 * GB).await;
    lab.meter.mount(&lab.state.config.roms_dir, 50 * GB);
    let in_roms = SpaceRequest::temporary(upload("rom.zip"), DiskPlace::Roms, 30 * GB);
    let _space = lab.state.space.reserve(in_roms).await.unwrap();
    reserve_file(&lab, 3 * GB).await.unwrap();
    assert!(reserve_file(&lab, 5 * GB).await.is_err());
    assert!(!lab.state.space.can_move_to(lab.state.config.roms_dir.clone()).await);
}

#[cfg(unix)]
#[tokio::test]
async fn deleting_a_cache_never_follows_a_link() {
    use std::os::unix::fs::symlink;
    let lab = SpaceLab::new(20 * GB).await;
    let outside = lab.tmp.path().join("roms/switch");
    lab.meter.put(outside.join("rom.zip"), GB);
    lab.add_cache("a", 5 * GB, "2026-01-01T00:00:00Z").await;
    symlink(&outside, lab.state.config.work_dir.join("a/cache/link")).unwrap();
    // The whole folder of a game is a link
    lab.add_game("b").await;
    lab.set_usage("b", GB, None, "2025-01-01T00:00:00Z").await;
    symlink(&outside, lab.state.config.work_dir.join("b")).unwrap();

    lab.state.space.delete_idle_caches().await;
    let _space = reserve_file(&lab, 16 * GB).await.unwrap();
    assert!(!lab.cache_file("a").exists());
    assert!(outside.join("rom.zip").exists());
}

#[tokio::test]
async fn deleting_every_cache_leaves_the_ones_in_use() {
    let lab = SpaceLab::new(50 * GB).await;
    lab.add_cache("idle", 5 * GB, "2026-01-01T00:00:00Z").await;
    lab.add_cache("busy", 5 * GB, "2026-01-01T00:00:00Z").await;
    assert_eq!(lab.state.space.cache_bytes(), None, "not read yet");
    lab.state.space.read_caches().await;
    assert_eq!(lab.state.space.cache_bytes(), Some(10 * GB));
    let _lock = lab.state.space.work_locks().try_lock("busy").unwrap();
    lab.state.space.delete_idle_caches().await;
    assert!(!lab.cache_file("idle").exists());
    assert!(lab.cache_file("busy").exists());
    assert_eq!(lab.state.space.cache_bytes(), Some(5 * GB));
}

/// A running build that has written `bytes`. Returns what stops it.
async fn run_build(lab: &SpaceLab, id: &str, bytes: u64) -> (DiskReservation, CancellationToken) {
    lab.add_game(id).await;
    let space = reserve_build(lab, id, Sizes::known(2 * GB)).await.unwrap();
    let stop = CancellationToken::new();
    space.stop_with(stop.clone());
    if bytes > 0 {
        lab.meter.put(lab.cache_file(id), bytes);
    }
    (space, stop)
}

fn leave_free(lab: &SpaceLab, bytes: u64) {
    let root = lab.tmp.path();
    lab.meter.set_other_bytes(root, 0);
    lab.meter.set_other_bytes(root, lab.meter.free_bytes(root) - bytes);
}

#[tokio::test]
async fn a_build_is_stopped_only_after_several_low_readings() {
    let lab = SpaceLab::new(20 * GB).await;
    let (space, stop) = run_build(&lab, "a", 3 * GB).await;
    let low = GB / 2;
    for free in [low, low, 5 * GB, low, low] {
        leave_free(&lab, free);
        lab.state.space.watch_builds().await;
    }
    assert!(!stop.is_cancelled(), "it was never low three times in a row");
    lab.state.space.watch_builds().await;
    assert!(stop.is_cancelled());
    assert!(space.stop_reason().unwrap().contains("almost full"));
}

#[tokio::test]
async fn a_build_is_stopped_at_once_if_the_disk_is_about_to_run_out() {
    let lab = SpaceLab::new(20 * GB).await;
    let (_space, stop) = run_build(&lab, "a", 3 * GB).await;
    leave_free(&lab, GB / 8);
    lab.state.space.watch_builds().await;
    assert!(stop.is_cancelled());
}

#[tokio::test]
async fn idle_caches_go_before_a_build_is_stopped() {
    let lab = SpaceLab::new(20 * GB).await;
    lab.add_cache("idle", 5 * GB, "2026-01-01T00:00:00Z").await;
    lab.state.space.read_caches().await;
    let (_space, stop) = run_build(&lab, "a", 3 * GB).await;
    leave_free(&lab, GB / 8);
    for _ in 0..5 {
        lab.state.space.watch_builds().await;
    }
    assert!(!lab.cache_file("idle").exists());
    assert!(!stop.is_cancelled());
}

#[tokio::test]
async fn a_build_that_would_free_nothing_is_not_stopped() {
    let lab = SpaceLab::new(20 * GB).await;
    let (_space, stop) = run_build(&lab, "a", 0).await;
    leave_free(&lab, GB / 8);
    for _ in 0..5 {
        lab.state.space.watch_builds().await;
    }
    assert!(!stop.is_cancelled());
}

#[tokio::test]
async fn only_the_build_that_grew_the_most_is_stopped() {
    let lab = SpaceLab::new(30 * GB).await;
    let (_small, stop_small) = run_build(&lab, "small", GB).await;
    let (_big, stop_big) = run_build(&lab, "big", 6 * GB).await;
    leave_free(&lab, GB / 8);
    for _ in 0..5 {
        lab.state.space.watch_builds().await;
    }
    assert!(stop_big.is_cancelled());
    assert!(!stop_small.is_cancelled(), "the first one needs time to free its space");
}

/// A disk of 20 GB for the server and one of 50 GB for the build worker.
async fn worker_lab() -> SpaceLab {
    let lab = SpaceLab::with_config(20 * GB, |config| {
        config.build_runner = "worker".to_string();
        config.worker_dir = Some(config.data_dir.join("worker"));
    })
    .await;
    lab.meter.mount(&lab.tmp.path().join("worker"), 50 * GB);
    lab
}

#[tokio::test]
async fn the_copy_of_the_firmware_for_the_build_worker_needs_space() {
    let lab = worker_lab().await;
    lab.add_game("a").await;
    lab.runner.worker_games.lock().unwrap().insert("a".to_string());
    // It takes nothing of the disk of the server here
    let firmware = lab.state.config.firmware_dir().join("switch/firmware.zip");
    lab.meter.put(firmware.clone(), 0);
    std::fs::File::options().write(true).open(&firmware).unwrap().set_len(45 * GB).unwrap();
    lab.state.scheduler.start_background_loops();
    lab.enqueue("a").await;
    lab.wait_for_status("a", GameStatus::Failed).await;
    let log = lab.log_of("a").await;
    assert!(log.contains("missing even without build caches"), "{log}");

    std::fs::remove_file(firmware).unwrap();
    lab.enqueue("a").await;
    lab.wait_until_started(1).await;
}

/// A running build that has reserved 4 GB in the disk of the server and 5 GB in the one of the
/// build worker.
async fn worker_build() -> (SpaceLab, DiskReservation, CancellationToken) {
    let lab = worker_lab().await;
    lab.add_game("a").await;
    lab.runner.worker_games.lock().unwrap().insert("a".to_string());
    let plan = || {
        SpacePlan::single(
            PlaceBytes::of(DiskPlace::Work, 2 * GB)
                .plus(DiskPlace::Builds, 2 * GB)
                .plus(DiskPlace::Worker, 5 * GB),
        )
    };
    let lock = lab.state.space.work_locks().try_lock("a").unwrap();
    let request = SpaceRequest {
        holder: SpaceHolder::Build { title: "Game a".to_string() },
        plan: plan(),
        known: plan(),
        build: Some(BuildDetails {
            game_id: "a",
            lock: &lock,
            place: DiskPlace::Worker,
            ahead: &HashSet::new(),
            plan_without_cache: plan(),
            known_without_cache: plan(),
        }),
    };
    let space = lab.state.space.reserve(request).await.unwrap();
    drop(lock);
    let stop = CancellationToken::new();
    space.stop_with(stop.clone());
    (lab, space, stop)
}

#[tokio::test]
async fn the_disk_of_the_server_is_watched_too_if_the_worker_has_its_own() {
    let (lab, space, stop) = worker_build().await;
    space.set_written(DiskPlace::Work, 2 * GB); // the copy of the ROM
    leave_free(&lab, GB / 2);
    for _ in 0..2 {
        assert_eq!(lab.state.space.watch_builds().await, Duration::from_secs(3));
    }
    assert!(!stop.is_cancelled());
    lab.state.space.watch_builds().await;
    assert!(stop.is_cancelled());
    let reason = space.stop_reason().unwrap();
    assert!(reason.contains("disk of the work folder was almost full"), "{reason}");
}

#[tokio::test]
async fn finished_packages_do_not_stop_a_build_but_one_in_progress_does() {
    let (lab, space, stop) = worker_build().await;
    space.set_written(DiskPlace::Builds, 3 * GB);
    leave_free(&lab, GB / 8);
    for _ in 0..5 {
        lab.state.space.watch_builds().await;
    }
    assert!(!stop.is_cancelled(), "its packages stay, so stopping it would free nothing");

    let package = space.start_file(DiskPlace::Builds);
    package.progress().set_written(GB);
    lab.state.space.watch_builds().await;
    assert!(stop.is_cancelled() && package.is_stopped());
    let reason = space.stop_reason().unwrap();
    assert!(reason.contains("disk of the builds folder was almost full"), "{reason}");
}

#[tokio::test]
async fn only_what_is_on_the_full_disk_is_stopped() {
    let worker = |lab: &SpaceLab| lab.tmp.path().join("worker");
    let (lab, space, stop) = worker_build().await;
    let package = space.start_file(DiskPlace::Builds);
    package.progress().set_written(GB);
    lab.meter.set_other_bytes(&worker(&lab), 50 * GB - GB / 8);
    for _ in 0..5 {
        lab.state.space.watch_builds().await;
    }
    assert!(!stop.is_cancelled(), "it has written nothing to that disk");

    // The package of a build that has just finished can still be saved
    let (lab, space, stop) = worker_build().await;
    let package = space.start_file(DiskPlace::Builds);
    package.progress().set_written(GB);
    lab.meter.put(worker(&lab).join("games/a/cache/a.o"), 8 * GB);
    lab.meter.set_other_bytes(&worker(&lab), 42 * GB - GB / 8);
    lab.state.space.watch_builds().await;
    assert!(stop.is_cancelled());
    assert!(!package.is_stopped());
}

#[tokio::test]
async fn the_input_of_the_worker_counts_as_written_while_it_is_copied() {
    let (lab, _space, stop) = worker_build().await;
    let worker = lab.tmp.path().join("worker");
    let rest = || {
        let holder = upload("rom.zip");
        lab.state.space.reserve(SpaceRequest::temporary(holder, DiskPlace::Worker, 43 * GB))
    };
    lab.meter.put(worker.join("input/job/rom.zip"), 5 * GB);
    assert!(rest().await.is_err(), "it counts twice");
    lab.runner.inputs.lock().unwrap().insert("a".to_string(), 5 * GB);
    let reads = lab.meter.folder_reads();
    lab.state.space.watch_builds().await;
    assert_eq!(lab.meter.folder_reads(), reads);
    rest().await.unwrap();

    // Stopping the build deletes it
    lab.meter.set_other_bytes(&worker, 45 * GB - GB / 8);
    lab.state.space.watch_builds().await;
    assert!(stop.is_cancelled());
}

#[tokio::test(start_paused = true)]
async fn a_copy_that_fills_the_disk_is_stopped_while_it_is_written() {
    let (lab, space, stop) = worker_build().await;
    let path = lab.state.config.work_dir.join("a/rom/rom.zip");
    lab.meter.put(path.clone(), GB);
    let copy = space.start_file(DiskPlace::Work);
    let writing = async {
        tokio::time::sleep(Duration::from_secs(60)).await;
        Ok::<(), String>(())
    };
    let (written, ()) = tokio::join!(copy.follow(&path, writing), async {
        tokio::time::sleep(Duration::from_secs(2)).await; // until its size is read
        assert_eq!(copy.progress().written(), 1);
        leave_free(&lab, GB / 8);
        lab.state.space.watch_builds().await;
    });
    assert!(written.is_err());
    assert!(stop.is_cancelled());
    drop(copy);
    // A stopped build does not start another one
    assert!(space.start_file(DiskPlace::Builds).is_stopped());
}

#[tokio::test(start_paused = true)]
async fn the_watch_seldom_reads_the_folder_of_a_build_that_writes_little() {
    let lab = SpaceLab::new(50 * GB).await;
    let (_space, _stop) = run_build(&lab, "a", GB / 4).await;
    let before = lab.meter.folder_reads();
    for _ in 0..25 {
        let wait = lab.state.space.watch_builds().await;
        assert_eq!(wait, Duration::from_secs(10));
        tokio::time::sleep(wait).await;
    }
    assert_eq!(lab.meter.folder_reads(), before, "read before 5 minutes");
    for _ in 0..10 {
        let wait = lab.state.space.watch_builds().await;
        tokio::time::sleep(wait).await;
    }
    assert_eq!(lab.meter.folder_reads(), before + 1);
}

/// Checks the disks as the server does, for `time`.
async fn watch_for(lab: &SpaceLab, time: Duration) {
    let end = tokio::time::Instant::now() + time;
    while tokio::time::Instant::now() < end {
        let wait = lab.state.space.watch_builds().await;
        tokio::time::sleep(wait).await;
    }
}

async fn stored_peak(lab: &SpaceLab, id: &str) -> u64 {
    lab.usage.find(id).await.unwrap().unwrap().peak_bytes
}

#[tokio::test(start_paused = true)]
async fn files_that_a_short_build_deletes_before_its_end_count_for_the_next_one() {
    for finished_all in [true, false] {
        let lab = SpaceLab::new(50 * GB).await;
        let (space, _stop) = run_build(&lab, "a", 3 * GB / 2).await;
        watch_for(&lab, Duration::from_secs(10)).await;
        // It deletes them, and writes more than before
        std::fs::remove_file(lab.cache_file("a")).unwrap();
        watch_for(&lab, Duration::from_secs(40)).await;
        lab.meter.put(lab.cache_file("a"), 2 * GB);
        watch_for(&lab, Duration::from_secs(20)).await;
        std::fs::remove_file(lab.cache_file("a")).unwrap();

        lab.state.space.record_build(&space, finished_all, true).await;
        assert_eq!(stored_peak(&lab, "a").await, 2 * GB, "finished_all: {finished_all}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_folder_that_takes_long_to_read_is_not_read_again_soon() {
    let lab = SpaceLab::new(50 * GB).await;
    let (_space, _stop) = run_build(&lab, "a", GB).await;
    let before = lab.meter.folder_reads();
    let slow_disk = lab.meter.reading.lock().await;
    lab.state.space.watch_builds().await;
    let limit = std::time::Instant::now() + Duration::from_secs(60);
    while lab.meter.folder_reads() == before {
        assert!(std::time::Instant::now() < limit, "the folder is not read");
        tokio::task::yield_now().await; // the clock of the test stands still during a read
    }
    tokio::time::advance(Duration::from_secs(60)).await;
    drop(slow_disk);
    // 20 times as long, although it writes all the time
    for size in 2..20 {
        lab.meter.put(lab.cache_file("a"), size * GB);
        watch_for(&lab, Duration::from_secs(60)).await;
        assert_eq!(lab.meter.folder_reads(), before + 1);
    }
    lab.meter.put(lab.cache_file("a"), 20 * GB);
    watch_for(&lab, Duration::from_secs(180)).await;
    assert_eq!(lab.meter.folder_reads(), before + 2);
}

#[tokio::test(start_paused = true)]
async fn a_build_is_read_every_5_minutes_if_the_free_space_is_unknown() {
    let lab = SpaceLab::new(50 * GB).await;
    lab.meter.set_readable(lab.tmp.path(), false);
    let (_space, _stop) = run_build(&lab, "a", 3 * GB).await;
    let before = lab.meter.folder_reads();
    watch_for(&lab, Duration::from_secs(290)).await;
    assert_eq!(lab.meter.folder_reads(), before);
    watch_for(&lab, Duration::from_secs(30)).await;
    assert_eq!(lab.meter.folder_reads(), before + 1);
}

#[test]
fn a_low_measure_lowers_the_stored_one_only_half_of_the_way() {
    let build = |previous, peak| {
        GameDiskUsage::after_build(previous, "a", peak, true, true, String::new())
    };
    let sizes = |usage: &GameDiskUsage| (usage.peak_bytes, usage.clean_peak_bytes);
    let high = build(None, 8 * GB);
    let low = build(Some(high), 0);
    assert_eq!(sizes(&low), (4 * GB, Some(4 * GB)));
    let lower = build(Some(low), 2 * GB);
    assert_eq!(sizes(&lower), (3 * GB, Some(3 * GB)));
    // A higher one counts at once
    assert_eq!(sizes(&build(Some(lower), 9 * GB)), (9 * GB, Some(9 * GB)));
}

#[test]
fn estimates_come_from_measures_or_are_guesses() {
    let usage = |is_complete: bool| GameDiskUsage {
        game_id: "a".to_string(),
        peak_bytes: 20 * GB,
        clean_peak_bytes: Some(16 * GB),
        is_complete,
        last_used_at: String::new(),
    };
    let measured = BuildEstimate::new(Some(&usage(true)), 9 * GB, Some(5 * GB));
    let expected =
        BuildEstimate { peak_bytes: 20 * GB, clean_peak_bytes: 16 * GB, is_guess: false };
    assert_eq!(measured, expected);
    // A build that did not end would have used more
    assert_eq!(BuildEstimate::new(Some(&usage(false)), 0, None).peak_bytes, 25 * GB);
    assert!(BuildEstimate::new(Some(&usage(false)), 0, None).is_guess);
    assert_eq!(BuildEstimate::new(None, GB, None).peak_bytes, 10 * GB);
    assert_eq!(BuildEstimate::new(None, 5 * GB, None).peak_bytes, 20 * GB);
    let configured = BuildEstimate::new(None, 5 * GB, Some(3 * GB));
    assert_eq!((configured.peak_bytes, configured.is_guess), (3 * GB, false));
}

#[test]
fn a_build_needs_its_copies_and_only_what_its_cache_does_not_have() {
    let needs = BuildNeeds {
        download_bytes: 4 * GB,
        decrypted_bytes: 4 * GB,
        input_bytes: 0,
        build_place: DiskPlace::Work,
        packages: PlaceBytes::of(DiskPlace::Builds, 2 * GB),
        estimate: BuildEstimate { peak_bytes: 10 * GB, clean_peak_bytes: 9 * GB, is_guess: false },
        cache_bytes: 7 * GB,
        is_simulated: false,
    };
    // Both copies exist only until the first step ends
    assert_eq!(needs.plan().need_on(&[DiskPlace::Work]), 8 * GB);
    assert_eq!(needs.plan_without_cache().need_on(&[DiskPlace::Work]), 13 * GB);
    assert_eq!(needs.plan().need_on(&[DiskPlace::Builds]), 2 * GB);
    assert_eq!(needs.plan().need_on(&[DiskPlace::Work, DiskPlace::Builds]), 9 * GB);
    assert_eq!(needs.known(), needs.plan());
    let guess = BuildNeeds {
        estimate: BuildEstimate { is_guess: true, ..needs.estimate },
        ..needs.clone()
    };
    assert_eq!(guess.known().need_on(&[DiskPlace::Builds]), 0);
}

#[tokio::test]
async fn disk_usage_is_stored_and_goes_away_with_its_game() {
    let tmp = TempDir::new().unwrap();
    let pool = init_database(&tmp.path().join("test.db")).await.unwrap();
    let games = GameRepositoryImpl::new(pool.clone());
    let repo = DiskUsageRepositoryImpl::new(pool);
    games.upsert(&sample_game("a")).await.unwrap();
    assert_eq!(repo.find("a").await.unwrap(), None);

    let build = |previous, peak, was_clean, finished| {
        GameDiskUsage::after_build(previous, "a", peak, was_clean, finished, "now".to_string())
    };
    let first = build(None, 12 * GB, true, true);
    repo.save(&first).await.unwrap();
    // One that failed early says nothing about the size of a whole build
    let second = build(repo.find("a").await.unwrap(), 2 * GB, false, false);
    repo.save(&second).await.unwrap();
    let stored = repo.find("a").await.unwrap().unwrap();
    assert_eq!(stored, second);
    assert_eq!((stored.peak_bytes, stored.is_complete), (12 * GB, true));
    assert_eq!(stored.clean_peak_bytes, Some(12 * GB));
    assert_eq!(repo.list().await.unwrap().len(), 1);

    games.delete("a").await.unwrap();
    assert_eq!(repo.find("a").await.unwrap(), None);
}

#[test]
fn the_real_meter_reads_disks_and_folders() {
    let tmp = TempDir::new().unwrap();
    let meter = SystemDiskMeter;
    let dir = tmp.path().join("game");
    for name in ["cache/deep/a.o", "rom/rom.zip"] {
        std::fs::create_dir_all(dir.join(name).parent().unwrap()).unwrap();
        std::fs::write(dir.join(name), vec![1u8; 100_000]).unwrap();
    }
    let all = meter.folder_bytes(&dir, "");
    let without_rom = meter.folder_bytes(&dir, "rom");
    assert!(without_rom >= 100_000 && all >= without_rom + 100_000, "{without_rom} {all}");
    assert_eq!(meter.folder_bytes(&tmp.path().join("missing"), ""), 0);
    assert!(meter.can_move(tmp.path(), &dir));
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2, "the probe leaves nothing");
    #[cfg(unix)]
    {
        assert!(meter.volume(tmp.path()).is_some());
        // Neither inside nor instead of the folder
        std::os::unix::fs::symlink(&dir, dir.join("cache/link")).unwrap();
        assert!(meter.folder_bytes(&dir, "rom") < without_rom + 50_000);
        std::os::unix::fs::symlink(&dir, tmp.path().join("link")).unwrap();
        assert_eq!(meter.folder_bytes(&tmp.path().join("link"), ""), 0);
    }
}
