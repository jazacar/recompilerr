mod fakes;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{TimeDelta, Utc};
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::model::app_settings::AppSettings;
use recompilerr_server::data::model::build_artifact::BuildArtifact;
use recompilerr_server::data::model::cloud_config::CloudConfig;
use recompilerr_server::data::model::cloud_provider_id::CloudProviderId;
use recompilerr_server::data::model::console_id::ConsoleId;
use recompilerr_server::data::model::game::Game;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::model::storage_backend_mode::StorageBackendMode;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::data::model::target_os_flags::TargetOsFlags;
use recompilerr_server::data::model::trash_use::TrashUse;
use recompilerr_server::data::repo::artifact_repository::ArtifactRepository;
use recompilerr_server::data::repo::game_repository::GameRepository;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::builder::build_runner::{
    BuildOutput, BuildProgress, BuildRequest, BuildRunner,
};
use recompilerr_server::engine::builder::portable_packager::package_portable_zip;
use recompilerr_server::engine::cloud::cloud_path::parse_cloud_uri;
use recompilerr_server::engine::cloud::cloud_storage_provider::CloudStorageProvider;
use recompilerr_server::engine::cloud::cloud_storage_registry::CloudStorageRegistry;
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use recompilerr_server::util::file_storage::sha256_file;
use tempfile::TempDir;
use tokio::sync::mpsc;

use fakes::fake_ai_provider::FakeAiProvider;
use fakes::fake_artifact_repository::FakeArtifactRepository;
use fakes::fake_cloud_provider::FakeCloudStorageProvider;
use fakes::fake_game_repository::FakeGameRepository;
use fakes::fake_settings_repository::FakeSettingsRepository;
use fakes::fake_user_repository::FakeUserRepository;

const GAME_ID: &str = "metroid-dread";

/// Produces different content on every build. From `break_after` builds on, the staged folder makes
/// the packager fail once the archive has already been started.
struct ChangingBuildRunner {
    builds: AtomicU32,
    break_after: u32,
}

#[async_trait]
impl BuildRunner for ChangingBuildRunner {
    fn mode_name(&self) -> &'static str {
        "local"
    }

    async fn run_build(
        &self,
        req: BuildRequest,
        _progress_tx: mpsc::Sender<BuildProgress>,
    ) -> Result<BuildOutput, String> {
        let number = self.builds.fetch_add(1, Ordering::SeqCst) + 1;
        let staged_dir = req.work_dir.join(&req.game_id).join("staged-test");
        let _ = std::fs::remove_dir_all(&staged_dir);
        std::fs::create_dir_all(&staged_dir).map_err(|e| e.to_string())?;
        std::fs::write(staged_dir.join("game.exe"), format!("MZ build {}", number))
            .map_err(|e| e.to_string())?;
        if number > self.break_after {
            stage_unpackable_files(&staged_dir);
        }
        Ok(BuildOutput {
            staged_dir: Some(staged_dir),
            logs: vec![],
        })
    }
}

/// Both files map to the entry `a/b`, which the zip writer rejects as a duplicate.
fn stage_unpackable_files(dir: &Path) {
    std::fs::create_dir_all(dir.join("a")).unwrap();
    std::fs::write(dir.join("a").join("b"), "1").unwrap();
    std::fs::write(dir.join("a\\b"), "2").unwrap();
}

struct Harness {
    tmp: TempDir,
    state: AppState,
    games: Arc<FakeGameRepository>,
    artifacts: Arc<FakeArtifactRepository>,
    drive: Arc<FakeCloudStorageProvider>,
}

impl Harness {
    async fn new(retention: &str, cloud: CloudConfig, break_after: u32) -> Self {
        let tmp = TempDir::new().unwrap();
        let games = Arc::new(FakeGameRepository::new());
        let artifacts = Arc::new(FakeArtifactRepository::new());
        let drive = Arc::new(FakeCloudStorageProvider::new());
        let state = AppState::from_parts_with_cloud(
            Arc::new(ServerConfig::for_temp_dir(tmp.path(), false).unwrap()),
            Arc::new(FakeUserRepository::new()),
            Arc::clone(&games) as Arc<dyn GameRepository>,
            Arc::clone(&artifacts) as Arc<dyn ArtifactRepository>,
            Arc::new(FakeSettingsRepository::new(AppSettings {
                retention: retention.to_string(),
                cloud,
                ..Default::default()
            })),
            Arc::new(ConsoleRegistry::new_default()),
            Arc::new(CloudStorageRegistry::with_providers(vec![
                Arc::clone(&drive) as Arc<dyn CloudStorageProvider>
            ])),
            Arc::new(FakeAiProvider::found()),
            Arc::new(ChangingBuildRunner {
                builds: AtomicU32::new(0),
                break_after,
            }),
        );
        games.upsert(&sample_game()).await.unwrap();
        Self {
            tmp,
            state,
            games,
            artifacts,
            drive,
        }
    }

