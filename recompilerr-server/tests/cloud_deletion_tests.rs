//! Deletion of the files of the cloud: what is deleted with a game, what waits after a failure, and what
//! is never deleted.

#[allow(dead_code)]
mod fakes;

use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use recompilerr_server::api::handlers::games_handler::perform_delete_game;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::local::database::init_database;
use recompilerr_server::data::model::app_settings::AppSettings;
use recompilerr_server::data::model::build_artifact::BuildArtifact;
use recompilerr_server::data::model::cloud_config::CloudConfig;
use recompilerr_server::data::model::cloud_deletion::CloudDeletion;
use recompilerr_server::data::model::cloud_provider_id::CloudProviderId;
use recompilerr_server::data::model::coded_error::CodedError;
use recompilerr_server::data::model::error_code::ErrorCode;
use recompilerr_server::data::model::sse_event::SseEvent;
use recompilerr_server::data::model::storage_backend_mode::StorageBackendMode;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::data::model::trash_use::TrashUse;
use recompilerr_server::data::model::webdav_config::WebdavConfig;
use recompilerr_server::data::repo::artifact_repository_impl::ArtifactRepositoryImpl;
use recompilerr_server::data::repo::cloud_deletion_repository::CloudDeletionRepository;
use recompilerr_server::data::repo::cloud_deletion_repository_impl::CloudDeletionRepositoryImpl;
use recompilerr_server::data::repo::game_repository_impl::GameRepositoryImpl;
use recompilerr_server::data::repo::in_memory_api_token_repository::InMemoryApiTokenRepository;
use recompilerr_server::data::repo::in_memory_cloud_deletion_repository::InMemoryCloudDeletionRepository;
use recompilerr_server::data::repo::in_memory_cloud_import_repository::InMemoryCloudImportRepository;
use recompilerr_server::data::repo::in_memory_cloud_package_repository::InMemoryCloudPackageRepository;
use recompilerr_server::data::repo::in_memory_disk_usage_repository::InMemoryDiskUsageRepository;
use recompilerr_server::data::repo::in_memory_user_ai_settings_repository::InMemoryUserAiSettingsRepository;
use recompilerr_server::data::repo::settings_repository_impl::SettingsRepositoryImpl;
use recompilerr_server::data::repo::upstream_metadata_repository_impl::InMemoryUpstreamMetadataRepository;
use recompilerr_server::data::repo::user_repository_impl::UserRepositoryImpl;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::cloud::cloud_storage_registry::CloudStorageRegistry;
use recompilerr_server::engine::cloud::webdav::webdav_provider::WebdavProvider;
use recompilerr_server::engine::cloud::webdav::webdav_timeouts::WebdavTimeouts;
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use recompilerr_server::engine::space::unknown_disks::UnknownDisks;
use recompilerr_server::util::secret::Secret;
use recompilerr_server::util::system_cpu_count::SystemCpuCount;
use sqlx::SqlitePool;
use tempfile::TempDir;
use tokio::sync::Semaphore;
use uuid::Uuid;

use fakes::fake_ai_provider::FakeAiProvider;
use fakes::fake_build_runner::FakeBuildRunner;
use fakes::fake_cloud_provider::FakeCloudStorageProvider;
use fakes::fake_webdav_server::{FakeWebdavServer, Fault, Flavor, PASSWORD, USERNAME};
use fakes::sample_game::sample_game;

const GAME: &str = "game-1";
const ID_FILE: &str = "Recompilerr/.recompilerr/storage-id";

struct Lab {
    _tmp: TempDir,
    pool: SqlitePool,
    state: AppState,
    drive: Arc<FakeCloudStorageProvider>,
    started_at: DateTime<Utc>,
}

