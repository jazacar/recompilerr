//! Packaging of a finished build: it leaves the async threads free, and a cancelled job leaves no
//! files behind.

#[allow(dead_code)]
mod fakes;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use recompilerr_server::api::router::build_router;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::model::app_settings::AppSettings;
use recompilerr_server::data::model::cloud_config::CloudConfig;
use recompilerr_server::data::model::cloud_provider_id::CloudProviderId;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::model::storage_backend_mode::StorageBackendMode;
use recompilerr_server::data::repo::artifact_repository::ArtifactRepository;
use recompilerr_server::data::repo::game_repository::GameRepository;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::builder::build_runner::{
    BuildOutput, BuildProgress, BuildRequest, BuildRunner,
};
use recompilerr_server::engine::cloud::cloud_storage_provider::CloudStorageProvider;
use recompilerr_server::engine::cloud::cloud_storage_registry::CloudStorageRegistry;
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use tempfile::TempDir;
use tokio::sync::{mpsc, Semaphore};
use tokio::task::JoinHandle;
use tower::ServiceExt;

use fakes::fake_ai_provider::FakeAiProvider;
use fakes::fake_artifact_repository::FakeArtifactRepository;
use fakes::fake_cloud_provider::FakeCloudStorageProvider;
use fakes::fake_game_repository::FakeGameRepository;
use fakes::fake_settings_repository::FakeSettingsRepository;
use fakes::fake_user_repository::FakeUserRepository;
use fakes::sample_game::sample_game;

const GAME_ID: &str = "sample-game";
/// Takes long enough to package that a test can act in the middle.
const LARGE_MIB: usize = 16;

/// Produces one file of random bytes, which cannot be compressed.
struct RandomFileRunner {
    size_mib: usize,
}

#[async_trait]
impl BuildRunner for RandomFileRunner {
    fn mode_name(&self) -> &'static str {
        "local"
    }

    async fn run_build(
        &self,
        req: BuildRequest,
        _progress_tx: mpsc::Sender<BuildProgress>,
    ) -> Result<BuildOutput, String> {
        let staged_dir = staged_dir(&req.work_dir);
        std::fs::create_dir_all(&staged_dir).unwrap();
        // Deflate looks back 32 KiB at most, so it does not notice that the block repeats
        let block: Vec<u8> = (0..1024 * 1024).map(|_| rand::random()).collect();
        let mut file = std::fs::File::create(staged_dir.join("game.exe")).unwrap();
        for _ in 0..self.size_mib {
            file.write_all(&block).unwrap();
        }
        Ok(BuildOutput { staged_dir: Some(staged_dir), logs: vec![] })
    }
}

fn staged_dir(work_dir: &Path) -> PathBuf {
    work_dir.join(GAME_ID).join("staged-test")
}

fn files_in(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if entry.path().is_dir() {
            files.extend(files_in(&entry.path()));
        } else {
            files.push(entry.path());
        }
    }
    files
}

struct Lab {
    tmp: TempDir,
    state: AppState,
    games: Arc<FakeGameRepository>,
    artifacts: Arc<FakeArtifactRepository>,
    drive: Arc<FakeCloudStorageProvider>,
}

impl Lab {
    async fn new(cloud: CloudConfig, size_mib: usize) -> Self {
        let tmp = TempDir::new().unwrap();
        let games = Arc::new(FakeGameRepository::new());
        let artifacts = Arc::new(FakeArtifactRepository::new());
        let drive = Arc::new(FakeCloudStorageProvider::new());
        let mut game = sample_game(GAME_ID);
        if cloud.storage_backend == StorageBackendMode::Cloud {
            drive.seed_file("rom", "rom.zip", "", b"rom".to_vec());
            game.rom_path = Some("cloud://google_drive/rom".to_string());
        }
        let state = AppState::from_parts_with_cloud(
            Arc::new(ServerConfig::for_temp_dir(tmp.path(), false).unwrap()),
            Arc::new(FakeUserRepository::new()),
            Arc::clone(&games) as Arc<dyn GameRepository>,
            Arc::clone(&artifacts) as Arc<dyn ArtifactRepository>,
            Arc::new(FakeSettingsRepository::new(AppSettings { cloud, ..Default::default() })),
            Arc::new(ConsoleRegistry::new_default()),
            Arc::new(CloudStorageRegistry::with_providers(vec![
                Arc::clone(&drive) as Arc<dyn CloudStorageProvider>
            ])),
            Arc::new(FakeAiProvider::found()),
            Arc::new(RandomFileRunner { size_mib }),
        );
        games.upsert(&game).await.unwrap();
        Self { tmp, state, games, artifacts, drive }
    }