    async fn build(&self) -> GameStatus {
        self.state
            .scheduler
            .execute_build_job(GAME_ID.to_string())
            .await;
        self.games.find_by_id(GAME_ID).await.unwrap().unwrap().status
    }

    async fn history(&self) -> Vec<BuildArtifact> {
        self.artifacts.list_by_game(GAME_ID).await.unwrap()
    }

    fn files_on_disk(&self) -> Vec<PathBuf> {
        let dir = self.tmp.path().join("builds").join(GAME_ID);
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
            .map(|entries| entries.map(|e| e.unwrap().path()).collect())
            .unwrap_or_default();
        files.sort();
        files
    }
}

fn sample_game() -> Game {
    let now = Utc::now().to_rfc3339();
    Game {
        id: GAME_ID.to_string(),
        console_id: ConsoleId::Switch,
        title: "Metroid Dread".to_string(),
        initials: "MD".to_string(),
        title_id: "010093801237C000".to_string(),
        cover_url: None,
        cover_path: None,
        rom_path: None,
        rom_file_name: None,
        rom_size_bytes: 0,
        rom_encrypted: false,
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
        pending_uploads: vec![],
        deleted_builds: vec![],
        logs: vec![],
        created_at: now.clone(),
        updated_at: now,
    }
}

fn old_artifact(id: &str, path: &Path, is_current: bool, created_at: &str) -> BuildArtifact {
    BuildArtifact {
        id: id.to_string(),
        game_id: GAME_ID.to_string(),
        version: "v1.0.0".to_string(),
        commit_hash: "abc1234".to_string(),
        target_os: TargetOs::Windows,
        gpu_vendor: None,
        file_name: "metroid-dread-Portable-Win64-abc1234.zip".to_string(),
        file_path: path.to_string_lossy().to_string(),
        size_bytes: 3,
        sha256: "irrelevant".to_string(),
        is_current,
        created_at: created_at.to_string(),
        encrypted: false,
        repo_name: None,
        repo_url: None,
    }
}

async fn assert_rebuilds_keep_their_files(retention: &str, max_kept: usize) {
    let h = Harness::new(retention, CloudConfig::default(), u32::MAX).await;
    for n in 1..=5usize {
        assert_eq!(h.build().await, GameStatus::Ready);
        let history = h.history().await;
        assert_eq!(history.len(), n.min(max_kept), "{retention}, build {n}");
        assert!(history[0].is_current);

        let mut recorded = Vec::new();
        for build in &history {
            let path = PathBuf::from(&build.file_path);
            assert!(path.exists(), "{retention}, build {n}: file is missing");
            assert_eq!(sha256_file(&path).unwrap(), build.sha256);
            assert_eq!(
                std::fs::metadata(&path).unwrap().len(),
                build.size_bytes
            );
            // The name offered for download carries no unique suffix.
            assert_eq!(build.file_name, history[0].file_name);
            assert!(build.file_name.starts_with("metroid-dread-Portable-Win64-"));
            assert_eq!(build.file_name.matches('-').count(), 4);
            recorded.push(path);
        }
        recorded.sort();
        // Pruned builds leave no file behind, and no temporary file remains.
        assert_eq!(h.files_on_disk(), recorded);
    }
}

#[tokio::test]
async fn test_rebuilding_a_commit_keeps_every_build_with_last1() {
    assert_rebuilds_keep_their_files("last1", 1).await;
}

#[tokio::test]
async fn test_rebuilding_a_commit_keeps_every_build_with_last2() {
    assert_rebuilds_keep_their_files("last2", 2).await;
}

#[tokio::test]
async fn test_rebuilding_a_commit_keeps_every_build_with_last3() {
    assert_rebuilds_keep_their_files("last3", 3).await;
}

#[tokio::test]
async fn test_rebuilding_a_commit_keeps_every_build_with_all() {
    assert_rebuilds_keep_their_files("all", 5).await;
}

#[tokio::test]
async fn test_pruning_keeps_a_file_shared_with_a_remaining_build() {
    let h = Harness::new("last2", CloudConfig::default(), u32::MAX).await;
    // Rows written by an older version: three builds of one commit, a single file.
    let shared = h.tmp.path().join("builds").join(GAME_ID).join("shared.zip");
    std::fs::create_dir_all(shared.parent().unwrap()).unwrap();
    std::fs::write(&shared, "zip").unwrap();
    for (id, current, at) in [
        ("art-1", false, "2025-01-01T00:00:00+00:00"),
        ("art-2", false, "2025-01-02T00:00:00+00:00"),
        ("art-3", true, "2025-01-03T00:00:00+00:00"),
    ] {
        let row = old_artifact(id, &shared, current, at);
        h.artifacts.insert_raw(&row).await.unwrap();
    }

    // art-1 and art-2 are pruned, but art-3 still uses the file.
    h.build().await;
    assert_eq!(h.history().await[1].id, "art-3");
    assert!(shared.exists());

    // Once the last build using it is pruned, the file goes too.
    h.build().await;
    assert_eq!(h.history().await.len(), 2);
    assert!(!shared.exists());
}

