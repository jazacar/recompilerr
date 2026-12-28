mod fakes;

use std::path::Path;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::Value;
use tempfile::TempDir;
use tower::ServiceExt;

use recompilerr_server::api::router::build_router;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::model::app_settings::AppSettings;
use recompilerr_server::data::model::server_status::ServerStatus;
use recompilerr_server::data::model::storage_stats::StorageStats;
use recompilerr_server::data::model::target_os_flags::TargetOsFlags;
use recompilerr_server::data::model::user::User;
use recompilerr_server::data::model::user_role::UserRole;
use recompilerr_server::data::repo::user_repository::UserRepository;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use recompilerr_server::util::crypto::sign_jwt;
use recompilerr_server::util::file_storage::{
    compute_storage_stats, compute_storage_stats_with, dir_size_bytes, DiskVolume, VolumeId,
};

use fakes::fake_ai_provider::FakeAiProvider;
use fakes::fake_artifact_repository::FakeArtifactRepository;
use fakes::fake_build_runner::FakeBuildRunner;
use fakes::fake_game_repository::FakeGameRepository;
use fakes::fake_settings_repository::FakeSettingsRepository;
use fakes::fake_user_repository::FakeUserRepository;

fn write_bytes(path: impl AsRef<Path>, size: usize) {
    let path = path.as_ref();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, vec![0xAB; size]).unwrap();
}

fn volume(id: u64, total_bytes: u64, free_bytes: u64) -> DiskVolume {
    #[cfg(unix)]
    let vol_id = VolumeId::Unix { dev: id, fsid: id * 100 };
    #[cfg(not(unix))]
    let vol_id = VolumeId::MountPoint(std::path::PathBuf::from(format!("/mnt/disk-{id}")));
    DiskVolume {
        id: vol_id,
        total_bytes,
        free_bytes,
    }
}

#[test]
fn single_disk_without_worker_reports_other_bytes_accurately() {
    let tmp = TempDir::new().unwrap();
    let config = ServerConfig::for_temp_dir(tmp.path(), true).unwrap();

    write_bytes(config.roms_dir.join("game.zip"), 4_000);
    write_bytes(config.builds_dir.join("game-win64.zip"), 2_000);
    write_bytes(config.work_dir.join("repo/obj.o"), 1_000);
    // Extra server metadata under data_dir (e.g. SQLite DB/WAL, logs, covers) falls into other_bytes
    write_bytes(config.data_dir.join("recompilerr.db"), 500);

    let disk = volume(1, 100_000, 10_000);
    let stats = compute_storage_stats_with(&config, |_| Some(disk.clone()));

    assert_eq!(stats.total_bytes, 100_000);
    assert_eq!(stats.free_bytes, 10_000);
    assert_eq!(stats.roms_bytes, 4_000);
    assert_eq!(stats.builds_bytes, 2_000);
    assert_eq!(stats.cache_bytes, 1_000);
    assert_eq!(stats.other_bytes, 83_000);
    assert_eq!(
        stats.roms_bytes + stats.builds_bytes + stats.cache_bytes + stats.other_bytes + stats.free_bytes,
        stats.total_bytes
    );
    assert!(stats.roms_same_disk);
    assert!(stats.builds_same_disk);
    assert!(stats.work_same_disk);
    assert_eq!(stats.worker_bytes, None);
    assert_eq!(stats.worker_total_bytes, None);
    assert_eq!(stats.worker_free_bytes, None);
    assert_eq!(stats.worker_other_bytes, None);
    assert_eq!(stats.worker_same_disk, None);
    assert_eq!(stats.worker_min_free_bytes, None);
    assert_eq!(stats.worker_dir, None);
}

