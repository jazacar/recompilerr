//! Builds that share a disk with little space.

#[allow(dead_code)]
mod fakes;

use std::io::{Cursor, Write};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use recompilerr_server::data::model::app_settings::AppSettings;
use recompilerr_server::data::model::blackout_window::BlackoutWindow;
use recompilerr_server::data::model::build_cache_mode::BuildCacheMode;
use recompilerr_server::data::model::cloud_config::CloudConfig;
use recompilerr_server::data::model::error_code::ErrorCode;
use recompilerr_server::data::model::game::Game;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::model::sse_event::SseEvent;
use recompilerr_server::data::model::storage_backend_mode::StorageBackendMode;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::data::model::target_os_flags::TargetOsFlags;
use recompilerr_server::data::repo::disk_usage_repository::DiskUsageRepository;
use recompilerr_server::data::repo::game_repository::GameRepository;
use recompilerr_server::data::repo::settings_repository::SettingsRepository;
use recompilerr_server::engine::space::disk_place::DiskPlace;
use recompilerr_server::engine::space::disk_reservation::DiskReservation;
use recompilerr_server::engine::space::place_bytes::PlaceBytes;
use recompilerr_server::engine::space::space_holder::SpaceHolder;
use recompilerr_server::engine::space::space_plan::SpacePlan;
use recompilerr_server::engine::space::space_refusal::{RefusalReason, SpaceRefusal};
use recompilerr_server::engine::space::space_request::SpaceRequest;
use recompilerr_server::util::zip_crypto::encrypt_zip_aes256_streaming;
use tokio::sync::MutexGuard;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

use fakes::space_lab::{wait_for, SpaceLab, GB};

/// Enough for the queue to start a job that it should not start.
const A_WHILE: Duration = Duration::from_millis(300);

fn always_quiet() -> AppSettings {
    let day = |id: &str, start: &str, end: &str| BlackoutWindow {
        id: id.to_string(),
        start: start.to_string(),
        end: end.to_string(),
        days: ["MON", "TUE", "WED", "THU", "FRI", "SAT", "SUN"].map(String::from).to_vec(),
    };
    AppSettings {
        concurrency: 2,
        quiet_enabled: true,
        quiet_rules: vec![day("am", "00:00", "12:00"), day("pm", "12:00", "00:00")],
        ..Default::default()
    }
}

#[tokio::test]
async fn two_builds_with_space_for_one_run_one_after_the_other() {
    let lab = SpaceLab::new(15 * GB).await;
    lab.add_game("a").await;
    lab.add_game("b").await;
    lab.state.scheduler.start_background_loops();
    lab.enqueue("a").await;
    lab.enqueue("b").await;

    lab.wait_until_started(1).await;
    lab.wait_until_waiting("b").await;
    assert_eq!(lab.game("b").await.status, GameStatus::Queued);
    let log = lab.log_of("b").await;
    assert!(log.contains("the build of Game a (10.7 GB)"), "{log}");
    // The web looks for this start of the line
    assert!(log.contains("[Scheduler] Waiting for disk space: "), "{log}");
    tokio::time::sleep(A_WHILE).await;
    assert_eq!(lab.started(), ["a"]);

    lab.runner.permits.add_permits(2);
    lab.wait_for_status("a", GameStatus::Ready).await;
    lab.wait_for_status("b", GameStatus::Ready).await;
    assert_eq!(lab.runner.most_running.load(Ordering::SeqCst), 1);
    // One line for each reason, however many times it was checked
    assert_eq!(lab.log_of("b").await.matches("Waiting for disk space").count(), 1);
}

#[tokio::test]
async fn builds_with_space_for_both_run_at_once() {
    let lab = SpaceLab::new(25 * GB).await;
    lab.add_game("a").await;
    lab.add_game("b").await;
    lab.state.scheduler.start_background_loops();
    lab.enqueue("a").await;
    lab.enqueue("b").await;
    lab.wait_until_started(2).await;
    lab.runner.permits.add_permits(2);
    lab.wait_for_status("a", GameStatus::Ready).await;
    lab.wait_for_status("b", GameStatus::Ready).await;
}

#[tokio::test]
async fn a_build_that_can_never_fit_fails_before_it_starts() {
    let lab = SpaceLab::new(8 * GB).await;
    lab.add_game("a").await;
    lab.state.scheduler.start_background_loops();
    lab.enqueue("a").await;
    lab.wait_for_status("a", GameStatus::Failed).await;
    let error = lab.game("a").await.error_diagnosis.unwrap();
    assert!(error.starts_with("Not enough disk space"), "{error}");
    assert!(error.contains("at least 10.7 GB") && error.contains("3.3 GB are missing"), "{error}");
    assert!(lab.started().is_empty());
    assert_eq!(lab.state.scheduler.queue_len().await, 0);
}