impl Lab {
    /// With Google Drive connected.
    async fn new() -> Self {
        let tmp = TempDir::new().unwrap();
        let config = Arc::new(ServerConfig::for_temp_dir(tmp.path(), false).unwrap());
        let pool = init_database(&config.db_path()).await.unwrap();
        let drive = Arc::new(FakeCloudStorageProvider::new());
        let state = state_of(config, &pool, &drive);
        let lab = Self { _tmp: tmp, pool, state, drive, started_at: Utc::now() };
        lab.connect(CloudConfig {
            client_id: Some("sample-client".to_string()),
            client_secret_raw: Some("sample-client-secret".to_string()),
            refresh_token_raw: Some("sample-token".to_string()),
            ..Default::default()
        })
        .await;
        lab
    }

    /// With a connected WebDAV storage, which has its ID.
    async fn with_webdav(server: &FakeWebdavServer) -> (Self, Uuid) {
        let lab = Self::new().await;
        let storage_id = Uuid::new_v4();
        server.write(ID_FILE, storage_id.to_string().as_bytes());
        lab.connect_webdav(server, storage_id).await;
        (lab, storage_id)
    }

    async fn connect_webdav(&self, server: &FakeWebdavServer, storage_id: Uuid) {
        let webdav = WebdavConfig {
            url: server.url.clone(),
            username: USERNAME.to_string(),
            root_folder: "/Recompilerr".to_string(),
            storage_id,
            ca_certificate: None,
            encrypt_files: false,
            password: Some(Secret::new(PASSWORD)),
        };
        let active_provider = CloudProviderId::Webdav;
        self.connect(CloudConfig { active_provider, webdav: Some(webdav), ..Default::default() }).await;
    }

    async fn connect(&self, cloud: CloudConfig) {
        let storage_backend = StorageBackendMode::Cloud;
        let cloud = CloudConfig { connected: true, storage_backend, ..cloud };
        let settings = AppSettings { cloud, ..Default::default() };
        self.state.settings_repo.save_settings(&settings).await.unwrap();
    }

    /// A game with a ROM and two builds in Google Drive.
    async fn add_google_game(&self) {
        for id in ["rom", "build-1", "build-2"] {
            self.drive.seed_file(id, id, "folder", id.as_bytes().to_vec());
        }
        self.add_game(GAME, &google("rom"), &[&google("build-1"), &google("build-2")]).await;
    }

    async fn add_game(&self, id: &str, rom: &str, builds: &[&str]) {
        let mut game = sample_game(id);
        game.rom_path = Some(rom.to_string());
        self.state.game_repo.upsert(&game).await.unwrap();
        for (i, file) in builds.iter().enumerate() {
            let artifact = BuildArtifact {
                id: format!("{id}-build-{i}"),
                game_id: id.to_string(),
                version: format!("v{i}"),
                commit_hash: "abc1234".to_string(),
                target_os: TargetOs::Windows,
                gpu_vendor: None,
                file_name: "build.zip".to_string(),
                file_path: file.to_string(),
                size_bytes: 5,
                sha256: "00".to_string(),
                is_current: i == 0,
                created_at: format!("2026-01-0{}T00:00:00+00:00", 9 - i),
                encrypted: false,
                repo_name: None,
                repo_url: None,
            };
            self.state.artifact_repo.insert_raw(&artifact).await.unwrap();
        }
    }

    async fn delete_game(&self) {
        perform_delete_game(&self.state, GAME).await.unwrap_or_else(|e| panic!("{e:?}"));
        assert!(self.state.game_repo.find_by_id(GAME).await.unwrap().is_none());
    }

    /// The deletions that wait, with the next one first.
    async fn waiting(&self) -> Vec<CloudDeletion> {
        self.state.cloud_deletions.pending().await.unwrap()
    }

    async fn waiting_files(&self) -> Vec<String> {
        let mut files: Vec<_> = self.waiting().await.into_iter().map(|file| file.uri).collect();
        files.sort();
        files
    }

    /// The round of so many minutes after the start of the test.
    async fn round(&self, minutes: i64) {
        let now = self.started_at + TimeDelta::minutes(minutes);
        self.state.cloud_deletions.retry_due(now).await.unwrap();
    }