#[test]
fn single_disk_with_worker_exposes_worker_separately_and_preserves_disk_sum() {
    let tmp = TempDir::new().unwrap();
    let data_root = tmp.path().join("data");
    let worker_root = tmp.path().join("worker");
    let mut config = ServerConfig::for_temp_dir(&data_root, true).unwrap();
    config.build_runner = "auto".to_string();
    config.worker_dir = Some(worker_root.clone());
    config.worker_min_free_bytes = 5 * 1024 * 1024 * 1024;

    write_bytes(config.roms_dir.join("rom.zip"), 40_000);
    write_bytes(config.builds_dir.join("build.zip"), 20_000);
    write_bytes(config.work_dir.join("cache.bin"), 5_400);
    write_bytes(worker_root.join("games/g1/g1/repo/out.o"), 18_000);

    // Simulates a 123 GB root disk with 9.2 GB available (scaled to bytes).
    let root_vol = volume(1, 123_000, 9_200);
    let stats = compute_storage_stats_with(&config, |_| Some(root_vol.clone()));

    assert_eq!(stats.total_bytes, 123_000);
    assert_eq!(stats.free_bytes, 9_200);
    assert_eq!(stats.roms_bytes, 40_000);
    assert_eq!(stats.builds_bytes, 20_000);
    assert_eq!(stats.cache_bytes, 5_400);
    assert_eq!(stats.worker_bytes, Some(18_000));
    assert_eq!(stats.worker_same_disk, Some(true));
    assert_eq!(stats.worker_total_bytes, Some(123_000));
    assert_eq!(stats.worker_free_bytes, Some(9_200));
    assert_eq!(stats.worker_other_bytes, None);
    assert_eq!(stats.worker_min_free_bytes, Some(5 * 1024 * 1024 * 1024));
    assert_eq!(stats.worker_dir, Some(worker_root.display().to_string()));
    assert_eq!(stats.other_bytes, 123_000 - 9_200 - (40_000 + 20_000 + 5_400 + 18_000));
    assert_eq!(
        stats.roms_bytes
            + stats.builds_bytes
            + stats.cache_bytes
            + stats.worker_bytes.unwrap()
            + stats.other_bytes
            + stats.free_bytes,
        stats.total_bytes
    );
}

#[test]
fn nested_and_overlapping_directories_are_never_double_counted() {
    let tmp = TempDir::new().unwrap();
    let disk = volume(1, 100_000, 20_000);

    // Case 1: worker_dir nested inside work_dir
    let case1 = tmp.path().join("case1");
    let mut cfg = ServerConfig::for_temp_dir(&case1, true).unwrap();
    cfg.build_runner = "auto".to_string();
    let nested_worker = cfg.work_dir.join("worker");
    cfg.worker_dir = Some(nested_worker.clone());
    write_bytes(cfg.work_dir.join("opencode/state.json"), 1_500);
    write_bytes(nested_worker.join("games/g1/obj.o"), 6_500);

    let stats = compute_storage_stats_with(&cfg, |_| Some(disk.clone()));
    assert_eq!(stats.cache_bytes, 1_500);
    assert_eq!(stats.worker_bytes, Some(6_500));
    assert_eq!(stats.other_bytes, 80_000 - 1_500 - 6_500);

    // Case 2: worker_dir nested inside data_dir (sibling of roms/builds/work)
    let case2 = tmp.path().join("case2");
    let mut cfg2 = ServerConfig::for_temp_dir(&case2, true).unwrap();
    cfg2.build_runner = "auto".to_string();
    let data_worker = cfg2.data_dir.join("worker");
    cfg2.worker_dir = Some(data_worker.clone());
    write_bytes(cfg2.roms_dir.join("a.zip"), 2_000);
    write_bytes(cfg2.work_dir.join("b.bin"), 1_000);
    write_bytes(data_worker.join("c.o"), 4_000);

    let stats2 = compute_storage_stats_with(&cfg2, |_| Some(disk.clone()));
    assert_eq!(stats2.roms_bytes, 2_000);
    assert_eq!(stats2.cache_bytes, 1_000);
    assert_eq!(stats2.worker_bytes, Some(4_000));
    assert_eq!(stats2.other_bytes, 80_000 - 7_000);

    // Case 3: worker_dir == work_dir (worker takes precedence, cache_bytes becomes 0)
    let case3 = tmp.path().join("case3");
    let mut cfg3 = ServerConfig::for_temp_dir(&case3, true).unwrap();
    cfg3.build_runner = "auto".to_string();
    cfg3.worker_dir = Some(cfg3.work_dir.clone());
    write_bytes(cfg3.work_dir.join("shared.o"), 3_000);

    let stats3 = compute_storage_stats_with(&cfg3, |_| Some(disk.clone()));
    assert_eq!(stats3.worker_bytes, Some(3_000));
    assert_eq!(stats3.cache_bytes, 0);
    assert_eq!(stats3.other_bytes, 80_000 - 3_000);

    // Case 4: work_dir == data_dir (work excludes roms, builds, and worker)
    let case4 = tmp.path().join("case4");
    let mut cfg4 = ServerConfig::for_temp_dir(&case4, true).unwrap();
    cfg4.build_runner = "auto".to_string();
    cfg4.work_dir = cfg4.data_dir.clone();
    let w4 = cfg4.data_dir.join("worker");
    cfg4.worker_dir = Some(w4.clone());
    write_bytes(cfg4.roms_dir.join("r.zip"), 2_000);
    write_bytes(cfg4.builds_dir.join("b.zip"), 3_000);
    write_bytes(w4.join("w.o"), 4_000);
    write_bytes(cfg4.data_dir.join("misc.tmp"), 500);

    let stats4 = compute_storage_stats_with(&cfg4, |_| Some(disk.clone()));
    assert_eq!(stats4.roms_bytes, 2_000);
    assert_eq!(stats4.builds_bytes, 3_000);
    assert_eq!(stats4.worker_bytes, Some(4_000));
    // Only misc.tmp + jwt.secret (64 hex chars) inside data_dir outside roms/builds/worker
    assert!(stats4.cache_bytes >= 500 && stats4.cache_bytes < 1_000);
    assert_eq!(
        stats4.roms_bytes
            + stats4.builds_bytes
            + stats4.cache_bytes
            + stats4.worker_bytes.unwrap()
            + stats4.other_bytes
            + stats4.free_bytes,
        stats4.total_bytes
    );
}

