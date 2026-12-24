mod fakes;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use chrono::Utc;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::model::app_settings::AppSettings;
use recompilerr_server::data::model::cloud_config::CloudConfig;
use recompilerr_server::data::model::cloud_provider_id::CloudProviderId;
use recompilerr_server::data::model::console_id::ConsoleId;
use recompilerr_server::data::model::game::Game;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::model::storage_backend_mode::StorageBackendMode;
use recompilerr_server::data::model::target_os_flags::TargetOsFlags;
use recompilerr_server::data::repo::game_repository::GameRepository;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::builder::build_runner::{
    BuildOutput, BuildProgress, BuildRequest, BuildRunner,
};
use recompilerr_server::engine::builder::work_cleaner::{
    clean_game, clean_on_startup, prepare_job, remove_game,
};
use recompilerr_server::engine::cloud::cloud_storage_provider::CloudStorageProvider;
use recompilerr_server::engine::cloud::cloud_storage_registry::CloudStorageRegistry;
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use recompilerr_server::util::disk_space::{check_space, free_disk_bytes, parse_df, SpaceCheck};
use tempfile::TempDir;
use tokio::sync::mpsc;

use fakes::fake_ai_provider::FakeAiProvider;
use fakes::fake_artifact_repository::FakeArtifactRepository;
use fakes::fake_cloud_provider::FakeCloudStorageProvider;
use fakes::fake_game_repository::FakeGameRepository;
use fakes::fake_settings_repository::FakeSettingsRepository;
use fakes::fake_user_repository::FakeUserRepository;

const GAME: &str = "metroid-dread";

fn put(path: PathBuf, content: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

fn files_under(dir: &Path) -> Vec<String> {
    fn walk(dir: &Path, root: &Path, out: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                if entry.file_name() != ".git" {
                    walk(&path, root, out);
                }
            } else {
                out.push(path.strip_prefix(root).unwrap().display().to_string());
            }
        }
    }
    let mut out = Vec::new();
    if dir.exists() {
        walk(dir, dir, &mut out);
    }
    out.sort();
    out
}

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "safe.directory=*"])
        .args(args)
        .output()
        .unwrap()
        .status
        .success();
    assert!(ok, "git {:?}", args);
}

struct Fixture {
    _tmp: TempDir,
    config: ServerConfig,
    game: PathBuf,
}

fn fixture() -> Fixture {
    let tmp = TempDir::new().unwrap();
    let config = ServerConfig::for_temp_dir(tmp.path(), false).unwrap();
    let game = config.work_dir.join(GAME);
    std::fs::create_dir_all(&game).unwrap();
    Fixture {
        _tmp: tmp,
        config,
        game,
    }
}

#[test]
fn test_old_layout_keeps_compiled_objects_and_loses_game_data() {
    let f = fixture();
    let old = |p: &str| f.game.join(p);
    put(old("staged-windows/game.exe"), b"MZ");
    put(old("rom_build_plain.zip"), b"PK");
    put(old("work/nsp/program.nca"), b"x");
    put(old("work/gamedata/romfs/level.szs"), b"x");
    put(old("work/gamedata/exefs/main"), b"NSO0data");
    put(old("work/tools/converter"), b"x");
    put(old("work/gamelib-obj/a.o"), b"obj");
    put(old("build-linux/CMakeCache.txt"), b"cache");
    put(old("build-linux/src/b.o"), b"obj");
    put(old("build-linux/dump.nsp"), b"x");
    put(old("notes.txt"), b"x");

    clean_game(&f.config, GAME).unwrap();
    assert_eq!(
        files_under(&f.game),
        [
            ".clean",
            "build-linux/CMakeCache.txt",
            "build-linux/src/b.o",
            "work/gamelib-obj/a.o",
        ]
    );
}

