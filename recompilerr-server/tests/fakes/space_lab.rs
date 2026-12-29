//! A server on disks of any size, for the tests of the disk space manager.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::model::app_settings::AppSettings;
use recompilerr_server::data::model::firmware_keys_check::FirmwareKeysCheck;
use recompilerr_server::data::model::game::Game;
use recompilerr_server::data::model::game_disk_usage::GameDiskUsage;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::data::repo::disk_usage_repository::DiskUsageRepository;
use recompilerr_server::data::repo::game_repository::GameRepository;
use recompilerr_server::data::repo::in_memory_api_token_repository::InMemoryApiTokenRepository;
use recompilerr_server::data::repo::in_memory_cloud_deletion_repository::InMemoryCloudDeletionRepository;
use recompilerr_server::data::repo::in_memory_cloud_import_repository::InMemoryCloudImportRepository;
use recompilerr_server::data::repo::in_memory_cloud_package_repository::InMemoryCloudPackageRepository;
use recompilerr_server::data::repo::in_memory_disk_usage_repository::InMemoryDiskUsageRepository;
use recompilerr_server::data::repo::upstream_metadata_repository_impl::InMemoryUpstreamMetadataRepository;
use recompilerr_server::data::repo::in_memory_user_ai_settings_repository::InMemoryUserAiSettingsRepository;
use recompilerr_server::data::repo::settings_repository::SettingsRepository;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::builder::build_runner::{
    BuildOutput, BuildProgress, BuildRequest, BuildRunner,
};
use recompilerr_server::engine::cloud::cloud_storage_provider::CloudStorageProvider;
use recompilerr_server::engine::cloud::cloud_storage_registry::CloudStorageRegistry;
use recompilerr_server::engine::cloud::webdav::webdav_provider::WebdavProvider;
use recompilerr_server::engine::cloud::webdav::webdav_timeouts::WebdavTimeouts;
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use recompilerr_server::engine::space::disk_meter::DiskMeter;
use recompilerr_server::util::system_cpu_count::SystemCpuCount;
use tempfile::TempDir;
use tokio::sync::{mpsc, Semaphore};

use super::fake_ai_provider::FakeAiProvider;
use super::fake_artifact_repository::FakeArtifactRepository;
use super::fake_cloud_provider::FakeCloudStorageProvider;
use super::fake_disk_meter::FakeDiskMeter;
use super::fake_game_repository::FakeGameRepository;
use super::fake_settings_repository::FakeSettingsRepository;
use super::fake_user_repository::FakeUserRepository;
use super::sample_game::sample_game;

pub const GB: u64 = 1 << 30;

/// Builds that write as much as they are told, and wait for one permit each before they end.
pub struct SpaceRunner {
    meter: Arc<FakeDiskMeter>,
    work_dir: PathBuf,
    worker_games_dir: PathBuf,
    /// Games that are built in the folder of the build worker
    pub worker_games: Mutex<HashSet<String>>,
    /// Bytes that the build of a game leaves in its cache
    pub writes: Mutex<HashMap<String, u64>>,
    /// Bytes that are already copied for the build worker
    pub inputs: Mutex<HashMap<String, u64>>,
    /// Bytes that take a long time to package, without using any disk
    pub output_bytes: AtomicU64,
    /// The firmware that each build got
    pub firmware: Mutex<Vec<Option<PathBuf>>>,
    /// What each build knows about the keys of the firmware
    pub firmware_keys: Mutex<Vec<FirmwareKeysCheck>>,
    /// The keys folder that each build got
    pub keys: Mutex<Vec<Option<PathBuf>>>,
    /// Another file for the output of the builds
    pub extra_file: Mutex<Option<Vec<u8>>>,
    pub permits: Semaphore,
    pub started: Mutex<Vec<String>>,
    pub platforms: Mutex<Vec<TargetOs>>,
    running: AtomicUsize,
    pub most_running: AtomicUsize,
}

impl SpaceRunner {
    fn build_dir(&self, game_id: &str) -> PathBuf {
        self.own_build_dir(game_id).unwrap_or_else(|| self.work_dir.join(game_id))
    }
}