#[test]
fn split_disk_worker_does_not_distort_data_disk_and_reports_worker_volume() {
    let tmp = TempDir::new().unwrap();
    let data_root = tmp.path().join("data");
    let worker_root = tmp.path().join("worker");
    let mut config = ServerConfig::for_temp_dir(&data_root, true).unwrap();
    config.build_runner = "auto".to_string();
    config.worker_dir = Some(worker_root.clone());

    write_bytes(config.roms_dir.join("rom.zip"), 10_000);
    write_bytes(config.builds_dir.join("build.zip"), 5_000);
    write_bytes(config.work_dir.join("tmp.bin"), 2_000);
    // Worker occupies more bytes than the entire data disk's used space to prove zero cross-mount leak
    write_bytes(worker_root.join("games/g1/cache.o"), 120_000);

    let data_vol = volume(1, 100_000, 15_000);
    let worker_vol = volume(2, 500_000, 180_000);

    let stats = compute_storage_stats_with(&config, |path| {
        if path.starts_with(&worker_root) {
            Some(worker_vol.clone())
        } else {
            Some(data_vol.clone())
        }
    });

    assert_eq!(stats.total_bytes, 100_000);
    assert_eq!(stats.free_bytes, 15_000);
    assert_eq!(stats.other_bytes, 85_000 - (10_000 + 5_000 + 2_000));
    assert_eq!(
        stats.roms_bytes + stats.builds_bytes + stats.cache_bytes + stats.other_bytes + stats.free_bytes,
        stats.total_bytes
    );

    assert_eq!(stats.worker_same_disk, Some(false));
    assert_eq!(stats.worker_bytes, Some(120_000));
    assert_eq!(stats.worker_total_bytes, Some(500_000));
    assert_eq!(stats.worker_free_bytes, Some(180_000));
    assert_eq!(stats.worker_other_bytes, Some(320_000 - 120_000));
    assert_eq!(
        stats.worker_bytes.unwrap() + stats.worker_other_bytes.unwrap() + stats.worker_free_bytes.unwrap(),
        stats.worker_total_bytes.unwrap()
    );
}

