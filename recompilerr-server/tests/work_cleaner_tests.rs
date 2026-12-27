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
use recompilerr_server::data::local::database::init_database;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::data::repo::game_repository::GameRepository;
use recompilerr_server::data::repo::game_repository_impl::GameRepositoryImpl;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::builder::build_runner::{
    is_same_git_repo, BuildOutput, BuildProgress, BuildRequest, BuildRunner,
};
use recompilerr_server::engine::builder::work_cleaner::{
    clean_game, clean_on_startup, prepare_job, remove_game,
};
use recompilerr_server::engine::cloud::cloud_storage_provider::CloudStorageProvider;
use recompilerr_server::engine::cloud::cloud_storage_registry::CloudStorageRegistry;
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use recompilerr_server::engine::scheduler::job_game::JobGame;
use recompilerr_server::engine::scheduler::work_locks::WorkLocks;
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
    assert_eq!(files_under(&f.game), ["cache/roms-link"]);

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
    assert_eq!(files_under(&f.game), ["cache/a.o"]);
    assert!(c.work_dir.join("not-a-game/tmp/file").exists());

    // A job that the server did not see end is cleaned the next time
    prepare_job(c, GAME).unwrap();
    put(f.game.join("tmp/program.nca"), b"x");
    clean_on_startup(c, &[GAME.to_string()]);
    assert_eq!(files_under(&f.game), ["cache/a.o"]);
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
        let drive = Arc::new(FakeCloudStorageProvider::new());
        drive.seed_file("rom", "rom.zip", "", b"rom".to_vec());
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
                Arc::clone(&drive) as Arc<dyn CloudStorageProvider>,
            ])),
            Arc::new(FakeAiProvider::found()),
            Arc::new(MessyRunner {
                builds: AtomicU32::new(0),
                running: AtomicU32::new(0),
                fail,
            }),
        );
        let mut game = sample_game();
        if cloud {
            game.rom_path = Some("cloud://google_drive/rom".to_string());
        }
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
        stalled_since: None,
        build_activity: None,
        has_build: false,
        latest_build_size_bytes: 0,
        latest_build_at: None,
        os_ready: TargetOsFlags::empty(),
        repo: None,
        platform_repos: vec![],
        last_search_at: None,
        update_summary: None,
        error_diagnosis: None,
        improvements: vec![],
        strategy: None,
        candidates: vec![],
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
        assert_eq!(h.work(), ["cache/a.o"]);
        assert_eq!(h.builds(), n);
    }
}

#[tokio::test]
async fn test_failed_build_leaves_no_game_data() {
    let h = Harness::new(true, false, |_| {}).await;
    assert_eq!(h.build().await.status, GameStatus::Failed);
    assert_eq!(h.work(), ["cache/a.o"]);
}

#[tokio::test]
async fn test_cloud_build_leaves_no_game_data() {
    let h = Harness::new(false, true, |_| {}).await;
    assert_eq!(h.build().await.status, GameStatus::Ready);
    assert_eq!(h.work(), ["cache/a.o"]);
    assert_eq!(h.builds(), 0);
}