    /// The same database in a server that starts again, with all the files of `add_google_game`.
    fn other_server(&self) -> (AppState, Arc<FakeCloudStorageProvider>) {
        let drive = Arc::new(FakeCloudStorageProvider::new());
        for id in ["rom", "build-1", "build-2"] {
            drive.seed_file(id, id, "folder", id.as_bytes().to_vec());
        }
        (state_of(Arc::clone(&self.state.config), &self.pool, &drive), drive)
    }

    fn drive_files(&self) -> Vec<String> {
        let mut files: Vec<_> = self.drive.files.lock().unwrap().keys().cloned().collect();
        files.sort();
        files
    }
}

fn state_of(config: Arc<ServerConfig>, pool: &SqlitePool, drive: &Arc<FakeCloudStorageProvider>) -> AppState {
    let webdav = Arc::new(WebdavProvider::new(WebdavTimeouts {
        connect: Duration::from_secs(5),
        metadata: Duration::from_secs(5),
        retry: Duration::from_millis(10),
        ..Default::default()
    }));
    AppState::from_parts_with_disks(
        config,
        Arc::new(UserRepositoryImpl::new(pool.clone())),
        Arc::new(InMemoryUserAiSettingsRepository::new()),
        Arc::new(InMemoryApiTokenRepository::new()),
        Arc::new(GameRepositoryImpl::new(pool.clone())),
        Arc::new(ArtifactRepositoryImpl::new(pool.clone())),
        Arc::new(SettingsRepositoryImpl::new(pool.clone())),
        Arc::new(InMemoryUpstreamMetadataRepository::default()),
        Arc::new(ConsoleRegistry::new_default()),
        Arc::new(CloudStorageRegistry::with_providers(vec![Arc::clone(drive) as _, webdav])),
        Arc::new(FakeAiProvider::not_found()),
        Arc::new(FakeBuildRunner::succeeding()),
        Arc::new(SystemCpuCount),
        Arc::new(InMemoryDiskUsageRepository::default()),
        Arc::new(CloudDeletionRepositoryImpl::new(pool.clone())),
        Arc::new(InMemoryCloudImportRepository::default()),
        Arc::new(InMemoryCloudPackageRepository::default()),
        Arc::new(UnknownDisks),
    )
}

fn google(id: &str) -> String {
    format!("cloud://google_drive/{id}")
}