#[tokio::test]
async fn a_job_that_waits_for_space_can_be_cancelled() {
    let lab = SpaceLab::new(15 * GB).await;
    lab.add_game("a").await;
    lab.add_game("b").await;
    lab.state.scheduler.start_background_loops();
    lab.enqueue("a").await;
    lab.wait_until_started(1).await;
    lab.enqueue("b").await;
    lab.wait_until_waiting("b").await;

    lab.state.scheduler.cancel_build("b").await.unwrap();
    let game = lab.game("b").await;
    assert_ne!(game.status, GameStatus::Queued);
    assert_ne!(game.progress_label.as_deref(), Some("Waiting for disk space"));
    lab.runner.permits.add_permits(2);
    lab.wait_for_status("a", GameStatus::Ready).await;
    tokio::time::sleep(A_WHILE).await;
    assert_eq!(lab.started(), ["a"]);
}

#[tokio::test]
async fn cancelling_a_running_build_frees_its_space() {
    let lab = SpaceLab::new(15 * GB).await;
    lab.add_game("a").await;
    lab.add_game("b").await;
    lab.state.scheduler.start_background_loops();
    lab.enqueue("a").await;
    lab.wait_until_started(1).await;
    lab.enqueue("b").await;
    lab.wait_until_waiting("b").await;
    lab.state.scheduler.cancel_build("a").await.unwrap();
    lab.wait_until_started(2).await;
    assert_eq!(lab.started(), ["a", "b"]);
}

#[tokio::test]
async fn a_small_build_does_not_overtake_one_that_waits_for_space() {
    let lab = SpaceLab::new(15 * GB).await;
    // The small one fits next to "a", but not next to the large one
    for (id, gigabytes) in [("a", 9), ("large", 12), ("small", 4)] {
        lab.add_game(id).await;
        lab.set_usage(id, gigabytes * GB, None, "2026-01-01T00:00:00Z").await;
    }
    lab.state.scheduler.start_background_loops();
    lab.enqueue("a").await;
    lab.wait_until_started(1).await;
    lab.enqueue("large").await;
    lab.wait_until_waiting("large").await;
    // The large one would wait for longer if the small one used the free space
    lab.enqueue("small").await;
    lab.wait_until_waiting("small").await;
    let log = lab.log_of("small").await;
    assert!(log.contains("the build of Game large, which goes first"), "{log}");
    lab.runner.permits.add_permits(1);
    lab.wait_until_started(2).await;
    assert_eq!(lab.started()[1], "large");
}

#[tokio::test]
async fn a_job_that_waits_for_space_survives_a_restart() {
    let old = SpaceLab::new(15 * GB).await;
    old.add_game("a").await;
    old.add_game("b").await;
    old.state.scheduler.start_background_loops();
    old.enqueue("a").await;
    old.wait_until_started(1).await;
    old.enqueue("b").await;
    old.wait_until_waiting("b").await;

    let lab = old.restart().await;
    assert_eq!(lab.game("b").await.status, GameStatus::Queued);
    lab.state.scheduler.start_background_loops();
    lab.runner.permits.add_permits(2);
    lab.wait_for_status("b", GameStatus::Ready).await;
    assert_eq!(lab.runner.most_running.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn quiet_hours_also_stop_a_job_that_waits_for_space() {
    let lab = SpaceLab::new(15 * GB).await;
    lab.add_game("a").await;
    lab.add_game("b").await;
    lab.state.scheduler.start_background_loops();
    lab.enqueue("a").await;
    lab.wait_until_started(1).await;
    lab.enqueue("b").await;
    lab.wait_until_waiting("b").await;

    let quiet = always_quiet();
    lab.settings.save_settings(&quiet).await.unwrap();
    lab.state.scheduler.notify_settings_changed();
    let is_paused = |label: &str| label.starts_with("Paused during quiet hours");
    lab.wait_until("b", |game| game.progress_label.as_deref().is_some_and(is_paused)).await;
    lab.runner.permits.add_permits(2);
    lab.wait_for_status("a", GameStatus::Ready).await;
    tokio::time::sleep(A_WHILE).await;
    assert_eq!(lab.started(), ["a"]);

    let awake = AppSettings { quiet_enabled: false, ..quiet };
    lab.settings.save_settings(&awake).await.unwrap();
    lab.state.scheduler.notify_settings_changed();
    lab.wait_for_status("b", GameStatus::Ready).await;
}

/// Requests a build of "a", which needs 10 GB plus 2 GB for each platform. Its job is reserving
/// its space, and does not go on until the result is dropped.
async fn hold_reservation<'a>(
    lab: &'a SpaceLab,
    force: bool,
    platforms: &[TargetOs],
) -> MutexGuard<'a, ()> {
    let mut settings = lab.settings.get_settings().await.unwrap();
    settings.target_os = TargetOsFlags { windows: true, linux: true, steamdeck: true, macos: false };
    lab.settings.save_settings(&settings).await.unwrap();
    lab.state.scheduler.start_background_loops();
    wait_for("the first read of the caches", || lab.state.space.cache_bytes().is_some()).await;
    lab.add_game_with("a", |game| {
        game.rom_path = Some("missing.zip".to_string());
        game.rom_size_bytes = 2 * GB;
    })
    .await;
    let held = lab.meter.reading.lock().await;
    let reads = lab.meter.folder_reads();
    request(lab, force, platforms).await;
    wait_for("the reservation", || lab.meter.folder_reads() > reads).await;
    held
}