#[tokio::test]
async fn test_jobs_of_one_game_never_clean_each_other() {
    // The runner checks that its files are still there and that it runs alone
    let h = Harness::new(false, false, |_| {}).await;
    tokio::join!(h.build(), h.build());
    assert_eq!(h.builds(), 2);
    assert_eq!(h.work(), ["cache/a.o"]);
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

#[cfg(unix)]
#[test]
fn test_links_and_marks_left_by_a_build_are_harmless() {
    use std::os::unix::fs::symlink;
    let f = fixture();
    let outside = f.config.data_dir.join("jwt.secret");
    let secret = std::fs::read(&outside).unwrap();
    let targets = f.config.data_dir.join("elsewhere");
    std::fs::create_dir(&targets).unwrap();

    // Whatever a build leaves to look clean, startup still cleans it
    for round in 0..2 {
        put(f.game.join("work/gamedata/level.szs"), b"x");
        if round == 0 {
            symlink(&outside, f.game.join(".clean")).unwrap();
        } else {
            put(f.game.join(".clean"), b"");
        }
        clean_on_startup(&f.config, &[GAME.to_string()]);
        assert!(files_under(&f.game).is_empty());
        assert_eq!(std::fs::read(&outside).unwrap(), secret);
    }

    // Links where the server is about to create its own files, one of them dangling
    for name in ["tmp", "rom", "cache", "staged-linux", "rom_build_plain.zip"] {
        symlink(&targets, f.game.join(name)).unwrap();
    }
    symlink(f.config.data_dir.join("missing"), f.game.join("repo")).unwrap();
    prepare_job(&f.config, GAME).unwrap();
    for name in ["tmp", "rom", "cache"] {
        assert!(std::fs::symlink_metadata(f.game.join(name)).unwrap().is_dir());
    }
    assert_eq!(std::fs::read_dir(&f.game).unwrap().count(), 3);
    assert_eq!(std::fs::read_dir(&targets).unwrap().count(), 0);
}

#[test]
fn test_git_never_uses_the_configuration_of_the_build() {
    let f = fixture();
    let repo = f.game.join("repo");
    put(repo.join("fixture.nso"), b"NSO0");
    git(&repo, &["init", "-q"]);
    git(&repo, &["add", "."]);
    let ran = f.config.data_dir.join("ran");
    let config = format!(
        "[core]\n\tfsmonitor = touch {}\n\tworktree = /etc\n[include]\n\tpath = /missing\n",
        ran.display()
    );
    put(repo.join(".git/config"), config.as_bytes());
    put(repo.join("dump.nso"), b"NSO0");

    // A submodule keeps its data in the parent repository
    put(repo.join("sub/fixture.nca"), b"x");
    git(&repo.join("sub"), &["init", "-q"]);
    git(&repo.join("sub"), &["add", "."]);
    std::fs::create_dir_all(repo.join(".git/modules")).unwrap();
    std::fs::rename(repo.join("sub/.git"), repo.join(".git/modules/sub")).unwrap();
    put(repo.join("sub/.git"), b"gitdir: ../.git/modules/sub\n");
    put(repo.join("sub/dump.nca"), b"x");

    clean_game(&f.config, GAME).unwrap();
    assert_eq!(files_under(&repo), ["fixture.nso", "sub/.git", "sub/fixture.nca"]);
    assert!(!ran.exists());

    // Data of a repository outside the game folder is not read
    let other = f.config.data_dir.join("other");
    std::fs::create_dir(&other).unwrap();
    git(&other, &["init", "-q"]);
    let link = format!("gitdir: {}", other.join(".git").display());
    put(repo.join("sub/.git"), link.as_bytes());
    let err = clean_game(&f.config, GAME).unwrap_err();
    assert!(err.contains("outside the game folder"), "{err}");
}

#[cfg(unix)]
#[test]
fn test_very_deep_folders_neither_crash_nor_block_the_cleanup() {
    let f = fixture();
    // The deepest a path can name: kept as a cache, walked, or removed as extracted data
    for top in ["cache", "work"] {
        let mut deep = f.game.join(top);
        while deep.as_os_str().len() < 3900 {
            deep.push("d");
        }
        std::fs::create_dir_all(&deep).unwrap();
        put(deep.join("a.nca"), b"x");
    }
    // Deeper than any path, as a build can do by entering each folder, if the disk allows it
    let made = Command::new("perl")
        .args(["-e", "for (1..20000) { mkdir 'd' or last; chdir 'd' or last }"])
        .current_dir({
            std::fs::create_dir_all(f.game.join("tmp")).unwrap();
            f.game.join("tmp")
        })
        .status()
        .unwrap();
    assert!(made.success());
    clean_game(&f.config, GAME).unwrap();
    assert!(files_under_is_empty(&f.game.join("cache")));
    assert!(!f.game.join("tmp").exists());
    assert!(!f.game.join("work").exists());
    remove_game(&f.config, GAME).unwrap();
}

/// Like `files_under`, without recursion.
#[cfg(unix)]
fn files_under_is_empty(dir: &Path) -> bool {
    let out = Command::new("find")
        .arg(dir)
        .args(["-type", "f"])
        .output()
        .unwrap();
    out.status.success() && out.stdout.is_empty()
}

#[tokio::test]
async fn test_job_fails_if_its_folder_cannot_be_prepared() {
    let h = Harness::new(false, false, |_| {}).await;
    put(h.tmp.path().join("work").join(GAME), b"a file, not a folder");
    let game = h.build().await;
    assert_eq!(game.status, GameStatus::Failed);
    let error = game.error_diagnosis.unwrap();
    assert!(error.starts_with("The work folder could not be prepared"), "{error}");
    assert_eq!(h.builds(), 0);
}

/// Waits until no job is stored, as it happens when the last one is closed.
async fn wait_for_jobs(games: &dyn GameRepository) {
    for _ in 0..1000 {
        if games.list_jobs().await.unwrap().is_empty() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("jobs left: {:?}", games.list_jobs().await.unwrap());
}

#[tokio::test]
async fn test_queued_job_that_cannot_prepare_its_folder_is_closed() {
    let h = Harness::new(false, false, |_| {}).await;
    let folder = h.tmp.path().join("work").join(GAME);
    put(folder.clone(), b"a file, not a folder");
    let scheduler = &h.state.scheduler;
    scheduler.start_background_loops();
    scheduler
        .enqueue_recompile(GAME.to_string(), false)
        .await
        .unwrap();
    wait_for_jobs(h.games.as_ref()).await;
    let game = h.games.find_by_id(GAME).await.unwrap().unwrap();
    assert_eq!(game.status, GameStatus::Failed);
    let error = game.error_diagnosis.unwrap();
    assert!(error.starts_with("The work folder could not be prepared"), "{error}");
    assert_eq!(h.builds(), 0);

    // The game is not blocked: once fixed, it builds
    std::fs::remove_file(&folder).unwrap();
    scheduler
        .enqueue_recompile(GAME.to_string(), false)
        .await
        .unwrap();
    wait_for_jobs(h.games.as_ref()).await;
    let game = h.games.find_by_id(GAME).await.unwrap().unwrap();
    assert_eq!(game.status, GameStatus::Ready);

    // With builds, a job for only some platforms that cannot start leaves the game as it was
    std::fs::remove_dir_all(&folder).unwrap();
    put(folder.clone(), b"a file, not a folder");
    scheduler
        .enqueue_targets(GAME.to_string(), false, vec![TargetOs::Windows])
        .await
        .unwrap();
    wait_for_jobs(h.games.as_ref()).await;
    let game = h.games.find_by_id(GAME).await.unwrap().unwrap();
    assert_eq!(game.status, GameStatus::Ready);
    let error = game.error_diagnosis.unwrap();
    assert!(error.starts_with("Could not build for Windows"), "{error}");
}

#[tokio::test]
async fn test_recompile_asked_during_a_job_runs_after_it_is_closed() {
    let h = Harness::new(false, false, |_| {}).await;
    let mut settings = h.state.settings_repo.get_settings().await.unwrap();
    settings.concurrency = 2;
    h.state.settings_repo.save_settings(&settings).await.unwrap();
    let scheduler = &h.state.scheduler;
    scheduler.start_background_loops();
    let program = h.tmp.path().join("work").join(GAME).join("tmp/program.nca");
    scheduler
        .enqueue_recompile(GAME.to_string(), false)
        .await
        .unwrap();
    for _ in 0..1000 {
        if program.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(program.exists());
    scheduler
        .enqueue_recompile(GAME.to_string(), false)
        .await
        .unwrap();
    // There is a free slot, but not for the same game
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(scheduler.active_jobs_count(), 1);
    assert_eq!(scheduler.queue_len().await, 1);

    wait_for_jobs(h.games.as_ref()).await;
    assert_eq!(h.builds(), 2);
    let game = h.games.find_by_id(GAME).await.unwrap().unwrap();
    assert_eq!(game.status, GameStatus::Ready);
    assert!(!game.logs.iter().any(|l| l.msg.contains("without saving")));
}

#[tokio::test]
async fn test_resumed_job_finds_a_clean_folder_with_its_cache() {
    let tmp = TempDir::new().unwrap();
    let start = || AppState::from_config(ServerConfig::for_temp_dir(tmp.path(), true).unwrap());
    let before = start().await.unwrap();
    let mut game = sample_game();
    game.status = GameStatus::Recompiling;
    before.game_repo.upsert(&game).await.unwrap();
    before.game_repo.save_job(GAME, false, None, None).await.unwrap();
    before.game_repo.mark_job_started(GAME).await.unwrap();
    drop(before);
    let folder = tmp.path().join("work").join(GAME);
    put(folder.join("tmp/program.nca"), b"x");
    put(folder.join("staged-linux/half.bin"), b"x");
    put(folder.join("cache/a.o"), b"obj");

    let after = start().await.unwrap();
    // Cleaned before the queue starts, so the resumed job never loses its own files
    assert!(!folder.join("tmp/program.nca").exists());
    assert!(!folder.join("staged-linux/half.bin").exists());
    wait_for_jobs(after.game_repo.as_ref()).await;
    let game = after.game_repo.find_by_id(GAME).await.unwrap().unwrap();
    assert_eq!(game.status, GameStatus::Ready, "{:?}", game.error_diagnosis);
    assert_eq!(files_under(&folder), ["cache/a.o"]);
}

#[tokio::test]
async fn test_saving_a_build_never_creates_a_game_or_undoes_an_edit() {
    let tmp = TempDir::new().unwrap();
    let pool = init_database(&tmp.path().join("test.db")).await.unwrap();
    let repo = GameRepositoryImpl::new(pool);
    let mut in_build = repo.upsert(&sample_game()).await.unwrap();
    let mut edited = in_build.clone();
    edited.title = "New title".to_string();
    repo.upsert(&edited).await.unwrap();

    in_build.status = GameStatus::Ready;
    in_build.progress = 100;
    in_build.has_build = true;
    in_build.latest_build_size_bytes = 7;
    in_build.os_ready.windows = true;
    let build = JobGame::new(in_build);
    let mut save = |stored: &mut Game| {
        build.apply_to(stored);
        true
    };
    let saved = repo.update(GAME, &mut save).await.unwrap().unwrap();
    assert_eq!(saved.title, "New title");
    assert_eq!(saved.status, GameStatus::Ready);
    assert_eq!((saved.progress, saved.latest_build_size_bytes), (100, 7));
    assert!(saved.has_build && saved.os_ready.windows);

    repo.delete(GAME).await.unwrap();
    assert!(repo.update(GAME, &mut save).await.unwrap().is_none());
    assert!(repo.find_by_id(GAME).await.unwrap().is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_work_locks_are_exclusive_and_pruned() {
    let locks = Arc::new(WorkLocks::default());
    let inside = Arc::new(AtomicU32::new(0));
    let mut tasks = Vec::new();
    for n in 0..400 {
        let (locks, inside) = (Arc::clone(&locks), Arc::clone(&inside));
        tasks.push(tokio::spawn(async move {
            let lock = if n % 4 == 0 {
                locks.try_lock(GAME)
            } else {
                Some(locks.lock(GAME).await)
            };
            if let Some(_held) = lock {
                assert_eq!(inside.fetch_add(1, Ordering::SeqCst), 0);
                tokio::task::yield_now().await;
                inside.fetch_sub(1, Ordering::SeqCst);
            }
        }));
    }
    for task in tasks {
        task.await.unwrap();
    }
    assert!(locks.is_empty());

    let held = locks.lock(GAME).await;
    assert!(locks.try_lock(GAME).is_none());
    assert!(locks.try_lock("other").is_some());
    assert_eq!(locks.len(), 1);
    drop(held);
    assert!(locks.is_empty());
}

#[test]
fn test_legacy_repo_migrated_to_repos_and_stale_cmake_cache_removed() {
    let f = fixture();
    let repo = f.game.join("repo");
    put(repo.join("src/main.c"), b"int main;");
    put(repo.join("build/a.o"), b"obj");
    put(repo.join("build/CMakeCache.txt"), b"HOME_DIR=/old/repo");
    put(repo.join("sub/build/CMakeCache.txt"), b"HOME_DIR=/old/repo/sub");
    put(repo.join("dump.nsp"), b"PFS0dump");
    git(&repo, &["init", "-q"]);
    git(&repo, &["add", "src/main.c"]);
    put(
        repo.join(".git/config"),
        b"[remote \"origin\"]\n\turl = https://github.com/Alice/Game-Recomp.git\n",
    );

    #[cfg(unix)]
    let outside_cache = {
        use std::os::unix::fs::symlink;
        let outside = f.config.data_dir.join("keep-CMakeCache.txt");
        put(outside.clone(), b"keep-me");
        std::fs::create_dir_all(repo.join("link-dir")).unwrap();
        symlink(&outside, repo.join("link-dir/CMakeCache.txt")).unwrap();
        outside
    };

    clean_game(&f.config, GAME).unwrap();
    let target = f.game.join("repos/alice--game-recomp");
    assert!(!repo.exists(), "legacy repo/ should be removed after migration");
    assert!(target.join("src/main.c").exists());
    assert!(target.join("build/a.o").exists());
    assert!(!target.join("build/CMakeCache.txt").exists());
    assert!(!target.join("sub/build/CMakeCache.txt").exists());
    assert!(!target.join("dump.nsp").exists());
    #[cfg(unix)]
    {
        assert!(!target.join("link-dir/CMakeCache.txt").exists());
        assert!(outside_cache.exists(), "symlink target must not be deleted");
    }

    // Also verify prepare_job migrates legacy repo/ and removes stale CMakeCache.txt
    let f2 = fixture();
    let repo2 = f2.game.join("repo");
    put(repo2.join("src/lib.c"), b"int x;");
    put(repo2.join("build/CMakeCache.txt"), b"stale");
    put(
        repo2.join(".git/config"),
        b"[remote \"origin\"]\n\turl = https://github.com/Bob/Port.git\n",
    );
    prepare_job(&f2.config, GAME).unwrap();
    let target2 = f2.game.join("repos/bob--port");
    assert!(!repo2.exists());
    assert!(target2.join("src/lib.c").exists());
    assert!(!target2.join("build/CMakeCache.txt").exists());
}

#[test]
fn test_legacy_repo_deleted_when_target_already_exists_in_repos() {
    let f = fixture();
    let repo = f.game.join("repo");
    let target = f.game.join("repos/alice--game-recomp");
    put(repo.join("old.txt"), b"old");
    put(
        repo.join(".git/config"),
        b"[remote \"origin\"]\n\turl = https://github.com/Alice/Game-Recomp.git\n",
    );
    put(target.join("new.txt"), b"new");

    clean_game(&f.config, GAME).unwrap();
    assert!(!repo.exists());
    assert_eq!(std::fs::read(target.join("new.txt")).unwrap(), b"new");
}

#[test]
fn test_legacy_repo_without_origin_deleted_when_repos_non_empty() {
    let f = fixture();
    let repo = f.game.join("repo");
    let other = f.game.join("repos/other--fork");
    put(repo.join("src/main.c"), b"legacy");
    put(repo.join(".git/config"), b"[core]\n\tfilemode = true\n");
    put(other.join("src/main.c"), b"current");

    clean_game(&f.config, GAME).unwrap();
    assert!(!repo.exists());
    assert_eq!(std::fs::read(other.join("src/main.c")).unwrap(), b"current");
}

#[cfg(unix)]
#[test]
fn test_legacy_repo_migration_replaces_symlinked_repos_dir() {
    use std::os::unix::fs::symlink;
    let f = fixture();
    let outside = f.config.data_dir.join("outside-repos");
    put(outside.join("keep.txt"), b"keep");
    symlink(&outside, f.game.join("repos")).unwrap();
    let repo = f.game.join("repo");
    put(repo.join("src/main.c"), b"migrated");
    put(
        repo.join(".git/config"),
        b"[remote \"origin\"]\n\turl = https://github.com/Alice/Game.git\n",
    );

    clean_game(&f.config, GAME).unwrap();
    assert!(!repo.exists());
    assert!(std::fs::symlink_metadata(f.game.join("repos"))
        .unwrap()
        .is_dir());
    assert!(f.game.join("repos/alice--game/src/main.c").exists());
    assert!(outside.join("keep.txt").exists());
}

#[test]
fn test_is_same_git_repo_ignores_malicious_config_and_symlinks() {
    let f = fixture();
    let repo = f.game.join("repo");
    let ran = f.config.data_dir.join("ran-is-same");
    put(
        repo.join(".git/config"),
        format!(
            "[core]\n\tfsmonitor = touch {}\n[remote \"origin\"]\n\turl = https://github.com/Alice/Game.git\n",
            ran.display()
        )
        .as_bytes(),
    );

    assert!(is_same_git_repo(
        &f.game,
        &repo,
        "https://github.com/alice/game"
    ));
    assert!(!ran.exists());

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let outside_cfg = f.config.data_dir.join("outside.cfg");
        put(
            outside_cfg.clone(),
            b"[remote \"origin\"]\n\turl = https://github.com/Alice/Game.git\n",
        );
        std::fs::remove_file(repo.join(".git/config")).unwrap();
        symlink(&outside_cfg, repo.join(".git/config")).unwrap();
        assert!(!is_same_git_repo(
            &f.game,
            &repo,
            "https://github.com/Alice/Game.git"
        ));
    }
}