#[test]
fn test_repository_keeps_tracked_files_and_objects() {
    let f = fixture();
    let repo = f.game.join("repo");
    put(repo.join("tests/fixture.nso"), b"NSO0fixture");
    put(repo.join("romfs/patch.txt"), b"tracked");
    put(repo.join("src/main.c"), b"int main;");
    git(&repo, &["init", "-q"]);
    git(&repo, &["add", "."]);
    // A tool with its own repository inside the project
    put(repo.join("tool/sample.nca"), b"tracked by the tool");
    git(&repo.join("tool"), &["init", "-q"]);
    git(&repo.join("tool"), &["add", "."]);

    put(repo.join("dump.xci"), b"x");
    put(repo.join("assets/ROMFS/level.szs"), b"x");
    put(repo.join("extracted/main"), b"NSO0code");
    put(repo.join("extracted/card"), &[&[0u8; 0x100][..], b"HEAD"].concat());
    put(repo.join("extracted/prod.keys"), b"x");
    put(repo.join("tool/dump.nca"), b"x");
    put(repo.join("build/romfs/embed.o"), b"obj");
    put(repo.join("build/game.exe"), b"MZ");

    clean_game(&f.config, GAME).unwrap();
    assert_eq!(
        files_under(&repo),
        [
            "build/game.exe",
            "build/romfs/embed.o",
            "romfs/patch.txt",
            "src/main.c",
            "tests/fixture.nso",
            "tool/sample.nca",
        ]
    );
}

#[test]
fn test_unreadable_repository_is_left_alone() {
    let f = fixture();
    put(f.game.join("repo/.git"), b"not a repository");
    put(f.game.join("repo/maybe-tracked.nso"), b"NSO0");
    assert!(clean_game(&f.config, GAME).is_err());
    assert!(f.game.join("repo/maybe-tracked.nso").exists());
    assert!(!f.game.join(".clean").exists());
}

#[cfg(unix)]
#[test]
fn test_symlinks_are_never_followed() {
    use std::os::unix::fs::symlink;
    let f = fixture();
    let rom = f.config.roms_dir.join("switch/rom.nsp");
    put(rom.clone(), b"PFS0");
    symlink(&f.config.roms_dir, f.game.join("roms-link")).unwrap();
    std::fs::create_dir_all(f.game.join("cache")).unwrap();
    symlink(&f.config.roms_dir, f.game.join("cache/roms-link")).unwrap();
    symlink(&f.config.roms_dir, f.game.join("repo")).unwrap();
    clean_game(&f.config, GAME).unwrap();
    assert!(rom.exists());
    assert!(f.game.join("repo").exists());

    // The folder of a game that is itself a link
    symlink(&f.config.roms_dir, f.config.work_dir.join("linked")).unwrap();
    assert!(clean_game(&f.config, "linked").is_err());
    assert!(remove_game(&f.config, "linked").is_err());
    assert!(rom.exists());
}

#[test]
fn test_only_real_game_folders_are_accepted() {
    let f = fixture();
    put(f.config.uploads_dir().join("up-1.part"), b"x");
    put(f.config.opencode_home_dir().join("state.json"), b"x");
    put(f.config.roms_dir.join("rom.zip"), b"x");
    for id in ["", ".", "..", "../roms", "a/b", "/etc", ".opencode", "uploads"] {
        assert!(clean_game(&f.config, id).is_err(), "{id:?}");
        assert!(remove_game(&f.config, id).is_err(), "{id:?}");
        assert!(prepare_job(&f.config, id).is_err(), "{id:?}");
    }

    // A work folder shared with other data, and a game named like one of its folders
    let mut shared = f.config.clone();
    shared.work_dir = shared.data_dir.clone();
    assert!(remove_game(&shared, "roms").is_err());
    assert!(remove_game(&shared, "builds").is_err());

    assert!(f.config.uploads_dir().join("up-1.part").exists());
    assert!(f.config.opencode_home_dir().join("state.json").exists());
    assert!(f.config.roms_dir.join("rom.zip").exists());
}

#[test]
fn test_startup_removes_orphans_only() {
    let f = fixture();
    let c = &f.config;
    put(c.uploads_dir().join("up-1.part"), b"x");
    put(c.uploads_dir().join("cloud_import_1.zip"), b"x");
    put(c.uploads_dir().join("other.txt"), b"x");
    put(c.builds_dir.join(GAME).join("a.zip"), b"x");
    put(c.builds_dir.join(GAME).join("b.zip.part"), b"x");
    put(f.game.join("tmp/program.nca"), b"x");
    put(f.game.join("cache/a.o"), b"obj");
    put(c.work_dir.join("not-a-game/tmp/file"), b"x");

    clean_on_startup(c, &[GAME.to_string()]);
    assert_eq!(files_under(&c.uploads_dir()), ["other.txt"]);
    assert_eq!(files_under(&c.builds_dir), [format!("{GAME}/a.zip")]);
    assert_eq!(files_under(&f.game), [".clean", "cache/a.o"]);
    assert!(c.work_dir.join("not-a-game/tmp/file").exists());

    // A job that the server did not see end is cleaned the next time
    prepare_job(c, GAME).unwrap();
    put(f.game.join("tmp/program.nca"), b"x");
    clean_on_startup(c, &[GAME.to_string()]);
    assert_eq!(files_under(&f.game), [".clean", "cache/a.o"]);
}