#[tokio::test]
async fn test_failed_packaging_keeps_the_previous_build() {
    let h = Harness::new("last1", CloudConfig::default(), 1).await;
    assert_eq!(h.build().await, GameStatus::Ready);
    let before = h.history().await;

    assert_eq!(h.build().await, GameStatus::Failed);
    let after = h.history().await;
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].id, before[0].id);
    let path = PathBuf::from(&after[0].file_path);
    assert_eq!(sha256_file(&path).unwrap(), after[0].sha256);
    assert_eq!(h.files_on_disk(), vec![path]);
}

#[test]
fn test_packager_removes_the_partial_archive_on_failure() {
    let tmp = TempDir::new().unwrap();
    let staged = tmp.path().join("staged");
    std::fs::create_dir_all(&staged).unwrap();
    let package = || {
        package_portable_zip(
            GAME_ID,
            "Metroid Dread",
            "010093801237C000",
            "v1.0.0",
            "abc1234",
            TargetOs::Windows,
            Some(&staged),
            &tmp.path().join("builds"),
            false,
            None,
            &Default::default(),
        )
    };
    let files = || {
        std::fs::read_dir(tmp.path().join("builds").join(GAME_ID))
            .unwrap()
            .count()
    };

    assert!(package().is_err(), "an empty folder is not a build");
    assert_eq!(files(), 0);
    stage_unpackable_files(&staged);
    assert!(package().is_err(), "duplicate entries cannot be packaged");
    assert_eq!(files(), 0);
}

/// A game with its ROM in the cloud.
async fn cloud_harness(retention: &str) -> Harness {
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
    let h = Harness::new(retention, cloud, u32::MAX).await;
    h.drive.seed_file("rom", "rom.zip", "", b"rom".to_vec());
    let mut game = sample_game();
    game.rom_path = Some("cloud://google_drive/rom".to_string());
    h.games.upsert(&game).await.unwrap();
    h
}

#[tokio::test]
async fn test_cloud_rebuilds_keep_every_recorded_file() {
    let h = cloud_harness("last2").await;
    for n in 1..=4usize {
        assert_eq!(h.build().await, GameStatus::Ready);
        let history = h.history().await;
        assert_eq!(history.len(), n.min(2));
        for build in &history {
            assert!(build.encrypted);
            let (_, file_id) = parse_cloud_uri(&build.file_path).unwrap();
            let copy = h.tmp.path().join("copy.zip");
            std::fs::write(&copy, h.drive.get_bytes(&file_id).unwrap()).unwrap();
            assert_eq!(sha256_file(&copy).unwrap(), build.sha256);
        }
        assert_eq!(h.drive.uploaded_count(), history.len());
        assert!(h.files_on_disk().is_empty());
    }
}

#[tokio::test]
async fn test_cloud_builds_that_are_not_deleted_at_once_are_deleted_later() {
    let h = cloud_harness("last1").await;
    assert_eq!(h.build().await, GameStatus::Ready);
    let old = h.history().await.remove(0).file_path;
    h.drive.fail_deletes(true);
    // The old build is pruned, and then a new one cannot be recorded, so its package waits
    assert_eq!(h.build().await, GameStatus::Ready);
    h.artifacts.failing_inserts.store(true, Ordering::SeqCst);
    assert_eq!(h.build().await, GameStatus::Ready);
    assert_eq!(h.history().await.len(), 1);
    assert_eq!(h.state.cloud_packages.of_game(&sample_game().id).await.unwrap().len(), 1);
    assert_eq!(h.drive.uploaded_count(), 3);

    let waiting = h.state.cloud_deletions.pending().await.unwrap();
    assert_eq!(waiting.len(), 2);
    for file in &waiting {
        let expected = if file.uri == old { TrashUse::Keep } else { TrashUse::Skip };
        assert_eq!(file.trash, expected, "{}", file.uri);
    }
    h.drive.fail_deletes(false);
    h.state.cloud_deletions.retry_due(Utc::now() + TimeDelta::minutes(2)).await.unwrap();
    assert_eq!(h.state.cloud_deletions.pending().await.unwrap(), []);
    let (_, file_id) = parse_cloud_uri(&h.history().await[0].file_path).unwrap();
    assert!(h.drive.get_bytes(&file_id).is_some());
    assert_eq!(h.drive.uploaded_count(), 1);
}