#[async_trait]
impl BuildRunner for SpaceRunner {
    fn mode_name(&self) -> &'static str {
        "local"
    }

    fn own_build_dir(&self, game_id: &str) -> Option<PathBuf> {
        let is_worker_game = self.worker_games.lock().unwrap().contains(game_id);
        is_worker_game.then(|| self.worker_games_dir.join(game_id))
    }

    fn input_bytes(&self, game_id: &str) -> u64 {
        self.inputs.lock().unwrap().get(game_id).copied().unwrap_or(0)
    }

    async fn remove_game(&self, game_id: &str) {
        let _ = std::fs::remove_dir_all(self.worker_games_dir.join(game_id));
    }

    async fn run_build(
        &self,
        req: BuildRequest,
        _progress: mpsc::Sender<BuildProgress>,
    ) -> Result<BuildOutput, String> {
        let running = self.running.fetch_add(1, Ordering::SeqCst) + 1;
        self.most_running.fetch_max(running, Ordering::SeqCst);
        let writes = self.writes.lock().unwrap().get(&req.game_id).copied();
        if let Some(bytes) = writes {
            self.meter.put(self.build_dir(&req.game_id).join("cache/a.o"), bytes);
        }
        self.platforms.lock().unwrap().push(req.target_os);
        self.firmware.lock().unwrap().push(req.firmware_path.clone());
        self.firmware_keys.lock().unwrap().push(req.firmware_keys.clone());
        self.keys.lock().unwrap().push(req.keys_dir.clone());
        self.started.lock().unwrap().push(req.game_id.clone());
        let is_released = tokio::select! {
            permit = self.permits.acquire() => { permit.unwrap().forget(); true }
            _ = req.cancel.cancelled() => false,
        };
        self.running.fetch_sub(1, Ordering::SeqCst);
        if !is_released {
            return Err("stopped".to_string());
        }
        let staged = req.work_dir.join(&req.game_id).join("staged-test");
        std::fs::create_dir_all(&staged).unwrap();
        std::fs::write(staged.join("game.exe"), b"MZ").unwrap();
        if let Some(content) = self.extra_file.lock().unwrap().clone() {
            std::fs::write(staged.join("data.bin"), content).unwrap();
        }
        let output_bytes = self.output_bytes.load(Ordering::SeqCst);
        if output_bytes > 0 {
            let data = staged.join("game.bin");
            self.meter.put(data.clone(), 1);
            std::fs::File::options().write(true).open(data).unwrap().set_len(output_bytes).unwrap();
        }
        Ok(BuildOutput { staged_dir: Some(staged), logs: vec![] })
    }
}