async fn request(lab: &SpaceLab, force: bool, platforms: &[TargetOs]) {
    let scheduler = &lab.state.scheduler;
    scheduler.enqueue_targets("a".to_string(), force, platforms.to_vec()).await.unwrap();
}

#[tokio::test]
async fn a_job_that_changes_while_it_reserves_its_space_reserves_it_again() {
    use TargetOs::{Linux, Steamdeck, Windows};
    for is_cancelled in [true, false] {
        let lab = SpaceLab::new(20 * GB).await;
        let held = hold_reservation(&lab, false, &[Windows]).await;
        if is_cancelled {
            lab.state.scheduler.cancel_build("a").await.unwrap();
            request(&lab, false, &[Linux, Steamdeck]).await;
        } else {
            request(&lab, false, &[Linux]).await;
        }
        drop(held);
        lab.wait_until_started(1).await;

        // 14 GB of 20 are for the build and 1 GB stays free
        let file = |bytes| {
            let holder = SpaceHolder::Upload { file_name: "rom.zip".to_string() };
            lab.state.space.reserve(SpaceRequest::temporary(holder, DiskPlace::Work, bytes))
        };
        assert!(file(6 * GB).await.is_err(), "reserved for one platform");
        file(4 * GB).await.unwrap();
        lab.runner.permits.add_permits(2);
        lab.wait_for_status("a", GameStatus::Ready).await;
        let platforms = lab.runner.platforms.lock().unwrap().clone();
        let expected = if is_cancelled { [Linux, Steamdeck] } else { [Windows, Linux] };
        assert_eq!(platforms, expected);
    }
}

#[tokio::test]
async fn a_new_job_does_not_fail_or_wait_because_of_the_cancelled_one() {
    use TargetOs::{Linux, Steamdeck, Windows};
    // The three platforms never fit in the first disk, and in the second one they have to wait
    for (total, reserved) in [(15, 0), (20, 5)] {
        let lab = SpaceLab::new(total * GB).await;
        let holder = SpaceHolder::Upload { file_name: "rom.zip".to_string() };
        let upload = SpaceRequest::temporary(holder, DiskPlace::Work, reserved * GB);
        let _upload = lab.state.space.reserve(upload).await.unwrap();
        let held = hold_reservation(&lab, false, &[Windows, Linux, Steamdeck]).await;
        lab.state.scheduler.cancel_build("a").await.unwrap();
        request(&lab, false, &[Windows]).await;
        drop(held);
        lab.runner.permits.add_permits(1);
        lab.wait_until_started(1).await;
        lab.wait_for_status("a", GameStatus::Ready).await;
        let log = lab.log_of("a").await;
        assert!(!log.contains("disk space"), "{log}");
    }
}

#[tokio::test]
async fn a_new_job_does_not_skip_the_quiet_hours_like_the_cancelled_one() {
    let lab = SpaceLab::new(20 * GB).await;
    lab.settings.save_settings(&always_quiet()).await.unwrap();
    let held = hold_reservation(&lab, true, &[TargetOs::Windows]).await;
    lab.state.scheduler.cancel_build("a").await.unwrap();
    request(&lab, false, &[TargetOs::Windows]).await;
    drop(held);
    tokio::time::sleep(A_WHILE).await;
    assert_eq!(lab.game("a").await.status, GameStatus::Queued);
    assert!(lab.started().is_empty());
}

#[tokio::test]
async fn a_job_that_waits_does_not_stop_one_that_uses_another_disk() {
    let lab = SpaceLab::with_config(15 * GB, |config| {
        config.build_runner = "worker".to_string();
        config.worker_dir = Some(config.data_dir.join("worker"));
    })
    .await;
    lab.meter.mount(&lab.tmp.path().join("worker"), 15 * GB);
    for id in ["a", "b", "far"] {
        lab.add_game(id).await;
    }
    lab.runner.worker_games.lock().unwrap().insert("far".to_string());
    lab.state.scheduler.start_background_loops();
    lab.enqueue("a").await;
    lab.wait_until_started(1).await;
    lab.enqueue("b").await;
    lab.wait_until_waiting("b").await;
    lab.enqueue("far").await;
    lab.wait_until_started(2).await;
    assert_eq!(lab.started(), ["a", "far"]);
}