    fn start_job(&self) -> JoinHandle<()> {
        let scheduler = Arc::clone(&self.state.scheduler);
        tokio::spawn(async move { scheduler.execute_build_job(GAME_ID.to_string()).await })
    }

    /// Finished and unfinished packages.
    fn packages(&self) -> Vec<PathBuf> {
        let mut files = files_in(&self.state.config.builds_dir);
        files.extend(files_in(&self.state.config.uploads_dir()));
        files
    }

    fn has_package(&self, extension: &str) -> bool {
        self.packages().iter().any(|f| f.extension().is_some_and(|e| e == extension))
    }

    fn is_packaging(&self) -> bool {
        self.has_package("part")
    }

    fn has_staged_files(&self) -> bool {
        staged_dir(&self.tmp.path().join("work")).exists()
    }

    async fn wait_until_packaging(&self, job: &JoinHandle<()>) {
        while !self.is_packaging() {
            assert!(!job.is_finished(), "the job ended and nothing else could run meanwhile");
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }

    async fn status(&self) -> GameStatus {
        self.games.find_by_id(GAME_ID).await.unwrap().unwrap().status
    }

    async fn recorded_files(&self) -> Vec<PathBuf> {
        let builds = self.artifacts.list_by_game(GAME_ID).await.unwrap();
        builds.into_iter().map(|b| PathBuf::from(b.file_path)).collect()
    }
}

fn cloud_storage() -> CloudConfig {
    let mut cloud = CloudConfig {
        storage_backend: StorageBackendMode::Cloud,
        active_provider: CloudProviderId::GoogleDrive,
        connected: true,
        client_id: Some("fake-client-id".to_string()),
        client_secret_raw: Some("fake-secret".to_string()),
        refresh_token_raw: Some("fake-refresh".to_string()),
        zip_password_raw: Some("SuperSecretZip99!".to_string()),
        ..Default::default()
    };
    cloud.refresh_masked_secrets();
    cloud
}

async fn assert_api_answers_while_packaging(cloud: CloudConfig) {
    let lab = Lab::new(cloud, LARGE_MIB).await;
    let app = build_router(lab.state.clone());
    let job = lab.start_job();
    lab.wait_until_packaging(&job).await;

    let request = Request::get("/api/v1/openapi.json").body(Body::empty()).unwrap();
    assert_eq!(app.oneshot(request).await.unwrap().status(), StatusCode::OK);
    assert!(lab.is_packaging(), "the answer came after the packaging");

    job.await.unwrap();
    assert_eq!(lab.status().await, GameStatus::Ready);
}

// With a single thread, nothing else runs while a task blocks it.
#[tokio::test(flavor = "current_thread")]
async fn test_api_answers_while_a_local_build_is_packaged() {
    assert_api_answers_while_packaging(CloudConfig::default()).await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_api_answers_while_a_cloud_build_is_packaged() {
    assert_api_answers_while_packaging(cloud_storage()).await;
}

async fn assert_cancelling_while_packaging_leaves_no_files(cloud: CloudConfig) {
    let lab = Lab::new(cloud, LARGE_MIB).await;
    let job = lab.start_job();
    lab.wait_until_packaging(&job).await;

    let cancelled = lab.state.scheduler.cancel_build(GAME_ID).await.unwrap().unwrap();
    assert_eq!(cancelled.status, GameStatus::Uncompiled);
    assert_eq!(lab.status().await, GameStatus::Uncompiled);
    assert!(lab.is_packaging(), "the status must not wait for the packaging");

    // The packaging still reads the work folder, so the job keeps it until then
    while !job.is_finished() {
        let has_staged_files = lab.has_staged_files();
        assert!(has_staged_files || !lab.is_packaging(), "cleaned while it was being read");
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    job.await.unwrap();
    assert!(!lab.has_staged_files());
    assert_eq!(lab.packages(), Vec::<PathBuf>::new());
    let uploads = std::fs::read_dir(lab.state.config.uploads_dir()).unwrap();
    assert_eq!(uploads.count(), 0);
    assert!(lab.recorded_files().await.is_empty());
    assert_eq!(lab.drive.uploaded_count(), 0);
    assert_eq!(lab.status().await, GameStatus::Uncompiled);
}

#[tokio::test]
async fn test_cancelling_while_packaging_for_local_storage() {
    assert_cancelling_while_packaging_leaves_no_files(CloudConfig::default()).await;
}

#[tokio::test]
async fn test_cancelling_while_packaging_for_cloud_storage() {
    assert_cancelling_while_packaging_leaves_no_files(cloud_storage()).await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_cancelling_before_the_job_receives_the_finished_package() {
    let lab = Lab::new(CloudConfig::default(), 4).await;
    let job = lab.start_job();
    lab.wait_until_packaging(&job).await;
    // Blocks the only thread on purpose, so that the job cannot notice that the package is ready
    let started = Instant::now();
    while !lab.has_package("zip") {
        assert!(started.elapsed() < Duration::from_secs(60), "packaging did not end");
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(50));

    lab.state.scheduler.cancel_build(GAME_ID).await.unwrap();
    job.await.unwrap();
    // The job may still win and record it, but a file without its row is never right
    assert_eq!(lab.packages(), lab.recorded_files().await);
}

/// Cancels a job while its finished package is being recorded.
async fn cancel_while_recording(fails: bool, lookup_fails: bool) -> Lab {
    let lab = Lab::new(CloudConfig::default(), 1).await;
    let gate = Arc::new(Semaphore::new(0));
    *lab.artifacts.insert_gate.lock().unwrap() = Some(Arc::clone(&gate));
    lab.artifacts.failing_inserts.store(fails, Ordering::SeqCst);
    lab.artifacts.failing_lookups.store(lookup_fails, Ordering::SeqCst);
    let job = lab.start_job();
    while lab.artifacts.paused_inserts.load(Ordering::SeqCst) == 0 {
        assert!(!job.is_finished(), "the job ended without recording its package");
        tokio::time::sleep(Duration::from_millis(1)).await;
    }

    lab.state.scheduler.cancel_build(GAME_ID).await.unwrap();
    assert_eq!(lab.packages().len(), 1, "the insert decides what happens to the file");
    gate.add_permits(1);
    job.await.unwrap();
    lab
}

#[tokio::test]
async fn test_cancelling_while_the_package_is_recorded_keeps_it() {
    let lab = cancel_while_recording(false, false).await;
    assert_eq!(lab.packages().len(), 1);
    assert_eq!(lab.packages(), lab.recorded_files().await);
    assert!(lab.games.find_by_id(GAME_ID).await.unwrap().unwrap().has_build);
}

#[tokio::test]
async fn test_cancelling_while_the_package_cannot_be_recorded_deletes_it() {
    let lab = cancel_while_recording(true, false).await;
    assert_eq!(lab.packages(), Vec::<PathBuf>::new());
}

#[tokio::test]
async fn test_a_package_that_may_be_recorded_is_not_deleted() {
    let lab = cancel_while_recording(true, true).await;
    assert_eq!(lab.packages().len(), 1);
}