#[tokio::test]
async fn test_space_check_only_refuses_what_cannot_fit() {
    const GB: u64 = 1_000_000_000;
    assert_eq!(parse_df(" 1K-blocks Used\n 1000 400\n"), Some(600 * 1024));
    assert_eq!(parse_df("df: error"), None);
    assert!(free_disk_bytes(Path::new("/")).await.is_some());
    assert!(free_disk_bytes(Path::new("/missing/folder")).await.is_none());

    assert_eq!(check_space(None, u64::MAX, u64::MAX), SpaceCheck::Enough);
    assert_eq!(check_space(Some(30 * GB), 0, 6 * GB), SpaceCheck::Enough);
    // The project may need little, so this is a warning
    assert!(matches!(
        check_space(Some(3 * GB), 0, 6 * GB),
        SpaceCheck::Tight(m) if m.contains("3.0 GB") && m.contains("24.0 GB")
    ));
    assert!(matches!(
        check_space(Some(3 * GB), 6 * GB, 6 * GB),
        SpaceCheck::NotEnough(m) if m.contains("3.0 GB") && m.contains("6.5 GB")
    ));
}

/// Leaves behind what a real agent does, including files outside the folders it was given.
struct MessyRunner {
    builds: AtomicU32,
    running: AtomicU32,
    fail: bool,
}

#[async_trait]
impl BuildRunner for MessyRunner {
    fn mode_name(&self) -> &'static str {
        "local"
    }

    async fn run_build(
        &self,
        req: BuildRequest,
        _progress_tx: mpsc::Sender<BuildProgress>,
    ) -> Result<BuildOutput, String> {
        assert_eq!(self.running.fetch_add(1, Ordering::SeqCst), 0);
        let dir = req.work_dir.join(&req.game_id);
        if self.builds.fetch_add(1, Ordering::SeqCst) > 0 {
            assert!(dir.join("cache/a.o").exists(), "the cache was lost");
        }
        assert!(dir.join("tmp").is_dir());
        put(dir.join("tmp/program.nca"), b"x");
        put(dir.join("cache/a.o"), b"obj");
        put(dir.join("work/gamedata/level.szs"), b"x");
        put(dir.join("staged-test/game.exe"), b"MZ");
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(dir.join("tmp/program.nca").exists(), "removed while in use");
        self.running.fetch_sub(1, Ordering::SeqCst);
        if self.fail {
            return Err("compiler error".to_string());
        }
        Ok(BuildOutput {
            staged_dir: Some(dir.join("staged-test")),
            logs: vec![],
        })
    }
}

struct Harness {
    tmp: TempDir,
    state: AppState,
    games: Arc<FakeGameRepository>,
}

impl Harness {
    async fn new(fail: bool, cloud: bool, change: impl FnOnce(&mut Game)) -> Self {
        let tmp = TempDir::new().unwrap();
        let games = Arc::new(FakeGameRepository::new());
        let mut settings = AppSettings::default();
        if cloud {
            settings.cloud = CloudConfig {
                storage_backend: StorageBackendMode::Cloud,
                active_provider: CloudProviderId::GoogleDrive,
                connected: true,
                client_id: Some("fake-client-id".to_string()),
                client_secret_raw: Some("fake-secret".to_string()),
                refresh_token_raw: Some("fake-refresh".to_string()),
                zip_password_raw: Some("SuperSecretZip99!".to_string()),
                ..Default::default()
            };
        }
        let state = AppState::from_parts_with_cloud(
            Arc::new(ServerConfig::for_temp_dir(tmp.path(), false).unwrap()),
            Arc::new(FakeUserRepository::new()),
            Arc::clone(&games) as Arc<dyn GameRepository>,
            Arc::new(FakeArtifactRepository::new()),
            Arc::new(FakeSettingsRepository::new(settings)),
            Arc::new(ConsoleRegistry::new_default()),
            Arc::new(CloudStorageRegistry::with_providers(vec![
                Arc::new(FakeCloudStorageProvider::new()) as Arc<dyn CloudStorageProvider>,
            ])),
            Arc::new(FakeAiProvider::found()),
            Arc::new(MessyRunner {
                builds: AtomicU32::new(0),
                running: AtomicU32::new(0),
                fail,
            }),
        );
        let mut game = sample_game();
        change(&mut game);
        games.upsert(&game).await.unwrap();
        Self { tmp, state, games }
    }