async fn wait_until(what: &str, mut is_done: impl AsyncFnMut() -> bool) {
    for _ in 0..1000 {
        if is_done().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("waited too long for {what}");
}

// Google Drive

#[tokio::test]
async fn test_a_deletion_that_works_asks_once_for_each_file_and_leaves_nothing() {
    let lab = Lab::new().await;
    lab.add_google_game().await;
    lab.drive.seed_file("other", "other", "folder", b"other".to_vec());
    lab.add_game("game-2", &google("other"), &[]).await;
    lab.delete_game().await;
    assert_eq!(lab.drive.take_delete_requests(), ["build-1", "build-2", "rom"]);
    assert_eq!(lab.drive_files(), ["other"]);
    assert_eq!(lab.waiting().await, []);
    lab.round(24 * 60).await;
    assert_eq!(lab.drive.take_delete_requests(), [""; 0]);
}

#[tokio::test]
async fn test_a_failed_deletion_is_tried_again_less_and_less_often() {
    let lab = Lab::new().await;
    lab.drive.seed_file("rom", "rom", "folder", b"rom".to_vec());
    lab.add_game(GAME, &google("rom"), &[]).await;
    lab.drive.fail_deletes(true);
    lab.delete_game().await;
    let first = lab.waiting().await.remove(0);
    assert_eq!((first.uri.as_str(), first.attempts, first.trash), (google("rom").as_str(), 1, TrashUse::Keep));
    assert!(first.last_error.unwrap().contains("the cloud does not answer"));
    lab.drive.take_delete_requests();

    lab.round(0).await;
    assert_eq!(lab.drive.take_delete_requests(), [""; 0], "it has to wait");
    let mut now = 2;
    for (failures, wait) in [(2, 5), (3, 15), (4, 30), (5, 60), (6, 60)] {
        lab.round(now).await;
        assert_eq!(lab.drive.take_delete_requests(), ["rom"]);
        let file = lab.waiting().await.remove(0);
        assert_eq!(file.attempts, failures);
        lab.round(now + wait - 1).await;
        assert_eq!(lab.drive.take_delete_requests(), [""; 0], "after {failures} failures");
        now += wait + 1;
    }

    lab.drive.fail_deletes(false);
    lab.round(now).await;
    assert_eq!(lab.waiting().await, []);
    assert_eq!(lab.drive_files(), [""; 0]);
}

/// Each attempt can take half a minute while the server is off, and the user waits for the answer.
#[tokio::test]
async fn test_after_a_failure_the_other_files_wait() {
    let lab = Lab::new().await;
    lab.add_google_game().await;
    lab.drive.fail_deletes(true);
    lab.delete_game().await;
    assert_eq!(lab.drive.take_delete_requests(), ["build-1"]);
    assert_eq!(lab.waiting_files().await, [google("build-1"), google("build-2"), google("rom")]);
    lab.round(2).await;
    assert_eq!(lab.drive.take_delete_requests().len(), 1);

    lab.drive.fail_deletes(false);
    lab.round(3).await;
    lab.round(10).await;
    assert_eq!(lab.waiting().await, []);
    assert_eq!(lab.drive_files(), [""; 0]);
}

/// Only a WebDAV server can still be copying a file that it says that does not exist.
#[tokio::test]
async fn test_a_failed_upload_to_google_drive_is_deleted_once() {
    let lab = Lab::new().await;
    lab.drive.seed_file("rom", "rom", "folder", b"rom".to_vec());
    let cloud = lab.state.settings_repo.get_settings().await.unwrap().cloud;
    lab.drive.fail_deletes(true);
    lab.state.cloud_deletions.delete(&google("rom"), TrashUse::Skip, &cloud).await;
    lab.drive.fail_deletes(false);
    lab.round(2).await;
    assert_eq!(lab.waiting().await, []);
    assert_eq!(lab.drive.take_delete_requests(), ["rom", "rom"]);
}

#[tokio::test]
async fn test_a_file_in_use_is_never_deleted() {
    let lab = Lab::new().await;
    lab.add_google_game().await;
    // With the ROM of the first game, and with one of its builds
    lab.add_game("game-2", &google("rom"), &[&google("build-2")]).await;
    lab.delete_game().await;
    assert_eq!(lab.drive.take_delete_requests(), ["build-1"]);
    assert_eq!(lab.drive_files(), ["build-2", "rom"]);
    assert_eq!(lab.waiting().await, []);
}

/// The first attempt was right, but the file can have an owner when its time comes.
#[tokio::test]
async fn test_a_deletion_that_waits_looks_again_whether_the_file_is_in_use() {
    let lab = Lab::new().await;
    lab.add_google_game().await;
    lab.drive.fail_deletes(true);
    lab.delete_game().await;
    lab.drive.fail_deletes(false);
    lab.drive.take_delete_requests();
    lab.add_game("game-2", &google("rom"), &[&google("build-1")]).await;
    lab.round(2).await;
    assert_eq!(lab.drive.take_delete_requests(), ["build-2"]);
    assert_eq!(lab.drive_files(), ["build-1", "rom"]);
    assert_eq!(lab.waiting().await, []);
}

#[tokio::test]
async fn test_the_deletion_reaches_its_end_without_the_client() {
    let lab = Lab::new().await;
    lab.add_google_game().await;
    lab.drive.deletes.forget_permits(Semaphore::MAX_PERMITS);
    let request = perform_delete_game(&lab.state, GAME);
    assert!(tokio::time::timeout(Duration::from_millis(200), request).await.is_err());
    lab.drive.deletes.add_permits(3);
    wait_until("the end of the deletion", async || lab.waiting().await.is_empty()).await;
    assert_eq!(lab.drive_files(), [""; 0]);
}

#[tokio::test]
async fn test_a_restart_in_the_middle_goes_on_with_the_files() {
    let lab = Lab::new().await;
    lab.add_google_game().await;
    lab.drive.deletes.forget_permits(Semaphore::MAX_PERMITS);
    let request = perform_delete_game(&lab.state, GAME);
    assert!(tokio::time::timeout(Duration::from_millis(200), request).await.is_err());
    // Something is deleting them
    lab.round(5).await;
    assert_eq!(lab.waiting().await.len(), 3);

    // The first server never goes on
    let (state, drive) = lab.other_server();
    let _running = state.cloud_deletions.start().await;
    wait_until("the first round", async || lab.waiting().await.is_empty()).await;
    assert!(state.game_repo.find_by_id(GAME).await.unwrap().is_none());
    assert!(drive.files.lock().unwrap().is_empty());
}

#[tokio::test]
async fn test_a_restart_before_the_game_is_deleted_keeps_its_rom() {
    let lab = Lab::new().await;
    lab.add_google_game().await;
    let files = ["build-1", "build-2", "rom"].map(google).to_vec();
    drop(lab.state.cloud_deletions.start_files(files).await.unwrap());
    lab.state.artifact_repo.delete_by_game(GAME).await.unwrap();

    let (state, drive) = lab.other_server();
    let _running = state.cloud_deletions.start().await;
    wait_until("the first round", async || lab.waiting().await.is_empty()).await;
    assert!(state.game_repo.find_by_id(GAME).await.unwrap().is_some());
    assert_eq!(drive.files.lock().unwrap().keys().collect::<Vec<_>>(), ["rom"]);
}

/// Google Drive and each WebDAV storage only delete their own files.
#[tokio::test]
async fn test_the_files_of_another_storage_wait_until_it_is_connected() {
    let lab = Lab::new().await;
    lab.add_google_game().await;
    lab.drive.fail_deletes(true);
    lab.delete_game().await;
    lab.drive.fail_deletes(false);
    lab.drive.take_delete_requests();
    let google_cloud = lab.state.settings_repo.get_settings().await.unwrap().cloud;

    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let storage_id = Uuid::new_v4();
    server.write(ID_FILE, storage_id.to_string().as_bytes());
    server.write("Recompilerr/roms/rom.zip", b"rom");
    lab.connect_webdav(&server, Uuid::new_v4()).await;
    let cloud = lab.state.settings_repo.get_settings().await.unwrap().cloud;
    let uri = format!("cloud://webdav/{storage_id}/roms/rom.zip");
    lab.state.cloud_deletions.delete(&uri, TrashUse::Keep, &cloud).await;
    lab.round(60).await;
    assert_eq!(lab.drive.take_delete_requests(), [""; 0]);
    assert_eq!(server.take_requests(), [""; 0]);
    assert_eq!(lab.waiting().await.len(), 4);

    lab.connect_webdav(&server, storage_id).await;
    lab.round(60).await;
    assert_eq!(lab.waiting().await.len(), 3);
    assert_eq!(server.files(), [ID_FILE]);

    // Also while the server shows the games of the local disk
    lab.connect(google_cloud).await;
    lab.state
        .settings_repo
        .update_settings(&mut |settings| {
            settings.cloud.storage_backend = StorageBackendMode::Local;
            true
        })
        .await
        .unwrap();
    lab.round(60).await;
    assert_eq!(lab.waiting().await, []);
    assert_eq!(lab.drive_files(), [""; 0]);
}

// WebDAV

#[tokio::test]
async fn test_the_files_of_a_webdav_game_go_to_the_trash() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let (lab, id) = Lab::with_webdav(&server).await;
    let (rom, build) = ("Recompilerr/roms/game-1_rom.zip", "Recompilerr/builds/game-1/1/build.zip");
    let others = ["Own files/rom.zip", ID_FILE, "Recompilerr/roms/game-2_rom.zip"];
    for file in [rom, build].iter().chain(&others[..1]).chain(&others[2..]) {
        server.write(file, b"content");
    }
    let uri = |path: &str| format!("cloud://webdav/{id}/{path}");
    lab.add_game(GAME, &uri("roms/game-1_rom.zip"), &[&uri("builds/game-1/1/build.zip")]).await;
    lab.add_game("game-2", &uri("roms/game-2_rom.zip"), &[]).await;
    lab.delete_game().await;
    assert_eq!(server.files(), others);
    assert_eq!(server.trash(), [build, rom]);
    assert_eq!(lab.waiting().await, []);
}