#[tokio::test]
async fn a_large_new_game_does_not_wait_for_a_tiny_upload_that_failed() {
    let lab = SpaceLab::with_config(78 * GB, |config| config.build_size_bytes = None).await;
    let holder = SpaceHolder::Upload { file_name: "tiny.zip".to_string() };
    let upload = SpaceRequest::temporary(holder, DiskPlace::Work, 300 * 1024);
    let _upload = lab.state.space.reserve(upload).await.unwrap();
    lab.add_game_with("large", |game| {
        game.rom_path = Some("missing.zip".to_string());
        game.rom_size_bytes = 22 * GB;
    })
    .await;
    lab.add_game("next").await;
    lab.state.scheduler.start_background_loops();
    lab.enqueue("large").await;
    lab.wait_until_started(1).await;
    let log = lab.log_of("large").await;
    assert!(log.contains("Disk space may not be enough"), "{log}");
    assert!(!log.contains("Waiting for disk space"), "{log}");

    // Another guess still waits for this one
    lab.enqueue("next").await;
    lab.wait_until_waiting("next").await;
    assert_eq!(lab.started(), ["large"]);
}

#[tokio::test]
async fn the_log_says_which_package_a_build_waits_for() {
    let lab = SpaceLab::new(15 * GB).await;
    lab.add_game("a").await;
    let package = lab.state.config.work_dir.join("package.zip");
    lab.meter.put(package.clone(), 6 * GB);
    let holder = SpaceHolder::Package { file_name: "game-v1.zip".to_string() };
    let held = lab.state.space.hold_existing(holder, DiskPlace::Work, 6 * GB);
    lab.state.scheduler.start_background_loops();
    lab.enqueue("a").await;
    lab.wait_until_waiting("a").await;
    let log = lab.log_of("a").await;
    assert!(log.contains("the package game-v1.zip, which waits for its upload"), "{log}");

    // Without any other event
    std::fs::remove_file(package).unwrap();
    drop(held);
    lab.wait_until_started(1).await;
}

#[tokio::test]
async fn space_that_is_freed_while_it_is_compared_does_not_fail_the_build() {
    let lab = SpaceLab::new(15 * GB).await;
    lab.add_game("a").await;
    let package = lab.state.config.work_dir.join("package.zip");
    lab.meter.put(package.clone(), 6 * GB);
    let holder = SpaceHolder::Package { file_name: "game-v1.zip".to_string() };
    let held = lab.state.space.hold_existing(holder, DiskPlace::Work, 6 * GB);
    lab.state.scheduler.start_background_loops();
    lab.enqueue("a").await;
    lab.wait_until_waiting("a").await;

    // The next try stops after it reads the disk, to read the folder of a game that it does not know
    lab.add_game("b").await;
    let reading = lab.meter.reading.lock().await;
    let reads = lab.meter.folder_reads();
    lab.state.scheduler.notify_settings_changed();
    wait_for("the read of the folder", || lab.meter.folder_reads() > reads).await;
    std::fs::remove_file(package).unwrap();
    drop(held);
    drop(reading);

    lab.wait_until("a", |game| game.status != GameStatus::Queued).await;
    let game = lab.game("a").await;
    assert_ne!(game.status, GameStatus::Failed, "{:?}", game.logs);
    lab.wait_until_started(1).await;
}

#[tokio::test]
async fn bytes_that_are_written_while_they_are_compared_are_not_free() {
    let lab = SpaceLab::new(20 * GB).await;
    lab.state.scheduler.start_background_loops();
    wait_for("the first read of the caches", || lab.state.space.cache_bytes().is_some()).await;
    let holder = SpaceHolder::Upload { file_name: "game.zip".to_string() };
    let request = SpaceRequest::temporary(holder, DiskPlace::Work, 10 * GB);
    let upload = lab.state.space.reserve(request).await.unwrap();
    lab.add_game("a").await;
    lab.state.space.cache_size("a").await;

    // The build asks for 1 GB too much, and stops after it reads the disk
    lab.add_game("b").await;
    let reading = lab.meter.reading.lock().await;
    let reads = lab.meter.folder_reads();
    lab.enqueue("a").await;
    wait_for("the read of the folder", || lab.meter.folder_reads() > reads).await;
    lab.meter.put(lab.state.config.work_dir.join("upload.zip"), 10 * GB);
    upload.set_written(DiskPlace::Work, 10 * GB);
    drop(reading);

    lab.wait_until_waiting("a").await;
    assert!(lab.started().is_empty());
}