#[test]
fn split_disk_roms_does_not_subtract_from_data_disk_other_bytes() {
    let tmp = TempDir::new().unwrap();
    let data_root = tmp.path().join("data");
    let roms_mount = tmp.path().join("hdd-roms");
    let mut config = ServerConfig::for_temp_dir(&data_root, true).unwrap();
    config.roms_dir = roms_mount.clone();
    std::fs::create_dir_all(&roms_mount).unwrap();

    write_bytes(roms_mount.join("huge-rom.zip"), 200_000);
    write_bytes(config.builds_dir.join("build.zip"), 5_000);
    write_bytes(config.work_dir.join("cache.bin"), 1_000);

    let data_vol = volume(1, 100_000, 20_000);
    let roms_vol = volume(2, 4_000_000, 3_000_000);

    let stats = compute_storage_stats_with(&config, |path| {
        if path.starts_with(&roms_mount) {
            Some(roms_vol.clone())
        } else {
            Some(data_vol.clone())
        }
    });

    assert!(!stats.roms_same_disk);
    assert!(stats.builds_same_disk);
    assert!(stats.work_same_disk);
    assert_eq!(stats.roms_bytes, 200_000);
    // Only builds + cache live on data_vol, so other_bytes is 80_000 - 6_000 = 74_000.
    assert_eq!(stats.other_bytes, 74_000);
}

#[test]
fn sparse_or_compressed_files_saturate_other_bytes_to_zero() {
    let tmp = TempDir::new().unwrap();
    let config = ServerConfig::for_temp_dir(tmp.path(), true).unwrap();
    write_bytes(config.roms_dir.join("rom.zip"), 50_000);

    // Reported used space (30_000) is smaller than logical file sizes (50_000) — e.g. compression.
    let disk = volume(1, 100_000, 70_000);
    let stats = compute_storage_stats_with(&config, |_| Some(disk.clone()));
    assert_eq!(stats.other_bytes, 0);
    assert_eq!(stats.free_bytes, 70_000);
}

#[cfg(unix)]
#[test]
fn symlinks_and_cycles_are_never_followed_when_measuring_directories() {
    use std::os::unix::fs::symlink;

    let tmp = TempDir::new().unwrap();
    let roms = tmp.path().join("roms");
    let worker = tmp.path().join("worker");
    write_bytes(roms.join("rom.zip"), 50_000);
    write_bytes(worker.join("real.o"), 1_234);

    symlink(&roms, worker.join("link-to-roms")).unwrap();
    symlink(&worker, worker.join("self-loop")).unwrap();
    symlink(tmp.path().join("missing-target"), worker.join("dangling")).unwrap();

    assert_eq!(dir_size_bytes(&worker), 1_234);
}

#[cfg(unix)]
#[test]
fn btrfs_subvolumes_sharing_fsid_and_size_match_as_same_disk() {
    let subvol_a = DiskVolume {
        id: VolumeId::Unix { dev: 40, fsid: 0x1234_5678 },
        total_bytes: 500_000,
        free_bytes: 100_000,
    };
    let subvol_b = DiskVolume {
        id: VolumeId::Unix { dev: 41, fsid: 0x1234_5678 },
        total_bytes: 500_000,
        free_bytes: 100_000,
    };
    let other_disk = DiskVolume {
        id: VolumeId::Unix { dev: 42, fsid: 0x9999_0000 },
        total_bytes: 500_000,
        free_bytes: 100_000,
    };
    assert!(subvol_a.same_disk(&subvol_b));
    assert!(!subvol_a.same_disk(&other_disk));
}