#[tokio::test]
async fn test_a_webdav_file_waits_while_its_server_or_its_disk_are_not_there() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let (lab, id) = Lab::with_webdav(&server).await;
    let rom = "Recompilerr/roms/game-1_rom.zip";
    server.write(rom, b"rom");
    lab.add_game(GAME, &format!("cloud://webdav/{id}/roms/game-1_rom.zip"), &[]).await;
    server.fail_next("DELETE", Fault::Refuse(503));
    lab.delete_game().await;
    assert_eq!(lab.waiting().await.len(), 1);
    assert!(server.read(rom).is_some());

    // An empty folder is not a storage without the file
    server.unmount();
    lab.round(2).await;
    assert_eq!(lab.waiting().await.remove(0).attempts, 2);

    server.write(ID_FILE, id.to_string().as_bytes());
    server.write(rom, b"rom");
    lab.round(10).await;
    assert_eq!(lab.waiting().await, []);
    assert_eq!(server.files(), [ID_FILE]);
    assert_eq!(server.trash(), [rom]);
}

/// Nextcloud can need minutes to move a large file to its trash. The game is no longer there meanwhile.
#[tokio::test]
async fn test_the_client_does_not_wait_for_a_slow_deletion() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let (lab, id) = Lab::with_webdav(&server).await;
    let rom = "Recompilerr/roms/game-1_rom.zip";
    server.write(rom, b"rom");
    lab.add_game(GAME, &format!("cloud://webdav/{id}/roms/game-1_rom.zip"), &[]).await;
    server.fail_next("DELETE", Fault::AnswerLate(Duration::from_secs(4)));
    let mut events = lab.state.sse_tx.subscribe();
    lab.delete_game().await;
    assert!(server.read(rom).is_some(), "it waited for the file");
    assert!(matches!(events.recv().await, Ok(SseEvent::GameDeleted(_))));
    // The storage stays connected until the end
    let refused = lab.state.storage_switch.update_settings(|settings| {
        settings.cloud.storage_backend = StorageBackendMode::Local;
        Ok::<_, CodedError>(())
    });
    assert_eq!(refused.await.err().map(|error| error.code), Some(ErrorCode::StorageBusyWork));

    wait_until("the end of the deletion", async || lab.waiting().await.is_empty()).await;
    assert_eq!((server.files(), server.trash()), (vec![ID_FILE.to_string()], vec![rom.to_string()]));
    let requests = server.take_requests();
    assert_eq!(requests.iter().filter(|request| request.starts_with("DELETE")).count(), 1, "{requests:?}");
}