/// The limit is long, because the machine can be busy.
pub async fn wait_for(what: &str, is_done: impl Fn() -> bool) {
    let done = async {
        while !is_done() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let result = tokio::time::timeout(Duration::from_secs(60), done).await;
    assert!(result.is_ok(), "waited too long for {what}");
}

pub struct SpaceLab {
    pub tmp: Arc<TempDir>,
    pub state: AppState,
    pub meter: Arc<FakeDiskMeter>,
    pub runner: Arc<SpaceRunner>,
    pub games: Arc<FakeGameRepository>,
    pub settings: Arc<FakeSettingsRepository>,
    pub usage: Arc<InMemoryDiskUsageRepository>,
    pub drive: Arc<FakeCloudStorageProvider>,
}

impl SpaceLab {
    /// A single disk. The server keeps 1 GB free and two jobs can run at once.
    pub async fn new(total_bytes: u64) -> Self {
        Self::with_config(total_bytes, |_| {}).await
    }

    pub async fn with_config(total_bytes: u64, change: impl FnOnce(&mut ServerConfig)) -> Self {
        let tmp = Arc::new(TempDir::new().unwrap());
        let mut config = ServerConfig::for_temp_dir(tmp.path(), false).unwrap();
        config.min_free_bytes = GB;
        config.worker_min_free_bytes = GB;
        config.build_size_bytes = Some(10 * GB);
        change(&mut config);
        let meter = Arc::new(FakeDiskMeter::new(tmp.path(), total_bytes));
        let settings = AppSettings { concurrency: 2, ..Default::default() };
        let settings = Arc::new(FakeSettingsRepository::new(settings));
        let games = Arc::new(FakeGameRepository::new());
        let drive = Arc::new(FakeCloudStorageProvider::new());
        Self::start(tmp, config, meter, games, settings, Arc::default(), drive)
    }

    fn start(
        tmp: Arc<TempDir>,
        config: ServerConfig,
        meter: Arc<FakeDiskMeter>,
        games: Arc<FakeGameRepository>,
        settings: Arc<FakeSettingsRepository>,
        usage: Arc<InMemoryDiskUsageRepository>,
        drive: Arc<FakeCloudStorageProvider>,
    ) -> Self {
        let runner = Arc::new(SpaceRunner {
            meter: Arc::clone(&meter),
            work_dir: config.work_dir.clone(),
            worker_games_dir: tmp.path().join("worker/games"),
            worker_games: Mutex::default(),
            writes: Mutex::default(),
            inputs: Mutex::default(),
            output_bytes: AtomicU64::new(0),
            firmware: Mutex::default(),
            firmware_keys: Mutex::default(),
            keys: Mutex::default(),
            extra_file: Mutex::default(),
            permits: Semaphore::new(0),
            started: Mutex::default(),
            platforms: Mutex::default(),
            running: AtomicUsize::new(0),
            most_running: AtomicUsize::new(0),
        });
        let state = AppState::from_parts_with_disks(
            Arc::new(config),
            Arc::new(FakeUserRepository::new()),
            Arc::new(InMemoryUserAiSettingsRepository::new()),
            Arc::new(InMemoryApiTokenRepository::new()),
            Arc::clone(&games) as Arc<dyn GameRepository>,
            Arc::new(FakeArtifactRepository::new()),
            Arc::clone(&settings) as Arc<dyn SettingsRepository>,
            Arc::new(InMemoryUpstreamMetadataRepository::default()),
            Arc::new(ConsoleRegistry::new_default()),
            Arc::new(CloudStorageRegistry::with_providers(vec![
                Arc::clone(&drive) as Arc<dyn CloudStorageProvider>,
                Arc::new(WebdavProvider::new(WebdavTimeouts::default())),
            ])),
            Arc::new(FakeAiProvider::found()),
            Arc::clone(&runner) as Arc<dyn BuildRunner>,
            Arc::new(SystemCpuCount),
            Arc::clone(&usage) as Arc<dyn DiskUsageRepository>,
            Arc::new(InMemoryCloudDeletionRepository::default()),
            Arc::new(InMemoryCloudImportRepository::default()),
            Arc::new(InMemoryCloudPackageRepository::default()),
            Arc::clone(&meter) as Arc<dyn DiskMeter>,
        );
        Self { tmp, state, meter, runner, games, settings, usage, drive }
    }

    /// The same data in a new process. Do not use the old one after this.
    pub async fn restart(&self) -> Self {
        let lab = Self::start(
            Arc::clone(&self.tmp),
            (*self.state.config).clone(),
            Arc::clone(&self.meter),
            Arc::clone(&self.games),
            Arc::clone(&self.settings),
            Arc::clone(&self.usage),
            Arc::clone(&self.drive),
        );
        lab.state.scheduler.recover_interrupted_jobs().await.unwrap();
        lab
    }

    /// A game named "Game <id>".
    pub async fn add_game(&self, id: &str) {
        self.add_game_with(id, |_| {}).await;
    }

    pub async fn add_game_with(&self, id: &str, change: impl FnOnce(&mut Game)) {
        let mut game = sample_game(id);
        game.title = format!("Game {id}");
        change(&mut game);
        self.games.upsert(&game).await.unwrap();
    }

    /// A game with a cache, last used at `last_used_at`.
    pub async fn add_cache(&self, id: &str, bytes: u64, last_used_at: &str) {
        self.add_game(id).await;
        self.meter.put(self.cache_file(id), bytes);
        self.set_usage(id, bytes, None, last_used_at).await;
    }

    /// What the last build of a game used.
    pub async fn set_usage(&self, id: &str, peak: u64, clean_peak: Option<u64>, at: &str) {
        let usage = GameDiskUsage {
            game_id: id.to_string(),
            peak_bytes: peak,
            clean_peak_bytes: clean_peak,
            is_complete: true,
            last_used_at: at.to_string(),
        };
        self.usage.save(&usage).await.unwrap();
    }

    /// Runs this each time that a disk is going to be read, after the reservations were copied.
    pub fn before_disk_reads(&self, call: impl FnMut() + Send + 'static) {
        *self.meter.before_disk_read.lock().unwrap() = Some(Box::new(call));
    }

    pub fn cache_file(&self, id: &str) -> PathBuf {
        self.state.config.work_dir.join(id).join("cache/a.o")
    }

    pub async fn enqueue(&self, id: &str) {
        self.state.scheduler.enqueue_recompile(id.to_string(), false).await.unwrap();
    }

    pub async fn game(&self, id: &str) -> Game {
        self.games.find_by_id(id).await.unwrap().unwrap()
    }

    pub fn started(&self) -> Vec<String> {
        self.runner.started.lock().unwrap().clone()
    }

    pub async fn wait_for_status(&self, id: &str, status: GameStatus) {
        self.wait_until(id, |game| game.status == status).await;
    }

    /// Waits until the job of a game waits for disk space.
    pub async fn wait_until_waiting(&self, id: &str) {
        let label = Some("Waiting for disk space");
        self.wait_until(id, |game| game.progress_label.as_deref() == label).await;
    }

    pub async fn wait_until(&self, id: &str, is_done: impl Fn(&Game) -> bool) {
        for _ in 0..1000 {
            if is_done(&self.game(id).await) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let game = self.game(id).await;
        panic!("{id} is {:?} ({:?}): {:?}", game.status, game.progress_label, game.logs);
    }

    pub async fn wait_until_started(&self, builds: usize) {
        for _ in 0..1000 {
            if self.started().len() >= builds {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let games = self.games.list(None, None, None, None).await.unwrap();
        let games: Vec<_> = games.iter().map(|g| (&g.id, g.status, &g.logs)).collect();
        panic!("only these builds have started: {:?}. Games: {games:?}", self.started());
    }

    /// Waits until the last job has ended, after the final status of its game.
    pub async fn wait_until_idle(&self) {
        wait_for("the end of the jobs", || self.state.scheduler.active_jobs_count() == 0).await;
    }

    pub async fn log_of(&self, id: &str) -> String {
        let logs = self.game(id).await.logs;
        logs.into_iter().map(|line| line.msg + "\n").collect()
    }
}