#[test]
fn real_filesystem_compute_storage_stats_and_redaction_invariant() {
    let tmp = TempDir::new().unwrap();
    let data_root = tmp.path().join("data");
    let worker_root = tmp.path().join("worker");
    let mut config = ServerConfig::for_temp_dir(&data_root, true).unwrap();
    config.build_runner = "auto".to_string();
    config.worker_dir = Some(worker_root.clone());

    write_bytes(config.roms_dir.join("rom.zip"), 2_048);
    write_bytes(config.builds_dir.join("build.zip"), 1_024);
    write_bytes(config.work_dir.join("work.bin"), 512);
    write_bytes(worker_root.join("games/g1/cache.o"), 4_096);

    let stats = compute_storage_stats(&config);
    assert!(stats.total_bytes > 0);
    assert_eq!(stats.roms_bytes, 2_048);
    assert_eq!(stats.builds_bytes, 1_024);
    assert_eq!(stats.cache_bytes, 512);
    assert_eq!(stats.worker_bytes, Some(4_096));
    assert_eq!(stats.worker_same_disk, Some(true));
    assert_eq!(stats.worker_dir, Some(worker_root.display().to_string()));
    assert_eq!(
        stats.roms_bytes
            + stats.builds_bytes
            + stats.cache_bytes
            + stats.worker_bytes.unwrap()
            + stats.other_bytes
            + stats.free_bytes,
        stats.total_bytes
    );

    // Redaction must hide all worker fields and server paths while keeping byte totals intact.
    let status = ServerStatus {
        version: "test".to_string(),
        mode: "idle".to_string(),
        cpu_assigned: 2,
        cpu_total: 4,
        concurrency: 1,
        queue_count: 0,
        active_jobs: 0,
        quiet_active: false,
        quiet_resume_time: None,
        runner_mode: "worker".to_string(),
        builds_isolated: Some(true),
        worker_online: Some(true),
        ai_config_mode: Default::default(),
        target_os: TargetOsFlags::default(),
        storage: StorageStats {
            total_bytes: 100_000,
            roms_bytes: 10_000,
            builds_bytes: 5_000,
            cache_bytes: 2_000,
            build_cache_bytes: Some(1_500),
            other_bytes: 33_000,
            free_bytes: 30_000,
            roms_same_disk: true,
            builds_same_disk: true,
            work_same_disk: true,
            worker_bytes: Some(20_000),
            worker_total_bytes: Some(100_000),
            worker_free_bytes: Some(30_000),
            worker_other_bytes: None,
            worker_same_disk: Some(true),
            worker_min_free_bytes: Some(5_000),
            data_dir: "/data".to_string(),
            roms_dir: "/data/roms".to_string(),
            builds_dir: "/data/builds".to_string(),
            work_dir: "/data/work".to_string(),
            worker_dir: Some("/worker".to_string()),
        },
        storage_backend: Default::default(),
        active_cloud_provider: None,
        storage_id: None,
        cloud_connected: false,
    };

    let redacted = status.redact_for_user();
    assert_eq!(redacted.storage.data_dir, "");
    assert_eq!(redacted.storage.roms_dir, "");
    assert_eq!(redacted.storage.builds_dir, "");
    assert_eq!(redacted.storage.work_dir, "");
    assert_eq!(redacted.storage.worker_dir, None);
    assert_eq!(redacted.storage.worker_bytes, None);
    assert_eq!(redacted.storage.worker_total_bytes, None);
    assert_eq!(redacted.storage.worker_free_bytes, None);
    assert_eq!(redacted.storage.worker_other_bytes, None);
    assert_eq!(redacted.storage.worker_same_disk, None);
    assert_eq!(redacted.storage.worker_min_free_bytes, None);
    assert_eq!(redacted.storage.other_bytes, 53_000);
    assert_eq!(
        redacted.storage.roms_bytes
            + redacted.storage.builds_bytes
            + redacted.storage.cache_bytes
            + redacted.storage.other_bytes
            + redacted.storage.free_bytes,
        redacted.storage.total_bytes
    );
}