/// A proxy that does not wait answers 504, and the server goes on.
#[tokio::test]
async fn test_a_deletion_that_the_server_ends_later_is_not_repeated() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let (lab, id) = Lab::with_webdav(&server).await;
    let rom = "Recompilerr/roms/game-1_rom.zip";
    server.write(rom, b"rom");
    lab.add_game(GAME, &format!("cloud://webdav/{id}/roms/game-1_rom.zip"), &[]).await;
    server.fail_next("DELETE", Fault::WorkLater(Duration::from_millis(300)));
    lab.delete_game().await;
    assert_eq!(lab.waiting().await.remove(0).attempts, 1);
    wait_until("the work of the server", async || server.read(rom).is_none()).await;
    lab.round(2).await;
    assert_eq!(lab.waiting().await, []);
    assert_eq!(server.trash(), [rom]);
    let requests = server.take_requests();
    assert_eq!(requests.iter().filter(|request| request.starts_with("DELETE")).count(), 1, "{requests:?}");
}

#[tokio::test]
async fn test_a_file_that_never_was_in_the_library_skips_the_trash_also_later() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let (lab, id) = Lab::with_webdav(&server).await;
    server.write("Recompilerr/roms/rom.zip", b"rom");
    server.fail_next("DELETE", Fault::Refuse(503));
    let cloud = lab.state.settings_repo.get_settings().await.unwrap().cloud;
    let uri = format!("cloud://webdav/{id}/roms/rom.zip");
    lab.state.cloud_deletions.delete(&uri, TrashUse::Skip, &cloud).await;
    assert_eq!(lab.waiting().await.remove(0).trash, TrashUse::Skip);
    lab.round(2).await;
    assert_eq!(server.files(), [ID_FILE]);
    assert_eq!(server.trash(), [""; 0]);
}