#[tokio::test]
async fn an_upload_is_not_refused_for_space_that_is_freed_while_it_is_compared() {
    let lab = SpaceLab::new(15 * GB).await;
    let package = lab.state.config.work_dir.join("package.zip");
    lab.meter.put(package.clone(), 6 * GB);
    let holder = SpaceHolder::Package { file_name: "game-v1.zip".to_string() };
    let held = lab.state.space.hold_existing(holder, DiskPlace::Work, 6 * GB);
    lab.add_game("b").await;

    let reading = lab.meter.reading.lock().await;
    let space = Arc::clone(&lab.state.space);
    let upload = tokio::spawn(async move {
        let holder = SpaceHolder::Upload { file_name: "game.zip".to_string() };
        space.reserve(SpaceRequest::temporary(holder, DiskPlace::Work, 10 * GB)).await.map(drop)
    });
    wait_for("the read of the folder", || lab.meter.folder_reads() > 0).await;
    std::fs::remove_file(package).unwrap();
    drop(held);
    drop(reading);

    upload.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_build_only_fails_for_its_space_when_nothing_else_is_working() {
    let lab = SpaceLab::new(20 * GB).await;
    lab.meter.set_other_bytes(lab.tmp.path(), 15 * GB); // it never fits
    lab.add_game("a").await;
    // Other work starts and ends in every comparison
    let space = Arc::clone(&lab.state.space);
    lab.before_disk_reads(move || {
        let holder = SpaceHolder::Upload { file_name: "game.zip".to_string() };
        drop(space.hold_existing(holder, DiskPlace::Work, 0));
    });
    lab.state.scheduler.start_background_loops();
    lab.enqueue("a").await;
    lab.wait_until("a", |game| {
        let is_waiting = game.progress_label.as_deref() == Some("Waiting for disk space");
        is_waiting || game.status == GameStatus::Failed
    })
    .await;
    assert_eq!(lab.game("a").await.status, GameStatus::Queued, "it did not wait");

    // Now nothing else could free space
    *lab.meter.before_disk_read.lock().unwrap() = None;
    lab.wait_for_status("a", GameStatus::Failed).await;
}

/// An upload of 10 GB that has written 6 GB.
async fn half_written_upload(lab: &SpaceLab) -> (DiskReservation, PathBuf) {
    let holder = SpaceHolder::Upload { file_name: "game.zip".to_string() };
    let request = SpaceRequest::temporary(holder, DiskPlace::Work, 10 * GB);
    let upload = lab.state.space.reserve(request).await.unwrap();
    let file = lab.state.config.work_dir.join("upload.zip");
    lab.meter.put(file.clone(), 6 * GB);
    upload.set_written(DiskPlace::Work, 6 * GB);
    (upload, file)
}

#[tokio::test]
async fn bytes_that_are_deleted_while_they_are_compared_have_to_be_written_again() {
    let lab = SpaceLab::new(20 * GB).await;
    let (upload, file) = half_written_upload(&lab).await;
    lab.add_game("a").await;
    let upload = Arc::new(upload);
    let own_upload = Arc::clone(&upload);
    lab.before_disk_reads(move || {
        if std::fs::remove_file(&file).is_ok() {
            own_upload.set_written(DiskPlace::Work, 0);
        }
    });
    lab.state.scheduler.start_background_loops();
    lab.enqueue("a").await;

    // Before and after the deletion, 1 GB is missing
    lab.wait_until_waiting("a").await;
    assert!(lab.started().is_empty());
}

#[tokio::test]
async fn a_build_waits_while_other_work_needs_more_in_every_comparison() {
    let lab = SpaceLab::new(30 * GB).await;
    let (upload, _file) = half_written_upload(&lab).await;
    lab.add_game("a").await;
    let mut written = 6 * GB;
    lab.before_disk_reads(move || {
        written -= 1;
        upload.set_written(DiskPlace::Work, written);
    });
    lab.state.scheduler.start_background_loops();
    lab.enqueue("a").await;
    lab.wait_until_waiting("a").await;
    assert!(lab.started().is_empty());
    let log = lab.log_of("a").await;
    assert!(log.contains("Waiting for disk space: other work is using the disk of the work folder"), "{log}");
    assert!(!log.contains("missing"), "{log}");

    let holder = SpaceHolder::Upload { file_name: "other.zip".to_string() };
    let request = SpaceRequest::temporary(holder, DiskPlace::Work, GB);
    let error = lab.state.space.reserve(request).await.unwrap_err().file_error();
    assert_eq!(error.code, ErrorCode::DiskBusy);
    assert!(!error.to_string().contains("missing"), "{error}");

    *lab.meter.before_disk_read.lock().unwrap() = None;
    lab.wait_until_started(1).await;
}

#[tokio::test]
async fn a_build_does_not_wait_because_an_upload_writes_all_the_time() {
    let lab = SpaceLab::new(30 * GB).await;
    let (upload, _file) = half_written_upload(&lab).await;
    lab.add_game("a").await;
    let mut written = 6 * GB;
    lab.before_disk_reads(move || {
        written += 1;
        upload.set_written(DiskPlace::Work, written);
    });
    lab.state.scheduler.start_background_loops();
    lab.enqueue("a").await;
    lab.wait_until_started(1).await;
    assert!(!lab.log_of("a").await.contains("Waiting for disk space"));
}

#[tokio::test]
async fn an_upload_sees_a_build_that_starts_or_stops_to_wait_while_it_is_compared() {
    for is_waiting_before in [false, true] {
        let lab = SpaceLab::new(20 * GB).await;
        lab.add_game("a").await;
        let game = lab.game("a").await;
        let space = Arc::clone(&lab.state.space);
        let wait = move || {
            let refusal = SpaceRefusal {
                reason: RefusalReason::InUse,
                place: DiskPlace::Work,
                needed_bytes: 10 * GB,
                missing_bytes: GB,
                holders: Vec::new(),
            };
            let plan = SpacePlan::single(PlaceBytes::of(DiskPlace::Work, 10 * GB));
            space.set_waiting(&game, plan, &refusal);
        };
        if is_waiting_before {
            wait();
            let space = Arc::clone(&lab.state.space);
            lab.before_disk_reads(move || {
                space.retain_waiting(|_| false);
            });
        } else {
            lab.before_disk_reads(wait);
        }
        let holder = SpaceHolder::Upload { file_name: "game.zip".to_string() };
        let request = SpaceRequest::temporary(holder, DiskPlace::Work, 10 * GB);
        let upload = lab.state.space.reserve(request).await;
        assert_eq!(upload.is_ok(), is_waiting_before, "{upload:?}");
    }
}

#[tokio::test]
async fn a_build_deletes_the_oldest_idle_cache_and_says_so() {
    let lab = SpaceLab::new(20 * GB).await;
    lab.add_cache("old", 5 * GB, "2026-01-01T00:00:00Z").await;
    lab.add_cache("new", 5 * GB, "2026-02-01T00:00:00Z").await;
    lab.add_game("a").await;
    lab.state.scheduler.start_background_loops();
    lab.enqueue("a").await;
    lab.wait_until_started(1).await;
    assert!(!lab.cache_file("old").exists());
    assert!(lab.cache_file("new").exists());
    lab.runner.permits.add_permits(1);
    lab.wait_for_status("a", GameStatus::Ready).await;
    let log = lab.log_of("a").await;
    assert!(log.contains("Deleted the build cache of Game old (5.4 GB)"), "{log}");
}

#[tokio::test]
async fn the_cache_of_a_running_game_is_never_deleted() {
    let lab = SpaceLab::new(20 * GB).await;
    lab.add_cache("a", 5 * GB, "2026-01-01T00:00:00Z").await;
    lab.add_game("b").await;
    lab.state.scheduler.start_background_loops();
    lab.enqueue("a").await;
    lab.wait_until_started(1).await;
    // Only the cache of the running game could make room
    lab.meter.set_other_bytes(lab.tmp.path(), 5 * GB);
    lab.enqueue("b").await;
    lab.wait_until_waiting("b").await;
    assert!(lab.cache_file("a").exists());
    assert_eq!(lab.started(), ["a"]);

    lab.runner.permits.add_permits(2);
    lab.wait_for_status("b", GameStatus::Ready).await;
    assert!(!lab.cache_file("a").exists(), "it was idle at the end, and its space was needed");
}

#[tokio::test]
async fn the_next_estimate_comes_from_what_the_last_build_used() {
    let lab = SpaceLab::new(15 * GB).await;
    lab.add_game("a").await;
    lab.runner.writes.lock().unwrap().insert("a".to_string(), 3 * GB);
    lab.runner.permits.add_permits(10);
    lab.state.scheduler.start_background_loops();
    lab.enqueue("a").await;
    lab.wait_for_status("a", GameStatus::Ready).await;
    lab.wait_until_idle().await; // the row is stored before the job ends, but after its status
    let usage = lab.usage.find("a").await.unwrap().unwrap();
    assert!(usage.is_complete);
    assert_eq!(usage.peak_bytes / GB, 3);
    assert_eq!(usage.clean_peak_bytes, Some(usage.peak_bytes));

    // Far from the 10 GB of the configuration
    lab.meter.set_other_bytes(lab.tmp.path(), 9 * GB);
    lab.enqueue("a").await;
    lab.wait_until_started(2).await;
}

#[tokio::test]
async fn minimal_mode_deletes_the_cache_after_each_build() {
    for mode in [BuildCacheMode::Automatic, BuildCacheMode::Minimal] {
        let lab = SpaceLab::new(50 * GB).await;
        let settings = AppSettings { build_cache_mode: mode, ..Default::default() };
        lab.settings.save_settings(&settings).await.unwrap();
        lab.add_game("a").await;
        lab.runner.writes.lock().unwrap().insert("a".to_string(), 3 * GB);
        lab.runner.permits.add_permits(1);
        lab.state.scheduler.execute_build_job("a".to_string()).await;
        assert_eq!(lab.game("a").await.status, GameStatus::Ready);
        assert_eq!(lab.cache_file("a").exists(), mode == BuildCacheMode::Automatic);
    }
}

#[tokio::test]
async fn a_disk_that_cannot_be_measured_stops_nothing() {
    let lab = SpaceLab::new(GB).await;
    lab.meter.set_readable(lab.tmp.path(), false);
    lab.add_game("a").await;
    lab.add_game("b").await;
    lab.state.scheduler.start_background_loops();
    lab.enqueue("a").await;
    lab.enqueue("b").await;
    lab.wait_until_started(2).await;
    for _ in 0..5 {
        lab.state.space.watch_builds().await;
    }
    lab.runner.permits.add_permits(2);
    lab.wait_for_status("a", GameStatus::Ready).await;
    lab.wait_for_status("b", GameStatus::Ready).await;
}

#[tokio::test]
async fn a_build_that_fills_the_disk_is_stopped_and_says_why() {
    let lab = SpaceLab::new(20 * GB).await;
    lab.add_game("a").await;
    lab.runner.writes.lock().unwrap().insert("a".to_string(), 12 * GB);
    lab.state.scheduler.start_background_loops();
    lab.enqueue("a").await;
    lab.wait_until_started(1).await;
    lab.meter.set_other_bytes(lab.tmp.path(), 8 * GB); // nothing is free
    lab.state.space.watch_builds().await;
    lab.wait_for_status("a", GameStatus::Failed).await;
    let error = lab.game("a").await.error_diagnosis.unwrap();
    assert!(error.contains("stopped because the disk"), "{error}");
}

#[tokio::test]
async fn a_package_that_fills_the_disk_of_the_server_is_stopped_and_deleted() {
    let lab = SpaceLab::with_config(20 * GB, |config| {
        config.build_runner = "worker".to_string();
        config.worker_dir = Some(config.data_dir.join("worker"));
    })
    .await;
    lab.meter.mount(&lab.tmp.path().join("worker"), 50 * GB);
    lab.runner.worker_games.lock().unwrap().insert("a".to_string());
    lab.runner.output_bytes.store(GB, Ordering::SeqCst);
    lab.add_game("a").await;
    lab.runner.permits.add_permits(1);
    lab.state.scheduler.start_background_loops();
    lab.enqueue("a").await;
    let packages = || {
        let dir = std::fs::read_dir(lab.state.config.builds_dir.join("a"));
        dir.into_iter().flatten().count()
    };
    wait_for("the package", || packages() > 0).await;

    lab.meter.set_other_bytes(lab.tmp.path(), 20 * GB);
    // Again and again, like the server: a package that has just started has nothing to stop yet
    let stopped = async {
        while lab.game("a").await.status != GameStatus::Failed {
            lab.state.space.watch_builds().await;
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(60), stopped).await.expect("it was not stopped");
    let error = lab.game("a").await.error_diagnosis.unwrap();
    assert!(error.contains("disk of the builds folder was almost full"), "{error}");
    assert_eq!(packages(), 0);
}

/// Adds the game "a", with its encrypted ROM in the cloud.
async fn add_cloud_game(lab: &SpaceLab) {
    const PASSWORD: &str = "SampleZip99!";
    let plain = lab.tmp.path().join("plain.zip");
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("0100000000010000/exefs/main.nso", SimpleFileOptions::default()).unwrap();
    zip.write_all(b"synthetic test data").unwrap();
    std::fs::write(&plain, zip.finish().unwrap().into_inner()).unwrap();
    let encrypted = lab.tmp.path().join("encrypted.zip");
    encrypt_zip_aes256_streaming(&plain, &encrypted, None, PASSWORD).unwrap();
    lab.drive.seed_file("rom", "rom.zip", "roms", std::fs::read(encrypted).unwrap());
    let cloud = CloudConfig {
        storage_backend: StorageBackendMode::Cloud,
        connected: true,
        client_id: Some("fake-client-id".to_string()),
        client_secret_raw: Some("fake-secret".to_string()),
        refresh_token_raw: Some("fake-refresh".to_string()),
        zip_password_raw: Some(PASSWORD.to_string()),
        ..Default::default()
    };
    lab.settings.save_settings(&AppSettings { cloud, ..Default::default() }).await.unwrap();
    lab.add_game_with("a", |game| {
        game.rom_path = Some("cloud://google_drive/rom".to_string());
        game.rom_size_bytes = 2 * GB;
        game.rom_encrypted = true;
    })
    .await;
}

#[tokio::test]
async fn the_encrypted_copy_of_a_rom_is_deleted_as_soon_as_it_is_decrypted() {
    let lab = SpaceLab::new(50 * GB).await;
    add_cloud_game(&lab).await;
    lab.state.scheduler.start_background_loops();
    lab.enqueue("a").await;
    lab.wait_until_started(1).await;
    let rom_dir: PathBuf = lab.state.config.work_dir.join("a/rom");
    let copies: Vec<_> = std::fs::read_dir(rom_dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(copies, ["rom_build_plain.zip"]);
    lab.runner.permits.add_permits(1);
    lab.wait_for_status("a", GameStatus::Ready).await;
}

#[tokio::test]
async fn only_an_encrypted_rom_of_the_cloud_needs_space_to_decrypt_it() {
    // For a ROM of 2 GB and a small build, but not for a second copy of the ROM
    let lab = SpaceLab::with_config(9 * GB / 2, |config| config.build_size_bytes = None).await;
    add_cloud_game(&lab).await;
    lab.state.scheduler.start_background_loops();
    lab.enqueue("a").await;
    lab.wait_for_status("a", GameStatus::Failed).await;
    assert_eq!(lab.started(), [""; 0]);

    let mut plain = lab.game("a").await;
    plain.rom_encrypted = false;
    lab.games.upsert(&plain).await.unwrap();
    lab.enqueue("a").await;
    lab.wait_until_started(1).await;
}

/// Everything that the web is told about "a" once its job starts.
async fn shown_since_the_start(lab: &SpaceLab) -> Vec<(GameStatus, Option<String>)> {
    let space = lab.state.space.reserve(SpaceRequest::temporary(
        SpaceHolder::Upload { file_name: "other.zip".to_string() },
        DiskPlace::Work,
        45 * GB,
    ));
    let space = space.await.unwrap();
    lab.state.scheduler.start_background_loops();
    lab.enqueue("a").await;
    lab.wait_until_waiting("a").await;
    let mut events = lab.state.sse_tx.subscribe();
    drop(space);
    lab.wait_until_started(1).await;
    let mut shown = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let SseEvent::GameUpdated(game) = event {
            shown.push((game.status, game.progress_label));
        }
    }
    shown
}

#[tokio::test]
async fn a_job_that_waited_for_space_says_what_it_does_when_it_starts() {
    let lab = SpaceLab::new(50 * GB).await;
    add_cloud_game(&lab).await;
    let shown = shown_since_the_start(&lab).await;
    assert_eq!(shown[0], (GameStatus::Queued, None), "it can still wait for the runner");
    let is_waiting = |label: &Option<String>| label.as_deref() == Some("Waiting for disk space");
    assert!(!shown.iter().any(|(_, label)| is_waiting(label)), "{shown:?}");

    let copying = ["Downloading the ROM...", "Decrypting the ROM..."];
    let first = shown.iter().position(|(_, label)| label.as_deref() == Some(copying[0]));
    let steps = &shown[first.expect("the download is shown")..];
    for (step, label) in steps.iter().zip(copying) {
        assert_eq!(*step, (GameStatus::Preparing, Some(label.to_string())));
    }
    assert_eq!(steps[2].0, GameStatus::Recompiling);
    lab.runner.permits.add_permits(1);
    lab.wait_for_status("a", GameStatus::Ready).await;
}

#[tokio::test]
async fn a_download_that_fills_the_disk_is_stopped_and_says_why() {
    let lab = SpaceLab::new(50 * GB).await;
    add_cloud_game(&lab).await;
    let _download = lab.drive.downloading.lock().await; // it never ends
    lab.state.scheduler.start_background_loops();
    lab.enqueue("a").await;
    let copy = lab.state.config.work_dir.join("a/rom/rom_cloud_tmp.zip");
    wait_for("the download", || copy.exists()).await;
    lab.meter.set_other_bytes(lab.tmp.path(), 50 * GB);
    let watching = async {
        loop {
            lab.state.space.watch_builds().await; // stops it once its size is read, after a second
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::select! {
        _ = lab.wait_until_idle() => {}
        () = watching => {}
    }
    let game = lab.game("a").await;
    assert_eq!(game.status, GameStatus::Failed);
    let error = game.error_diagnosis.unwrap();
    assert!(error.contains("disk of the work folder was almost full"), "{error}");
    assert!(lab.started().is_empty() && !copy.exists());
}

#[tokio::test]
async fn a_package_that_waits_for_google_drive_keeps_its_space_until_it_is_stored() {
    let lab = SpaceLab::new(40 * GB).await;
    add_cloud_game(&lab).await;
    lab.runner.permits.add_permits(1);
    lab.drive.fail_uploads(true);
    let uploads = lab.drive.uploaded_count();
    lab.state.scheduler.execute_build_job("a".to_string()).await;
    let waiting = lab.state.cloud_packages.of_game("a").await.unwrap();
    assert_eq!((waiting.len(), waiting[0].attempts), (1, 1));

    // One byte more than what is free, which only fits once the package goes away
    let free = lab.meter.free_bytes(lab.tmp.path());
    let too_much = || {
        let holder = SpaceHolder::Upload { file_name: "game.zip".to_string() };
        SpaceRequest::temporary(holder, DiskPlace::Work, free - GB + 1)
    };
    let refusal = lab.state.space.reserve(too_much()).await.err().unwrap();
    let holders: Vec<_> = refusal.holders.iter().map(|(name, _)| name.as_str()).collect();
    let expected = format!("the package {}, which waits for its upload", waiting[0].build.file_name);
    assert_eq!(holders, [expected]);

    lab.drive.fail_uploads(false);
    // The database adds the stored build to its game, and the games in memory do not
    let build = waiting[0].build.clone();
    let add_build = &mut |game: &mut Game| {
        game.builds = vec![build.clone()];
        true
    };
    lab.games.update("a", add_build).await.unwrap();
    lab.state.scheduler.upload_due(chrono::Utc::now() + chrono::TimeDelta::minutes(2)).await;
    assert_eq!(lab.drive.uploaded_count(), uploads + 1);
    assert_eq!(lab.game("a").await.status, GameStatus::Ready);
    assert_eq!(lab.started().len(), 1);
    assert!(lab.state.space.reserve(too_much()).await.is_ok());
}