    async fn build(&self) -> Game {
        self.state
            .scheduler
            .execute_build_job(GAME.to_string())
            .await;
        self.games.find_by_id(GAME).await.unwrap().unwrap()
    }

    fn work(&self) -> Vec<String> {
        files_under(&self.tmp.path().join("work").join(GAME))
    }

    fn builds(&self) -> usize {
        files_under(&self.tmp.path().join("builds")).len()
    }
}

fn sample_game() -> Game {
    let now = Utc::now().to_rfc3339();
    Game {
        id: GAME.to_string(),
        console_id: ConsoleId::Switch,
        title: "Metroid Dread".to_string(),
        initials: "MD".to_string(),
        title_id: "010093801237C000".to_string(),
        cover_url: None,
        cover_path: None,
        rom_path: None,
        rom_file_name: None,
        rom_size_bytes: 0,
        status: GameStatus::Uncompiled,
        progress: 0,
        progress_label: None,
        phase_index: 0,
        queue_position: None,
        has_build: false,
        latest_build_size_bytes: 0,
        latest_build_at: None,
        os_ready: TargetOsFlags::empty(),
        repo: None,
        update_summary: None,
        error_diagnosis: None,
        improvements: vec![],
        strategy: None,
        builds: vec![],
        logs: vec![],
        created_at: now.clone(),
        updated_at: now,
    }
}

#[tokio::test]
async fn test_only_the_cache_remains_after_each_build() {
    let h = Harness::new(false, false, |_| {}).await;
    for n in 1..=2 {
        assert_eq!(h.build().await.status, GameStatus::Ready);
        assert_eq!(h.work(), [".clean", "cache/a.o"]);
        assert_eq!(h.builds(), n);
    }
}

#[tokio::test]
async fn test_failed_build_leaves_no_game_data() {
    let h = Harness::new(true, false, |_| {}).await;
    assert_eq!(h.build().await.status, GameStatus::Failed);
    assert_eq!(h.work(), [".clean", "cache/a.o"]);
}

#[tokio::test]
async fn test_cloud_build_leaves_no_game_data() {
    let h = Harness::new(false, true, |_| {}).await;
    assert_eq!(h.build().await.status, GameStatus::Ready);
    assert_eq!(h.work(), [".clean", "cache/a.o"]);
    assert_eq!(h.builds(), 0);
}

#[tokio::test]
async fn test_jobs_of_one_game_never_clean_each_other() {
    // The runner checks that its files are still there and that it runs alone
    let h = Harness::new(false, false, |_| {}).await;
    tokio::join!(h.build(), h.build());
    assert_eq!(h.builds(), 2);
    assert_eq!(h.work(), [".clean", "cache/a.o"]);
}

#[tokio::test]
async fn test_deleting_a_game_waits_for_its_job() {
    let h = Harness::new(false, false, |_| {}).await;
    let folder = h.tmp.path().join("work").join(GAME);
    let scheduler = Arc::clone(&h.state.scheduler);
    let job = tokio::spawn(async move { scheduler.execute_build_job(GAME.to_string()).await });
    while !folder.join("tmp/program.nca").exists() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    h.games.delete(GAME).await.unwrap();
    h.state
        .scheduler
        .remove_work_folder(GAME.to_string())
        .await;
    assert!(folder.exists());
    job.await.unwrap();
    assert!(h.games.find_by_id(GAME).await.unwrap().is_none());
    for _ in 0..200 {
        if !folder.exists() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the work folder of the deleted game is still there");
}

#[tokio::test]
async fn test_build_without_space_fails_with_the_numbers() {
    let h = Harness::new(false, true, |game| {
        game.rom_path = Some("cloud://google_drive/rom".to_string());
        game.rom_size_bytes = 1 << 60;
    })
    .await;
    let game = h.build().await;
    assert_eq!(game.status, GameStatus::Failed);
    let error = game.error_diagnosis.unwrap();
    assert!(error.starts_with("Not enough disk space"), "{error}");
    assert!(error.contains("1152921505.1 GB needed"), "{error}");
}