/// A reference that is not of a file of Recompilerr is not sent to the server.
#[tokio::test]
async fn test_only_the_folders_for_files_are_deleted() {
    let server = FakeWebdavServer::start(Flavor::Nextcloud).await;
    let (lab, id) = Lab::with_webdav(&server).await;
    server.write("own.zip", b"own");
    let cloud = lab.state.settings_repo.get_settings().await.unwrap().cloud;
    server.take_requests();
    for path in ["../own.zip", ".recompilerr/storage-id", "roms/../../own.zip"] {
        let uri = format!("cloud://webdav/{id}/{path}");
        lab.state.cloud_deletions.delete(&uri, TrashUse::Keep, &cloud).await;
    }
    assert_eq!(server.take_requests(), [""; 0]);
    assert_eq!(server.files(), [ID_FILE, "own.zip"]);
}

// Repository

#[tokio::test]
async fn test_each_due_deletion_is_taken_once_and_in_order() {
    let lab = Lab::new().await;
    let now = lab.started_at;
    let file = |id: &str, minutes: i64| CloudDeletion {
        uri: google(id),
        trash: TrashUse::Keep,
        attempts: 0,
        next_attempt_at: now + TimeDelta::minutes(minutes),
        last_error: None,
        created_at: now,
    };
    let repos: [Arc<dyn CloudDeletionRepository>; 2] = [
        Arc::new(CloudDeletionRepositoryImpl::new(lab.pool.clone())),
        Arc::new(InMemoryCloudDeletionRepository::default()),
    ];
    for repo in repos {
        for (id, minutes) in [("late", -1), ("early", -9), ("future", 5)] {
            repo.save(&file(id, minutes)).await.unwrap();
        }
        // `_` and `%` are not special
        let other = CloudDeletion { uri: "cloud://googleXdrive/other".to_string(), ..file("", -10) };
        repo.save(&other).await.unwrap();
        let take = async || {
            let taken = repo.take_due(&google(""), now, now + TimeDelta::hours(1)).await.unwrap();
            taken.map(|file| file.uri)
        };
        assert_eq!(take().await, Some(google("early")));
        assert_eq!(take().await, Some(google("late")));
        assert_eq!(take().await, None);

        repo.make_all_due(now).await.unwrap();
        repo.remove(&google("late")).await.unwrap();
        let mut left = [take().await.unwrap(), take().await.unwrap()];
        left.sort();
        assert_eq!(left, [google("early"), google("future")]);
        assert_eq!(take().await, None);
    }
}