#[tokio::test]
async fn server_status_api_exposes_worker_storage_to_admin_and_redacts_for_user() {
    let tmp = TempDir::new().unwrap();
    let data_root = tmp.path().join("data");
    let worker_root = tmp.path().join("worker");
    let mut config = ServerConfig::for_temp_dir(&data_root, true).unwrap();
    config.build_runner = "auto".to_string();
    config.worker_dir = Some(worker_root.clone());
    write_bytes(worker_root.join("games/g1/obj.o"), 3_333);

    let user_repo = Arc::new(FakeUserRepository::new());
    let admin = User {
        id: "u-admin".to_string(),
        username: "admin".to_string(),
        display_name: "Admin".to_string(),
        initials: "AD".to_string(),
        role: UserRole::Admin,
        active: true,
        ai_configured: false,
        password_hash: String::new(),
        last_login_at: None,
        created_at: "2026-01-01T00:00:00Z".to_string(),
    };
    let member = User {
        id: "u-user".to_string(),
        username: "member".to_string(),
        display_name: "Member".to_string(),
        initials: "ME".to_string(),
        role: UserRole::User,
        active: true,
        ai_configured: false,
        password_hash: String::new(),
        last_login_at: None,
        created_at: "2026-01-01T00:00:00Z".to_string(),
    };
    user_repo.create(&admin).await.unwrap();
    user_repo.create(&member).await.unwrap();

    let admin_token = sign_jwt(&admin, &config.jwt_secret, true).unwrap();
    let user_token = sign_jwt(&member, &config.jwt_secret, true).unwrap();

    let state = AppState::from_parts(
        Arc::new(config),
        user_repo,
        Arc::new(FakeGameRepository::new()),
        Arc::new(FakeArtifactRepository::new()),
        Arc::new(FakeSettingsRepository::new(AppSettings::default())),
        Arc::new(ConsoleRegistry::new_default()),
        Arc::new(FakeAiProvider::found()),
        Arc::new(FakeBuildRunner::succeeding()),
    );
    let app = build_router(state);

    let fetch = |token: &str| {
        let app = app.clone();
        let auth = format!("Bearer {token}");
        async move {
            let req = Request::builder()
                .method(Method::GET)
                .uri("/api/v1/server/status")
                .header("authorization", auth)
                .body(Body::empty())
                .unwrap();
            let resp = app.oneshot(req).await.unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
            let bytes = resp.into_body().collect().await.unwrap().to_bytes();
            serde_json::from_slice::<Value>(&bytes).unwrap()
        }
    };

    let admin_json = fetch(&admin_token).await;
    assert_eq!(admin_json["storage"]["worker_bytes"], 3_333);
    assert_eq!(admin_json["storage"]["worker_dir"], worker_root.display().to_string());
    assert_eq!(admin_json["storage"]["worker_same_disk"], true);
    assert!(admin_json["storage"]["other_bytes"].is_u64());

    let user_json = fetch(&user_token).await;
    for hidden_key in [
        "worker_dir",
        "worker_bytes",
        "worker_total_bytes",
        "worker_free_bytes",
        "worker_other_bytes",
        "worker_same_disk",
        "worker_min_free_bytes",
    ] {
        assert!(
            user_json["storage"].get(hidden_key).is_none(),
            "regular user response must omit storage.{hidden_key}"
        );
    }
    for dir_key in ["data_dir", "roms_dir", "builds_dir", "work_dir"] {
        assert_eq!(user_json["storage"][dir_key], "", "storage.{dir_key}");
    }
}

#[test]
fn local_and_docker_runners_ignore_worker_dir_even_when_configured() {
    let tmp = TempDir::new().unwrap();
    let data_root = tmp.path().join("data");
    let worker_root = tmp.path().join("worker");
    write_bytes(worker_root.join("games/g1/unused.o"), 12_000);

    let disk = volume(1, 100_000, 20_000);
    for runner in ["local", "docker"] {
        let mut config = ServerConfig::for_temp_dir(&data_root, true).unwrap();
        config.build_runner = runner.to_string();
        config.worker_dir = Some(worker_root.clone());

        assert_eq!(config.effective_worker_dir(), None, "runner={runner}");
        let stats = compute_storage_stats_with(&config, |_| Some(disk.clone()));
        assert_eq!(stats.worker_bytes, None, "runner={runner}");
        assert_eq!(stats.worker_dir, None, "runner={runner}");
        assert_eq!(stats.worker_total_bytes, None, "runner={runner}");
        assert_eq!(stats.worker_free_bytes, None, "runner={runner}");
        assert_eq!(stats.worker_other_bytes, None, "runner={runner}");
        assert_eq!(stats.worker_same_disk, None, "runner={runner}");
        assert_eq!(stats.worker_min_free_bytes, None, "runner={runner}");
        assert_eq!(
            stats.roms_bytes + stats.builds_bytes + stats.cache_bytes + stats.other_bytes + stats.free_bytes,
            stats.total_bytes,
            "runner={runner}"
        );
    }

    // Explicit `worker` runner defaults to DEFAULT_WORKER_DIR when worker_dir is None (on Linux).
    let mut worker_only = ServerConfig::for_temp_dir(&data_root, true).unwrap();
    worker_only.build_runner = "worker".to_string();
    worker_only.worker_dir = None;
    #[cfg(target_os = "linux")]
    assert_eq!(
        worker_only.effective_worker_dir(),
        Some(Path::new(recompilerr_server::config::DEFAULT_WORKER_DIR))
    );
    #[cfg(not(target_os = "linux"))]
    assert_eq!(worker_only.effective_worker_dir(), None);
}
