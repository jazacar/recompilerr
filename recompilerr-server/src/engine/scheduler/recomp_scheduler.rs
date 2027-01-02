use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use chrono::{Datelike, Local, Timelike, Utc, Weekday};
use tokio::sync::{broadcast, mpsc, Mutex, Notify, OwnedRwLockReadGuard};
use uuid::Uuid;

use crate::config::{ServerConfig, APP_VERSION};
use crate::data::model::blackout_window::BlackoutWindow;
use crate::data::model::build_activity::BuildActivity;
use crate::data::model::build_artifact::BuildArtifact;
use crate::data::model::build_cache_mode::BuildCacheMode;
use crate::data::model::build_metrics::BuildMetrics;
use crate::data::model::build_progress_update::BuildProgressUpdate;
use crate::data::model::check_frequency::CheckFrequency;
use crate::data::model::app_settings::AppSettings;
use crate::data::model::cloud_config::CloudConfig;
use crate::data::model::coded_error::CodedError;
use crate::data::model::firmware_keys_check::FirmwareKeysCheck;
use crate::data::model::firmware_keys_status::FirmwareKeysStatus;
use crate::data::model::game::Game;
use crate::data::model::game_status::GameStatus;
use crate::data::model::gpu_vendor::GpuVendor;
use crate::data::model::job_log::JobLog;
use crate::data::model::project_candidate::ProjectCandidate;
use crate::data::model::recomp_job::merge_targets;
use crate::data::model::server_status::ServerStatus;
use crate::data::model::sse_event::SseEvent;
use crate::data::model::storage_stats::StorageStats;
use crate::data::model::target_os::TargetOs;
use crate::data::model::target_os_flags::TargetOsFlags;
use crate::data::model::trash_use::TrashUse;
use crate::data::repo::artifact_repository::ArtifactRepository;
use crate::data::repo::game_repository::GameRepository;
use crate::data::repo::repo_error::RepoError;
use crate::data::repo::settings_repository::SettingsRepository;
use crate::data::repo::user_ai_settings_repository::UserAiSettingsRepository;
use crate::engine::ai::ai_provider::AiProvider;
use crate::engine::ai::ai_runtime_config::AiRuntimeConfig;
use crate::engine::ai::discovery_service::{DiscoveryFollowUp, DiscoveryService};
use crate::engine::builder::build_refusal::BuildRefusal;
use crate::engine::builder::build_runner::{BuildProgress, BuildRequest, BuildRunner};
use crate::engine::builder::out_of_memory::is_out_of_memory_stall;
use crate::engine::builder::portable_packager::{package_portable_zip, PackagedArtifact};
use crate::engine::builder::staged_files::describe_skipped;
use crate::engine::builder::work_cleaner;
use crate::engine::cloud::cloud_path::{is_cloud_uri, parse_cloud_uri};
use crate::engine::cloud::cloud_storage_registry::CloudStorageRegistry;
use crate::engine::console::console_registry::ConsoleRegistry;
use crate::engine::scheduler::build_keys_copy::left_out_note;
use crate::engine::scheduler::build_progress_writer::BuildProgressWriter;
use crate::engine::scheduler::candidate_fallback::{replace_refused_project, BlockedTarget};
use crate::engine::scheduler::job_game::JobGame;
use crate::engine::scheduler::running_job::RunningJob;
use crate::engine::scheduler::waiting_uploads::{show_ended_uploads, show_waiting};
use crate::engine::scheduler::work_locks::{WorkLock, WorkLocks};
use crate::engine::space::disk_place::DiskPlace;
use crate::engine::space::space_manager::SpaceManager;
use crate::engine::space::unfinished_file::UnfinishedFile;
use crate::engine::storage::active_games::ActiveGames;
use crate::engine::storage::build_uses::BuildUses;
use crate::engine::storage::cloud_deletions::CloudDeletions;
use crate::engine::storage::cloud_packages::CloudPackages;
use crate::engine::storage::storage_gate::StorageGate;
use crate::engine::storage::storage_scope::StorageScope;
use crate::util::app_logger;
use crate::util::cpu_count::CpuCountProvider;
use crate::util::file_progress::FileProgress;
use crate::util::file_storage::compute_storage_stats;
use crate::util::system_cpu_count::SystemCpuCount;
use crate::util::zip_crypto::{decrypt_zip_to_plain_streaming, is_zip_encrypted};

/// A build interrupted this many times by a restart is not retried: it may be what stops the server.
pub const MAX_JOB_INTERRUPTIONS: u32 = 3;
/// Maximum number of project candidates tried for each platform in a single build job before giving
/// up on `BUILD_BLOCKED` or `INCOMPATIBLE`.
pub const MAX_CANDIDATE_FALLBACKS: usize = 3;

/// Interval between periodic checks of available host/container CPU cores.
pub const CPU_REFRESH_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Debug, Clone)]
pub(super) struct QueuedJob {
    pub(super) game_id: String,
    pub(super) force: bool,
    /// `None` is every enabled platform.
    pub(super) targets: Option<Vec<TargetOs>>,
    /// Optional target GPU vendor for hardware-specific compilation.
    pub(super) gpu_vendor: Option<GpuVendor>,
    /// User who requested the job (`None` for scheduled/system jobs using the global AI config).
    pub(super) requested_by_user_id: Option<String>,
    /// Set by the queue, and changed by every request that the job joins. So whoever lets go of the
    /// queue can tell whether the job is still the same.
    pub(super) revision: u64,
}

impl QueuedJob {
    fn new(
        game_id: String,
        force: bool,
        targets: Option<Vec<TargetOs>>,
        gpu_vendor: Option<GpuVendor>,
        requested_by_user_id: Option<String>,
    ) -> Self {
        Self { game_id, force, targets, gpu_vendor, requested_by_user_id, revision: 0 }
    }

    /// False for the ones that the periodic check queues.
    fn is_requested_by_user(&self) -> bool {
        self.force || self.requested_by_user_id.is_some()
    }

    fn merge(&mut self, other: &QueuedJob) {
        self.revision = other.revision;
        self.force |= other.force;
        self.targets = merge_targets(self.targets.take(), other.targets.clone());
        if let Some(vendor) = other.gpu_vendor {
            self.gpu_vendor = Some(vendor);
        }
        // Preserve the first requester so later requests join without changing who pays for the job.
        if self.requested_by_user_id.is_none() {
            self.requested_by_user_id = other.requested_by_user_id.clone();
        }
    }
}

/// Where a job for the queue comes from.
enum JobOrigin {
    Request,
    /// A search that left the game in `preparing`. The job is dropped if it was cancelled meanwhile.
    Search,
    /// A restart. The job is already stored, and its interruptions count. With its log note.
    Restart(String),
}

pub struct RecompScheduler {
    pub(super) config: Arc<ServerConfig>,
    pub(super) game_repo: Arc<dyn GameRepository>,
    pub(super) artifact_repo: Arc<dyn ArtifactRepository>,
    pub(super) settings_repo: Arc<dyn SettingsRepository>,
    user_ai_repo: Arc<dyn UserAiSettingsRepository>,
    pub(super) active_games: Arc<ActiveGames>,
    pub(super) storage_gate: Arc<StorageGate>,
    pub(super) cloud_registry: Arc<CloudStorageRegistry>,
    pub(super) cloud_deletions: Arc<CloudDeletions>,
    pub(super) cloud_packages: Arc<CloudPackages>,
    pub build_uses: Arc<BuildUses>,
    /// Wakes `uploads_loop`
    pub(super) uploads_wake: Notify,
    ai_provider: Arc<dyn AiProvider>,
    pub(super) discovery_service: Arc<DiscoveryService>,
    build_runner: Arc<dyn BuildRunner>,
    cpu_count: Arc<dyn CpuCountProvider>,
    last_cpu_total: AtomicU32,
    pub(super) sse_tx: broadcast::Sender<SseEvent>,
    pub(super) queue: Mutex<VecDeque<QueuedJob>>,
    last_revision: AtomicU64,
    active_jobs: AtomicUsize,
    work_locks: Arc<WorkLocks>,
    pub(super) space: Arc<SpaceManager>,
    /// Jobs taken from the queue until `close_job`, by game id.
    pub(super) running: std::sync::Mutex<HashMap<String, RunningJob>>,
    /// Wakes `worker_loop`, its only consumer. Use `notify_one`: it is kept if the worker is busy.
    notify: Notify,
    /// Calls to `broadcast_server_status`.
    status_requests: AtomicU64,
    /// Held while a server status is read and sent, so that clients never end with an old one. Has
    /// the number of calls that the last one sent covers.
    sending_status: Mutex<u64>,
}

impl RecompScheduler {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        config: Arc<ServerConfig>,
        game_repo: Arc<dyn GameRepository>,
        artifact_repo: Arc<dyn ArtifactRepository>,
        settings_repo: Arc<dyn SettingsRepository>,
        user_ai_repo: Arc<dyn UserAiSettingsRepository>,
        active_games: Arc<ActiveGames>,
        storage_gate: Arc<StorageGate>,
        cloud_registry: Arc<CloudStorageRegistry>,
        cloud_deletions: Arc<CloudDeletions>,
        cloud_packages: Arc<CloudPackages>,
        ai_provider: Arc<dyn AiProvider>,
        discovery_service: Arc<DiscoveryService>,
        build_runner: Arc<dyn BuildRunner>,
        space: Arc<SpaceManager>,
        sse_tx: broadcast::Sender<SseEvent>,
    ) -> Self {
        Self::new_with_cpu_count(
            config,
            game_repo,
            artifact_repo,
            settings_repo,
            user_ai_repo,
            active_games,
            storage_gate,
            cloud_registry,
            cloud_deletions,
            cloud_packages,
            ai_provider,
            discovery_service,
            build_runner,
            space,
            Arc::new(SystemCpuCount),
            sse_tx,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new_with_cpu_count(
        config: Arc<ServerConfig>,
        game_repo: Arc<dyn GameRepository>,
        artifact_repo: Arc<dyn ArtifactRepository>,
        settings_repo: Arc<dyn SettingsRepository>,
        user_ai_repo: Arc<dyn UserAiSettingsRepository>,
        active_games: Arc<ActiveGames>,
        storage_gate: Arc<StorageGate>,
        cloud_registry: Arc<CloudStorageRegistry>,
        cloud_deletions: Arc<CloudDeletions>,
        cloud_packages: Arc<CloudPackages>,
        ai_provider: Arc<dyn AiProvider>,
        discovery_service: Arc<DiscoveryService>,
        build_runner: Arc<dyn BuildRunner>,
        space: Arc<SpaceManager>,
        cpu_count: Arc<dyn CpuCountProvider>,
        sse_tx: broadcast::Sender<SseEvent>,
    ) -> Self {
        let initial_cpu_total = cpu_count.available_cpus().max(1);
        Self {
            build_uses: Arc::default(),
            uploads_wake: Notify::new(),
            config,
            game_repo,
            artifact_repo,
            settings_repo,
            user_ai_repo,
            active_games,
            storage_gate,
            cloud_registry,
            cloud_deletions,
            cloud_packages,
            ai_provider,
            discovery_service,
            build_runner,
            cpu_count,
            last_cpu_total: AtomicU32::new(initial_cpu_total),
            sse_tx,
            queue: Mutex::new(VecDeque::new()),
            last_revision: AtomicU64::new(0),
            active_jobs: AtomicUsize::new(0),
            work_locks: space.work_locks(),
            space,
            running: std::sync::Mutex::default(),
            notify: Notify::new(),
            status_requests: AtomicU64::new(0),
            sending_status: Mutex::new(0),
        }
    }

    pub fn start_background_loops(self: &Arc<Self>) {
        let worker_sched = Arc::clone(self);
        tokio::spawn(async move {
            worker_sched.worker_loop().await;
        });

        let periodic_sched = Arc::clone(self);
        tokio::spawn(async move {
            periodic_sched.periodic_check_loop().await;
        });

        tokio::spawn(Arc::clone(self).uploads_loop());

        let cpu_sched = Arc::clone(self);
        tokio::spawn(async move {
            cpu_sched.periodic_cpu_refresh_loop().await;
        });

        let space = Arc::clone(&self.space);
        tokio::spawn(async move {
            loop {
                let wait = space.watch_builds().await;
                tokio::time::sleep(wait).await;
            }
        });

        let cache_sched = Arc::clone(self);
        tokio::spawn(async move {
            cache_sched.space.read_caches().await;
            cache_sched.broadcast_server_status().await;
        });
    }

    /// Current available CPU cores reported by the configured provider (always at least 1).
    pub fn available_cpus(&self) -> u32 {
        self.cpu_count.available_cpus().max(1)
    }

    /// Re-evaluates available CPU cores, clamps persisted `cpu_assigned` if it exceeds the
    /// current core count (or is 0), and broadcasts an updated `ServerStatus` if `cpu_total`
    /// changed or `cpu_assigned` was clamped.
    pub async fn reconcile_cpu_cores(&self) -> Result<AppSettings, RepoError> {
        let cpu_total = self.available_cpus();
        let current = self.settings_repo.get_settings().await?;

        let mut clamped_from: Option<u32> = None;
        let settings = if current.cpu_assigned < 1 || current.cpu_assigned > cpu_total {
            self.settings_repo
                .update_settings(&mut |settings| {
                    let clamped = settings.cpu_assigned.clamp(1, cpu_total);
                    if clamped != settings.cpu_assigned {
                        clamped_from = Some(settings.cpu_assigned);
                        settings.cpu_assigned = clamped;
                        true
                    } else {
                        false
                    }
                })
                .await?
        } else {
            current
        };

        let prev_total = self.last_cpu_total.swap(cpu_total, Ordering::SeqCst);
        let total_changed = prev_total != cpu_total;

        if let Some(previous) = clamped_from {
            app_logger::info(
                "RecompScheduler::reconcile_cpu_cores",
                &format!(
                    "clamped cpu_assigned from {} to {} (available cores: {})",
                    previous, settings.cpu_assigned, cpu_total
                ),
            );
        } else if total_changed {
            app_logger::info(
                "RecompScheduler::reconcile_cpu_cores",
                &format!(
                    "available CPU cores changed from {} to {}",
                    prev_total, cpu_total
                ),
            );
        }

        if total_changed || clamped_from.is_some() {
            self.broadcast_server_status().await;
        }

        Ok(settings)
    }

    /// Call it after saving a new `build_cache_mode`. Deleting the caches can take minutes, so it
    /// goes on in the background, and `build_cache_bytes` tells when it has ended.
    pub fn apply_cache_mode(self: &Arc<Self>, mode: BuildCacheMode) {
        if mode != BuildCacheMode::Minimal {
            return;
        }
        let sched = Arc::clone(self);
        tokio::spawn(async move {
            sched.space.delete_idle_caches().await;
            sched.broadcast_server_status().await;
        });
    }

    pub fn notify_settings_changed(&self) {
        self.notify.notify_one();
    }

    pub async fn queue_len(&self) -> usize {
        self.queue.lock().await.len()
    }

    pub fn active_jobs_count(&self) -> usize {
        self.active_jobs.load(Ordering::SeqCst)
    }

    /// Builds in the queue or running. A job is always in one of them, because the worker moves it
    /// while holding the queue.
    pub async fn pending_jobs(&self) -> usize {
        let queue = self.queue.lock().await;
        queue.len() + self.running.lock().unwrap().len()
    }

    pub async fn server_status(&self) -> Result<ServerStatus, RepoError> {
        let settings = self.settings_repo.get_settings().await?;
        Ok(self.status_with(&settings).await)
    }

    async fn status_with(&self, settings: &AppSettings) -> ServerStatus {
        let scope = StorageScope::active(&settings.cloud);
        let cpu_total = self.available_cpus();
        let queued_games = self
            .game_repo
            .list(None, Some("queued"), None, None)
            .await
            .unwrap_or_default();
        // After the games, and in one step: a job leaves the queue and counts as running at once
        let (active, queue_count) = {
            let queue = self.queue.lock().await;
            // A job that just started still has its game as queued
            let running = self.running.lock().unwrap();
            let queued_in_db = queued_games
                .iter()
                .filter(|g| scope.contains(g) && !running.contains_key(&g.id))
                .count();
            (self.active_jobs_count(), queue.len().max(queued_in_db))
        };

        let (quiet_active, quiet_resume_time) =
            is_in_blackout_now(settings.quiet_enabled, &settings.quiet_rules);

        let mode = if active > 0 {
            "compiling".to_string()
        } else if quiet_active {
            "quiet".to_string()
        } else {
            "idle".to_string()
        };

        ServerStatus {
            version: APP_VERSION.to_string(),
            mode,
            cpu_assigned: settings.cpu_assigned.clamp(1, cpu_total),
            cpu_total,
            concurrency: settings.concurrency.max(1),
            queue_count,
            active_jobs: active,
            quiet_active,
            quiet_resume_time,
            runner_mode: self.build_runner.mode_name().to_string(),
            builds_isolated: Some(self.build_runner.isolates_builds()),
            worker_online: self.build_runner.worker_online(),
            target_os: settings.target_os.clone(),
            storage: StorageStats {
                build_cache_bytes: self.space.cache_bytes(),
                ..compute_storage_stats(&self.config)
            },
            storage_backend: settings.cloud.storage_backend,
            active_cloud_provider: scope.cloud_provider(),
            storage_id: scope.webdav_storage(),
            cloud_connected: settings.cloud.connected,
            ai_config_mode: settings.ai_config_mode,
        }
    }

    /// Sends the status to the clients. Calls that arrive while one is being sent share the next
    /// one, which is read after all of them, so a burst of changes does not repeat it.
    pub async fn broadcast_server_status(&self) {
        let request = self.status_requests.fetch_add(1, Ordering::SeqCst) + 1;
        let mut covered = self.sending_status.lock().await;
        if *covered >= request {
            return;
        }
        let covering = self.status_requests.load(Ordering::SeqCst);
        match self.server_status().await {
            Ok(status) => {
                self.last_cpu_total.store(status.cpu_total, Ordering::SeqCst);
                let _ = self.sse_tx.send(SseEvent::ServerStatus(Box::new(status)));
                *covered = covering;
            }
            Err(err) => app_logger::warn(
                "RecompScheduler::broadcast_server_status",
                &format!("status not sent: {}", err),
            ),
        }
    }

    /// The same with settings that were just saved.
    pub async fn broadcast_status_with(&self, settings: &AppSettings) {
        let _sending = self.sending_status.lock().await;
        let status = self.status_with(settings).await;
        self.last_cpu_total.store(status.cpu_total, Ordering::SeqCst);
        let _ = self.sse_tx.send(SseEvent::ServerStatus(Box::new(status)));
    }

    pub async fn trigger_discovery(
        self: &Arc<Self>,
        game_id: String,
        auto_compile_after: bool,
    ) -> Result<Game, CodedError> {
        self.trigger_discovery_for_user(game_id, auto_compile_after, None)
            .await
    }

    pub async fn trigger_discovery_for_user(
        self: &Arc<Self>,
        game_id: String,
        auto_compile_after: bool,
        requested_by_user_id: Option<String>,
    ) -> Result<Game, CodedError> {
        let follow_up = if auto_compile_after {
            DiscoveryFollowUp::Build
        } else {
            DiscoveryFollowUp::None
        };
        let entry = self.storage_gate.enter().await;
        self.active_games
            .require(&game_id)
            .await?;
        let (saved, run) = self
            .discovery_service
            .begin_for_user(&game_id, follow_up, requested_by_user_id.clone())
            .await?;
        let Some(run) = run else {
            return Ok(saved); // already being worked on
        };
        if auto_compile_after {
            // A restart during the discovery must not forget that a build was requested
            let job = QueuedJob::new(game_id.clone(), true, None, None, requested_by_user_id.clone());
            self.persist_job(&job).await;
        }
        let work = entry.start_work();
        drop(entry);

        let sched = Arc::clone(self);
        tokio::spawn(async move {
            let _work = work; // until the build is in the queue
            let result = sched.discovery_service.finish(run).await;
            if auto_compile_after {
                sched.forget_job_unless_working(&game_id).await;
            }
            match result {
                Ok(outcome) if outcome.build_requested => {
                    sched
                        .enqueue_after_discovery(game_id, true, None, requested_by_user_id)
                        .await;
                }
                Ok(_) => {}
                Err(err) => {
                    app_logger::error(
                        "RecompScheduler::trigger_discovery",
                        &format!("discovery failed for {}: {}", game_id, err),
                    );
                }
            }
        });

        Ok(saved)
    }

    /// Queues the build that a finished discovery left in `preparing`.
    async fn enqueue_after_discovery(
        self: &Arc<Self>,
        game_id: String,
        force: bool,
        targets: Option<Vec<TargetOs>>,
        requested_by_user_id: Option<String>,
    ) {
        let job = QueuedJob::new(game_id.clone(), force, targets, None, requested_by_user_id);
        if let Err(err) = self.push_job(job, JobOrigin::Search).await {
            app_logger::error(
                "RecompScheduler::enqueue_after_discovery",
                &format!("could not queue {}: {}", game_id, err),
            );
            if self.is_queued(&game_id).await {
                return;
            }
            let enabled = self.enabled_platforms().await;
            self.discovery_service
                .release_status(&game_id, |game| {
                    let stuck = game.status == GameStatus::Preparing;
                    if stuck {
                        game.settle_status(&enabled);
                    }
                    stuck
                })
                .await;
        }
    }

    async fn is_queued(&self, game_id: &str) -> bool {
        self.queue.lock().await.iter().any(|j| j.game_id == game_id)
    }

    /// The waiting job of a game and its position, from 1.
    async fn queued_job(&self, game_id: &str) -> Option<(u32, QueuedJob)> {
        let q = self.queue.lock().await;
        let idx = q.iter().position(|j| j.game_id == game_id)?;
        Some((idx as u32 + 1, q[idx].clone()))
    }

    pub(super) async fn enabled_platforms(&self) -> TargetOsFlags {
        let settings = self.settings_repo.get_settings().await.unwrap_or_default();
        settings.target_os
    }

    async fn persist_job(&self, job: &QueuedJob) {
        let game_id = &job.game_id;
        if let Err(err) = self
            .game_repo
            .save_job(
                game_id,
                job.force,
                job.targets.as_deref(),
                job.gpu_vendor,
                job.requested_by_user_id.as_deref(),
            )
            .await
        {
            app_logger::error(
                "RecompScheduler::persist_job",
                &format!("job of game={} would not survive a restart: {}", game_id, err),
            );
        }
    }

    /// Deletes the stored job, unless the game is in the queue again.
    pub(super) async fn forget_job(&self, game_id: &str) {
        let q = self.queue.lock().await;
        if q.iter().any(|j| j.game_id == game_id) {
            return;
        }
        if let Err(err) = self.game_repo.delete_job(game_id).await {
            app_logger::error(
                "RecompScheduler::forget_job",
                &format!("could not delete the job of game={}: {}", game_id, err),
            );
        }
    }

    /// Deletes the job stored for an upload whose discovery ended without a build to queue.
    async fn forget_job_unless_working(&self, game_id: &str) {
        match self.game_repo.find_by_id(game_id).await {
            Ok(Some(game)) if !game.status.is_working() => self.forget_job(game_id).await,
            _ => {} // the job needs it, or recovery will sort it out
        }
    }

    /// Puts the jobs that a restart interrupted back in the queue, in their order, and takes the
    /// other games out of working statuses. Only for the active storage mode: the games of the others
    /// stay as they are until the mode changes to theirs. Call it before the loops start and requests
    /// come in, or with the storage gate closed.
    pub async fn recover_interrupted_jobs(self: &Arc<Self>) -> Result<(), String> {
        let mut games = self
            .game_repo
            .list(None, Some("working"), None, None)
            .await
            .map_err(|e| e.to_string())?;
        let scope = self.active_games.scope().await.map_err(|e| e.to_string())?;
        let waiting_for_mode: HashSet<String> = games
            .extract_if(.., |game| !scope.contains(game))
            .map(|game| game.id)
            .collect();
        let jobs = self.game_repo.list_jobs().await.map_err(|e| e.to_string())?;

        for job in jobs {
            if waiting_for_mode.contains(&job.game_id) {
                continue;
            }
            let Some(idx) = games.iter().position(|g| g.id == job.game_id) else {
                // It ended, but the server stopped before deleting it
                self.forget_job(&job.game_id).await;
                continue;
            };
            let game = games.remove(idx);
            if job.targets.as_ref().is_some_and(Vec::is_empty) {
                // Everything was built, and only uploads were left
                self.settle_after_builds(&game.id).await;
                self.forget_job(&game.id).await;
            } else if job.starts >= MAX_JOB_INTERRUPTIONS {
                self.fail_interrupted_job(&job.game_id, job.targets.as_deref())
                    .await;
            } else {
                let note = if job.starts == 0 {
                    "[Scheduler] The server restarted before this job started. It keeps its place in the queue."
                        .to_string()
                } else {
                    format!(
                        "[Scheduler] A server restart interrupted this job ({}/{}). Trying again.",
                        job.starts, MAX_JOB_INTERRUPTIONS
                    )
                };
                let queued = QueuedJob::new(
                    job.game_id,
                    job.force,
                    job.targets,
                    job.gpu_vendor,
                    job.requested_by_user_id,
                );
                self.requeue_interrupted(queued, note).await;
            }
        }

        // Working games without a stored job. Versions before the job table left builds like this,
        // but their "searching" and "preparing" games were mostly not waiting for a build.
        let enabled = self.enabled_platforms().await;
        games.sort_by_key(|g| {
            let position = g.queue_position.unwrap_or(u32::MAX);
            (g.status != GameStatus::Recompiling, position)
        });
        for game in games {
            if matches!(game.status, GameStatus::Queued | GameStatus::Recompiling) {
                let job = QueuedJob::new(game.id, false, None, None, None);
                self.persist_job(&job).await;
                let note = "[Scheduler] A server restart interrupted this job. Trying again.";
                self.requeue_interrupted(job, note.to_string()).await;
            } else {
                self.discovery_service
                    .release_status(&game.id, |g| {
                        g.settle_status(&enabled);
                        g.logs.push(JobLog::now(
                            "warn",
                            "[Scheduler] A server restart interrupted the project search.",
                        ));
                        true
                    })
                    .await;
            }
        }
        Ok(())
    }

    async fn requeue_interrupted(self: &Arc<Self>, job: QueuedJob, note: String) {
        let game_id = job.game_id.clone();
        app_logger::info(
            "RecompScheduler::requeue_interrupted",
            &format!("game={} {}", game_id, note),
        );
        if let Err(err) = self.push_entered(job, JobOrigin::Restart(note)).await {
            app_logger::error(
                "RecompScheduler::requeue_interrupted",
                &format!("game={} was queued with errors: {}", game_id, err),
            );
        }
    }

    async fn fail_interrupted_job(&self, game_id: &str, targets: Option<&[TargetOs]>) {
        let message = format!(
            "The server restarted {} times during this build, so it is not retried automatically. \
             The build may be using too much memory: check the server, then retry it by hand.",
            MAX_JOB_INTERRUPTIONS
        );
        app_logger::error(
            "RecompScheduler::fail_interrupted_job",
            &format!("game={}: {}", game_id, message),
        );
        let enabled = self.enabled_platforms().await;
        self.discovery_service
            .release_status(game_id, |game| {
                show_as_failed(game, targets, message.clone(), &enabled);
                game.logs
                    .push(JobLog::now("error", format!("[Scheduler] {}", message)));
                true
            })
            .await;
        self.forget_job(game_id).await;
    }

    pub async fn enqueue_recompile(
        self: &Arc<Self>,
        game_id: String,
        force: bool,
    ) -> Result<Game, CodedError> {
        self.enqueue_recompile_for_user(game_id, force, None, None)
            .await
    }

    pub async fn enqueue_recompile_for_user(
        self: &Arc<Self>,
        game_id: String,
        force: bool,
        gpu_vendor: Option<GpuVendor>,
        requested_by_user_id: Option<String>,
    ) -> Result<Game, CodedError> {
        let job = QueuedJob::new(game_id, force, None, gpu_vendor, requested_by_user_id);
        self.push_job(job, JobOrigin::Request).await
    }

    /// Queues a build of only these platforms. The builds of the others stay as they are.
    pub async fn enqueue_targets(
        self: &Arc<Self>,
        game_id: String,
        force: bool,
        targets: Vec<TargetOs>,
    ) -> Result<Game, CodedError> {
        self.enqueue_targets_for_user(game_id, force, targets, None, None)
            .await
    }

    pub async fn enqueue_targets_for_user(
        self: &Arc<Self>,
        game_id: String,
        force: bool,
        targets: Vec<TargetOs>,
        gpu_vendor: Option<GpuVendor>,
        requested_by_user_id: Option<String>,
    ) -> Result<Game, CodedError> {
        let job = QueuedJob::new(game_id, force, Some(targets), gpu_vendor, requested_by_user_id);
        self.push_job(job, JobOrigin::Request).await
    }

    /// Queues a job, or adds it to the one that the game has in the queue. If the game is being
    /// built, the new job waits for that build to end.
    async fn push_job(
        self: &Arc<Self>,
        job: QueuedJob,
        origin: JobOrigin,
    ) -> Result<Game, CodedError> {
        let _entry = self.storage_gate.enter().await;
        self.active_games
            .require(&job.game_id)
            .await?;
        self.push_entered(job, origin).await
    }

    /// Needs a game of the active storage mode, which must not change meanwhile.
    async fn push_entered(
        self: &Arc<Self>,
        mut job: QueuedJob,
        origin: JobOrigin,
    ) -> Result<Game, CodedError> {
        let game_id = job.game_id.clone();
        let mut owners = self.discovery_service.lock_owners().await;
        let mut game = self
            .game_repo
            .find_by_id(&game_id)
            .await?
            .ok_or_else(|| RepoError::GameNotFound(format!("game {} not found", game_id)))?;
        if matches!(origin, JobOrigin::Search) && !game.status.is_working() {
            return Ok(game);
        }

        let settings = self
            .settings_repo
            .get_settings()
            .await
            .unwrap_or_default();
        let (quiet_active, resume_time) =
            is_in_blackout_now(settings.quiet_enabled, &settings.quiet_rules);

        // Held until the status is saved, or the job could start before and be shown as queued
        let mut q = self.queue.lock().await;
        let idx = q.iter().position(|j| j.game_id == game_id);
        job.revision = self.last_revision.fetch_add(1, Ordering::SeqCst) + 1;
        if let Some(idx) = idx {
            q[idx].merge(&job);
            job = q[idx].clone();
        } else {
            q.push_back(job.clone());
        }
        // A cancelled job no longer has the status, so the new one is shown at once
        let running = self.running_job(&game_id).filter(|j| !j.is_released());
        if !matches!(origin, JobOrigin::Restart(_)) {
            // One row per game: until the running job ends, it has to cover both
            let mut stored = job.clone();
            if let Some(running) = &running {
                stored.merge(&running.request);
            }
            self.persist_job(&stored).await;
        }
        let pos = idx.map_or(q.len(), |idx| idx + 1) as u32;
        let platforms = job
            .targets
            .as_deref()
            .map(|t| format!(" Platforms: {}.", platform_names(t)))
            .unwrap_or_default();
        if running.is_some() {
            // The running job keeps the status, and `close_job` will show this one as queued
            let note = format!(
                "[Scheduler] Another build was requested. It will start when this one ends.{}",
                platforms
            );
            let result = self
                .game_repo
                .update(&game_id, &mut |game| {
                    JobLog::append_capped(&mut game.logs, [JobLog::now("info", note.clone())]);
                    true
                })
                .await;
            if let Ok(Some(saved)) = result {
                let _ = self
                    .sse_tx
                    .send(SseEvent::GameUpdated(Box::new(saved.clone())));
                game = saved;
            }
            drop(q);
            drop(owners);
            if idx.is_none() {
                self.broadcast_server_status().await;
            }
            return Ok(game);
        }
        let paused = quiet_active && !job.force;
        let mut new_logs = Vec::new();
        if let JobOrigin::Restart(note) = origin {
            new_logs.push(JobLog::now("warn", note));
        }
        new_logs.push(JobLog::now(
            "info",
            if paused {
                format!(
                    "[Scheduler] Job #{} queued. Deferred due to active quiet hours (resumes {}).{}",
                    pos,
                    resume_time.as_deref().unwrap_or("later"),
                    platforms
                )
            } else {
                format!(
                    "[Scheduler] Job #{} queued for recompilation.{}",
                    pos, platforms
                )
            },
        ));

        owners.remove(&game_id);
        let saved = self
            .game_repo
            .update(&game_id, &mut |game| {
                show_as_queued(game, pos, paused, resume_time.as_deref());
                JobLog::append_capped(&mut game.logs, new_logs.iter().cloned());
                true
            })
            .await?;
        if saved.is_none() {
            q.retain(|j| j.game_id != game_id); // deleted meanwhile
        }
        drop(q);
        let Some(saved) = saved else {
            self.forget_job(&game_id).await;
            return Err(RepoError::GameNotFound(format!("game {} not found", game_id)).into());
        };
        drop(owners);
        let _ = self
            .sse_tx
            .send(SseEvent::GameUpdated(Box::new(saved.clone())));
        if idx.is_none() {
            self.broadcast_server_status().await;
        }
        self.notify.notify_one();
        Ok(saved)
    }

    async fn worker_loop(self: Arc<Self>) {
        let freed_space = self.space.freed();
        loop {
            self.try_dispatch_next().await;
            tokio::select! {
                _ = self.notify.notified() => {}
                _ = freed_space.notified() => {}
                _ = tokio::time::sleep(Duration::from_secs(10)) => {}
            }
        }
    }

    async fn try_dispatch_next(self: &Arc<Self>) {
        let settings = self.settings_repo.get_settings().await.unwrap_or_default();
        let max_concurrency = (settings.concurrency.max(1) as usize)
            .min(self.build_runner.max_parallel_builds().unwrap_or(usize::MAX));
        let (quiet_active, resume_time) =
            is_in_blackout_now(settings.quiet_enabled, &settings.quiet_rules);

        // Jobs that got no disk space in this pass. They keep it from the ones behind them.
        let mut without_space: HashSet<String> = HashSet::new();
        loop {
            let active = self.active_jobs.load(Ordering::SeqCst);
            if active >= max_concurrency {
                break;
            }

            let candidate = {
                let q = self.queue.lock().await;
                // A game asked for again during its own job stays queued until that job is closed. The
                // lock also covers its cleanup, and `running` what the job has to build.
                q.iter()
                    .filter(|job| job.force || !quiet_active)
                    .filter(|job| !without_space.contains(&job.game_id))
                    .find_map(|job| Some((job.clone(), self.work_locks.try_lock(&job.game_id)?)))
            };
            let Some((job, using_folder)) = candidate else {
                break;
            };

            // Not with the queue locked, because deleting caches can take a while
            let space = match self.reserve_space(&job, &using_folder, &without_space).await {
                Ok(space) => Ok(space),
                Err(refused) if refused.refusal.can_fit_later() => {
                    if self.show_waiting_for_space(&job, *refused).await {
                        without_space.insert(job.game_id);
                    }
                    continue;
                }
                Err(refused) => Err(refused.refusal.build_failure()),
            };
            let job = {
                let mut q = self.queue.lock().await;
                let idx = q.iter().position(|queued| queued.revision == job.revision);
                let Some(job) = idx.and_then(|idx| q.remove(idx)) else {
                    // Cancelled or requested again meanwhile, so this space is not for what it needs
                    continue;
                };
                // Before releasing the queue, so that a cancellation always finds the job
                self.register_job(job.clone(), space);
                self.active_jobs.fetch_add(1, Ordering::SeqCst);
                job
            };
            // Before the job starts, so that this is sent before anything that the job changes
            self.broadcast_server_status().await;

            let sched = Arc::clone(self);
            tokio::spawn(async move {
                if let Err(err) = sched.game_repo.mark_job_started(&job.game_id).await {
                    app_logger::error(
                        "RecompScheduler::try_dispatch_next",
                        &format!("could not mark game={} as started: {}", job.game_id, err),
                    );
                }
                sched.run_and_clean(&job.game_id, &using_folder).await;
                sched.close_job(&job.game_id).await;
                drop(using_folder);
                sched.active_jobs.fetch_sub(1, Ordering::SeqCst);
                sched.broadcast_server_status().await;
                sched.notify.notify_one();
            });
        }

        // The jobs that are paused, cancelled or running no longer keep space from uploads
        let q = self.queue.lock().await;
        let not_waiting = self.space.retain_waiting(|game_id| {
            q.iter().any(|job| job.game_id == game_id && (job.force || !quiet_active))
        });
        for game_id in not_waiting {
            let Some(idx) = q.iter().position(|job| job.game_id == game_id) else {
                continue;
            };
            // The quiet hours stop it now, not the disk
            let mut is_queued = false;
            let saved = self
                .game_repo
                .update(&game_id, &mut |game| {
                    is_queued = game.status == GameStatus::Queued;
                    if is_queued {
                        show_as_queued(game, idx as u32 + 1, true, resume_time.as_deref());
                    }
                    is_queued
                })
                .await;
            if let (Ok(Some(game)), true) = (saved, is_queued) {
                let _ = self.sse_tx.send(SseEvent::GameUpdated(Box::new(game)));
            }
        }
    }

    /// Ends a running job: shows its game as queued if another build was requested meanwhile, or
    /// frees it if the job could not save the final status.
    async fn close_job(&self, game_id: &str) {
        let settings = self.settings_repo.get_settings().await.unwrap_or_default();
        let (quiet_active, resume_time) =
            is_in_blackout_now(settings.quiet_enabled, &settings.quiet_rules);
        // A cancelled job was already closed: a working status is of a newer search or request
        let released = self.running_job(game_id).is_some_and(|j| j.is_released());
        loop {
            let next = self.queued_job(game_id).await;
            self.discovery_service
                .release_status(game_id, |game| {
                    if let Some((pos, job)) = &next {
                        let paused = quiet_active && !job.force;
                        show_as_queued(game, *pos, paused, resume_time.as_deref());
                        return true;
                    }
                    let stuck = !released
                        && matches!(
                            game.status,
                            GameStatus::Queued | GameStatus::Preparing | GameStatus::Recompiling
                        );
                    if stuck {
                        game.settle_status(&settings.target_os);
                        game.logs.push(JobLog::now(
                            "error",
                            "[Scheduler] The job ended without saving its result.",
                        ));
                    }
                    stuck
                })
                .await;

            // `push_job` holds this lock too, so no request can come between the check and the end
            let mut owners = self.discovery_service.lock_owners().await;
            let queued = self.queued_job(game_id).await;
            if queued.is_some() != next.is_some() {
                continue; // the status does not match the queue any more
            }
            match queued {
                Some((_, job)) => {
                    owners.remove(game_id);
                    self.persist_job(&job).await; // no longer covers the job that ended
                }
                None if released && owners.contains_key(game_id) => {} // stored by the new search
                None => self.forget_job(game_id).await,
            }
            self.running.lock().unwrap().remove(game_id);
            return;
        }
    }

    async fn with_work_folder(
        &self,
        game_id: &str,
        action: fn(&ServerConfig, &str) -> Result<(), String>,
    ) -> Result<(), String> {
        let config = Arc::clone(&self.config);
        let id = game_id.to_string();
        let result = tokio::task::spawn_blocking(move || action(&config, &id))
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
        if let Err(err) = &result {
            app_logger::warn("RecompScheduler::with_work_folder", err);
        }
        result
    }

    /// Builds every enabled platform without going through the queue, and cleans up however it
    /// ends. A second job of the same game waits.
    pub async fn execute_build_job(&self, game_id: String) {
        self.execute_build_job_for_user(game_id, None).await;
    }

    pub async fn execute_build_job_for_user(
        &self,
        game_id: String,
        requested_by_user_id: Option<String>,
    ) {
        let using_folder = self.work_locks.lock(&game_id).await;
        let job = QueuedJob::new(game_id.clone(), true, None, None, requested_by_user_id);
        let space = self.reserve_space(&job, &using_folder, &HashSet::new()).await;
        self.register_job(job, space.map_err(|refused| refused.refusal.build_failure()));
        self.run_and_clean(&game_id, &using_folder).await;
        self.running.lock().unwrap().remove(&game_id);
    }

    /// Needs the work lock of the game, and its job in `running`.
    async fn run_and_clean(&self, game_id: &str, using_folder: &WorkLock) {
        let Some(job) = self.running_job(game_id) else {
            return;
        };
        match job.space.as_ref() {
            Ok(_) => self.prepare_and_run(game_id, &job).await,
            Err(reason) => self.fail_before_start(game_id, reason.clone()).await,
        }
        job.settled.cancel();
        if let (Ok(space), Some(_)) = (job.space.as_ref(), job.full_log.get()) {
            let finished_all = job.finished_all.load(Ordering::SeqCst);
            self.space.record_build(space, finished_all, !job.cancel.is_cancelled()).await;
        }
        self.build_runner.finish_job(game_id).await;
        // If this fails, the next startup or job tries again
        let _ = self
            .with_work_folder(game_id, work_cleaner::clean_game)
            .await;
        let settings = self.settings_repo.get_settings().await.unwrap_or_default();
        let keeps_cache = settings.build_cache_mode == BuildCacheMode::Automatic;
        self.space.settle_cache(game_id, using_folder, keeps_cache).await;
        if let Ok(space) = job.space.as_ref() {
            space.release();
        }
    }

    async fn fail_before_start(&self, game_id: &str, reason: String) {
        let Ok(Some(game)) = self.game_repo.find_by_id(game_id).await else {
            return;
        };
        let mut game = JobGame::new(game);
        game.log("error", format!("[Scheduler] {}", reason));
        self.save_failed(&mut game, reason).await;
    }

    async fn prepare_and_run(&self, game_id: &str, job: &RunningJob) {
        match self
            .with_work_folder(game_id, work_cleaner::prepare_job)
            .await
        {
            Ok(()) => self.run_build_job(game_id.to_string(), job).await,
            Err(err) => {
                let msg = format!("The work folder could not be prepared for the build: {}", err);
                self.fail_before_start(game_id, msg).await;
            }
        }
    }

    /// Removes what an interrupted run left behind. Call it before the loops start and requests
    /// come in.
    pub async fn clean_leftovers(&self) {
        // Of every storage mode: these are only temporary files
        let games = match self.game_repo.list(None, None, None, None).await {
            Ok(games) => games,
            Err(err) => {
                app_logger::warn("RecompScheduler::clean_leftovers", &err.to_string());
                Vec::new()
            }
        };
        if let Err(err) = self.cloud_packages.recover().await {
            app_logger::warn("RecompScheduler::clean_leftovers", &format!("waiting packages: {err}"));
        }
        self.show_uploads_of_an_earlier_run(&games).await;
        let ids: Vec<String> = games.into_iter().map(|g| g.id).collect();
        let config = Arc::clone(&self.config);
        let _ = tokio::task::spawn_blocking(move || {
            config.firmware().remove_unfinished();
            work_cleaner::clean_on_startup(&config, &ids)
        })
        .await;
    }

    /// Deletes the work folder of a deleted game, once no job is using it.
    pub async fn remove_work_folder(self: &Arc<Self>, game_id: String) {
        if let Some(_free) = self.work_locks.try_lock(&game_id) {
            let _ = self
                .with_work_folder(&game_id, work_cleaner::remove_game)
                .await;
            self.build_runner.remove_game(&game_id).await;
            self.space.forget_game(&game_id);
            return;
        }
        let sched = Arc::clone(self);
        tokio::spawn(async move {
            let _free = sched.work_locks.lock(&game_id).await;
            // The same name may have been uploaded again meanwhile
            if matches!(sched.game_repo.find_by_id(&game_id).await, Ok(None)) {
                let _ = sched
                    .with_work_folder(&game_id, work_cleaner::remove_game)
                    .await;
                sched.build_runner.remove_game(&game_id).await;
                sched.space.forget_game(&game_id);
            }
        });
    }

    /// Returns when nothing of the job is running any more, also if it is cancelled.
    async fn run_build_job(&self, game_id: String, job: &RunningJob) {
        tokio::select! {
            biased;
            _ = job.cancel.cancelled() => {}
            _ = self.build_game(game_id, job) => {}
        }
        if job.cancel.is_cancelled() {
            self.finish_cancelled_job(job).await;
        }
        self.finish_full_log(job).await;
    }

    /// Cancelling the job drops this future at any `await`: what must reach its end regardless
    /// runs in its own task with `job.hold()`.
    async fn build_game(&self, game_id: String, job: &RunningJob) {
        let Some(game) = self.game_repo.find_by_id(&game_id).await.ok().flatten() else {
            return;
        };
        let mut game = JobGame::new(game);

        let Ok(space) = job.space.as_ref() else {
            return;
        };
        for note in space.notes() {
            game.log("info", format!("[Scheduler] {}", note));
        }
        if let Some(warning) = space.warning() {
            game.log("warn", format!("[Scheduler] {}", warning));
        }
        let requested_by = job.request.requested_by_user_id.clone();
        self.clear_waiting_for_space(&mut game).await;

        // First of all, because the game is still shown as queued
        if let Err(err) = self.build_runner.wait_until_ready().await {
            self.mark_job_failed(&mut game, err).await;
            return;
        }

        // Resolve the effective AI configuration when the job actually starts (so mode or key
        // changes while queued are respected, and invalid personal keys never fall back to global).
        let settings = self.settings_repo.get_settings().await.unwrap_or_default();
        let resolved_ai = match AiRuntimeConfig::resolve_for_job(
            &settings,
            &self.config,
            self.user_ai_repo.as_ref(),
            requested_by.as_deref(),
        )
        .await
        {
            Ok(cfg) => cfg,
            Err(err) => {
                game.log("error", format!("[Scheduler] {}", err.message));
                self.save_failed(&mut game, err.message).await;
                return;
            }
        };

        // Ensure discovery/strategy exists before building
        let has_no_viable_candidates =
            !game.candidates.is_empty() && !game.candidates.iter().any(|c| c.feasible);
        let requested = self.running_job(&game_id).and_then(|job| job.request.targets);
        let targets = job_targets(&settings.target_os, requested.as_deref());
        let has_no_project =
            !targets.is_empty() && targets.iter().all(|os| game.repo_for_target(*os).is_none());
        let needs_full_search = !game.has_any_project()
            || (game.platform_repos.is_empty() && game.strategy.is_none())
            || (game.strategy.is_none() && has_no_viable_candidates);
        let mut pending_search = game.platforms_pending_search();
        pending_search.retain(|os| targets.contains(os));
        if !needs_full_search && !pending_search.is_empty() && job.request.is_requested_by_user() {
            // A job without any project searches for all its platforms, also the ones without the mark
            let searched = if has_no_project { targets.clone() } else { pending_search };
            if !self.search_for_platforms(&mut game, searched, &targets, requested_by).await {
                return;
            }
        } else if needs_full_search || has_no_project {
            match self
                .discovery_service
                .run_discovery_for_user(
                    &game_id,
                    DiscoveryFollowUp::ContinueJob,
                    requested_by.clone(),
                )
                .await
            {
                Ok(outcome) if outcome.found && outcome.viable => {
                    game.reload(outcome.game);
                }
                Ok(_) => {
                    app_logger::info(
                        "RecompScheduler::execute_build_job",
                        &format!("no buildable project found for {}; skipping build", game_id),
                    );
                    return;
                }
                Err(e) => {
                    self.mark_job_failed(&mut game, e).await;
                    return;
                }
            }
        }

        let settings = self.settings_repo.get_settings().await.unwrap_or_default();
        let requested = self.running_job(&game_id).and_then(|job| job.request.targets);
        let target_oses = job_targets(&settings.target_os, requested.as_deref());
        if target_oses.is_empty() {
            game.settle_status(&settings.target_os);
            game.log(
                "warn",
                format!(
                    "[Scheduler] Nothing to build: {} is no longer enabled in Settings.",
                    platform_names(requested.as_deref().unwrap_or_default())
                ),
            );
            self.save_build_state(&mut game).await;
            return;
        }
        let cpu_total = self.available_cpus();
        let cpu_cores = settings.cpu_assigned.clamp(1, cpu_total);

        // Prepare ROM for compilation: download temporarily if stored in Cloud, and decrypt
        // temporarily if password-protected so build tools / OpenCode can inspect it seamlessly.
        let mut temp_rom_cleanup: Vec<PathBuf> = Vec::new();
        // Created empty by `prepare_job`. No build of this job has run yet, so nothing in it can be
        // a link planted to redirect these copies.
        let job_rom_dir = self
            .config
            .work_dir
            .join(&game.id)
            .join(work_cleaner::ROM_DIR);
        let effective_rom_path: Option<PathBuf> = match game.rom_path.as_deref() {
            Some(raw_path) if !raw_path.trim().is_empty() => {
                if let Some((provider_id, file_id)) = parse_cloud_uri(raw_path) {
                    let Some(provider) = self.cloud_registry.get(provider_id) else {
                        self.mark_job_failed(
                            &mut game,
                            format!("cloud provider '{}' is not available", provider_id),
                        )
                        .await;
                        return;
                    };
                    let creds = match self.cloud_registry.credentials_for(&settings.cloud)
                    {
                        Ok(c) => c,
                        Err(e) => {
                            self.mark_job_failed(&mut game, e.message).await;
                            return;
                        }
                    };
                    let tmp_cloud_rom = job_rom_dir.join("rom_cloud_tmp.zip");
                    game.log(
                        "info",
                        format!(
                            "[Cloud] Downloading temporary ROM from {} for the build...",
                            provider.name()
                        ),
                    );
                    show_as_preparing(&mut game, "Downloading the ROM...");
                    self.save_build_state(&mut game).await;
                    let file = space.start_file(DiskPlace::Work);
                    let download = async {
                        provider
                            .download_file_to_path(&creds, &file_id, &tmp_cloud_rom)
                            .await
                            .map_err(|err| err.message)
                    };
                    if let Err(err) = file.follow(&tmp_cloud_rom, download).await {
                        self.fail_rom_copy(&mut game, job, &file, err).await;
                        return;
                    }
                    drop(file);
                    space.set_written(DiskPlace::Work, file_size(&tmp_cloud_rom));
                    temp_rom_cleanup.push(tmp_cloud_rom.clone());
                    Some(tmp_cloud_rom)
                } else {
                    Some(PathBuf::from(raw_path))
                }
            }
            _ => None,
        };

        let resolved_rom_for_build = match effective_rom_path {
            Some(ref p) if p.exists() && is_zip_encrypted(p).unwrap_or(false) => {
                let Some(pw) = settings
                    .cloud
                    .zip_password_raw
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                else {
                    for f in &temp_rom_cleanup {
                        let _ = std::fs::remove_file(f);
                    }
                    self.mark_job_failed(
                        &mut game,
                        "The ROM is password-encrypted, but no ZIP password is configured in Settings → Storage."
                            .to_string(),
                    )
                    .await;
                    return;
                };
                show_as_preparing(&mut game, "Decrypting the ROM...");
                self.save_build_state(&mut game).await;
                let plain_tmp = job_rom_dir.join("rom_build_plain.zip");
                let src_clone = p.clone();
                let dst_clone = plain_tmp.clone();
                let work = job.hold();
                let file = space.start_file(DiskPlace::Work);
                let progress = file.progress().clone();
                let dec_res = tokio::task::spawn_blocking(move || {
                    let _work = work;
                    decrypt_zip_to_plain_streaming(&src_clone, &dst_clone, &pw, &progress)
                })
                .await
                .map_err(|e| format!("decrypt task failed: {}", e))
                .and_then(|r| r);
                if let Err(err) = dec_res {
                    for f in &temp_rom_cleanup {
                        let _ = std::fs::remove_file(f);
                    }
                    let _ = std::fs::remove_file(&plain_tmp);
                    self.fail_rom_copy(&mut game, job, &file, err).await;
                    return;
                }
                // The encrypted download is not needed any more, and it is as big as the ROM
                for f in temp_rom_cleanup.drain(..) {
                    let _ = std::fs::remove_file(f);
                }
                temp_rom_cleanup.push(plain_tmp.clone());
                Some(plain_tmp)
            }
            other => other,
        };

        let copies = temp_rom_cleanup.iter().map(|copy| file_size(copy)).sum();
        space.finish_step(DiskPlace::Work, copies);

        game.status = GameStatus::Recompiling;
        game.progress = 10;
        game.progress_label = Some("Compiling · 10%".to_string());
        game.phase_index = 3;
        game.queue_position = None;
        game.stalled_since = None;
        game.build_activity = Some(BuildActivity::starting_now());
        game.error_diagnosis = None;
        game.log(
            "info",
            format!(
                "[Scheduler] Allocated {}/{} CPU cores ({} runner).",
                cpu_cores,
                cpu_total,
                self.build_runner.mode_name()
            ),
        );

        let full_log = self.start_full_log(job, &settings, resolved_ai.api_key.as_deref());
        self.save_build_state(&mut game).await;

        // Next to the ROM, so that it is deleted with it
        let build_keys = match self.copy_keys(&game, &job_rom_dir).await {
            Ok(None) => None,
            Ok(Some((dir, left_out))) => {
                if let Some(note) = left_out_note(&left_out) {
                    full_log.write("info", &note).await;
                    game.log("info", note);
                    self.save_build_state(&mut game).await;
                }
                Some(dir)
            }
            Err(err) => {
                self.mark_job_failed(&mut game, err).await;
                return;
            }
        };

        let total_targets = target_oses.len();
        // The platforms that share the projects of the game, also the ones that this job skips
        let mut platforms = settings.target_os.enabled_targets();
        platforms.extend(target_oses.iter().filter(|os| !settings.target_os.get_os(**os)));
        let mut attempts_made = 0usize;
        let mut discarded_attempts: Vec<DiscardedAttempt> = Vec::new();
        let mut succeeded_targets = 0usize;
        // Why the last upload failed, and the size of its package
        let mut waiting_upload: Option<u64> = None;
        let mut skipped_targets = 0usize;
        let mut target_failures: Vec<String> = Vec::new();
        let mut blocked_targets: Vec<TargetOs> = Vec::new();
        let mut hit_limit = false;
        // The project fits, but what the user uploaded does not: another one could need the same
        let mut user_files: Vec<(TargetOs, BuildRefusal)> = Vec::new();
        // Refusals that hold for every platform, by project, so that the agent only runs once
        let mut refused_projects: HashMap<String, BuildRefusal> = HashMap::new();
        // The same for the whole job, also if the user uploads other files meanwhile
        let mut firmware_keys: Option<FirmwareKeysCheck> = None;
        let mut stop_reason: Option<String> = None;
        let mut local_package_bytes = 0u64;

        // Each round builds the platforms that still have to be tried: first all of them, and then
        // only the ones that got another project after a refusal. There are at most
        // `MAX_CANDIDATE_FALLBACKS` rounds.
        let mut pending = target_oses.clone();
        while !pending.is_empty() {
            attempts_made += 1;
            let default_commit_hash = game
                .repo
                .as_ref()
                .map(|r| r.commit_hash.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "local01".to_string());
            let default_version = game
                .repo
                .as_ref()
                .map(|r| r.version.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "v1.0.0".to_string());

            full_log
                .write(
                    "info",
                    &format!(
                        "[Scheduler] {} {} ({}), {} CPU cores.",
                        game.title, default_version, default_commit_hash, cpu_cores
                    ),
                )
                .await;

            // With its next candidate, if there is one
            let mut blocked: Vec<(BlockedTarget, String, Option<ProjectCandidate>)> = Vec::new();
            let can_switch = attempts_made < MAX_CANDIDATE_FALLBACKS;

            for (target_idx, target_os) in target_oses.iter().copied().enumerate() {
                if !pending.contains(&target_os) {
                    continue;
                }
                let target_repo = game.repo_for_target(target_os).cloned();
                let target_strategy = game.strategy_for_target(target_os).cloned();
                let explicitly_unmatched = game
                    .assignment_for_target(target_os)
                    .is_some_and(|a| a.repo.is_none());
                if explicitly_unmatched {
                    skipped_targets += 1;
                    let msg = format!(
                        "[Scheduler] Skipping {} — no compatible upstream repository was found for this platform.",
                        target_os.display_name()
                    );
                    full_log.write("warn", &msg).await;
                    game.log("warn", msg);
                    self.save_build_state(&mut game).await;
                    continue;
                }
                let project_key = target_repo
                    .as_ref()
                    .map(|r| ProjectCandidate::normalize_url(&r.url))
                    .unwrap_or_default();
                if let Some(refusal) = refused_projects.get(&project_key) {
                    let failure = format!("{}: {}", target_os.display_name(), refusal.reason());
                    let note = format!(
                        "[Scheduler] Not building for {}: the project was already refused in this job. {}",
                        target_os.display_name(),
                        refusal.reason()
                    );
                    full_log.write("warn", &note).await;
                    game.log("warn", note);
                    match BlockedTarget::new(target_os, target_repo, refusal) {
                        Some(target) => {
                            let next =
                                self.save_refusal(&mut game, &target, &platforms, can_switch).await;
                            blocked.push((target, failure, next));
                        }
                        None => {
                            user_files.push((target_os, refusal.clone()));
                            target_failures.push(failure);
                        }
                    }
                    continue;
                }
                let commit_hash = target_repo
                    .as_ref()
                    .map(|r| r.commit_hash.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| default_commit_hash.clone());
                let version = target_repo
                    .as_ref()
                    .map(|r| r.version.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| default_version.clone());

                full_log
                    .write(
                        "info",
                        &format!(
                            "[Scheduler] Starting build for {} (repo: {}, {} @ {}).",
                            target_os.display_name(),
                            target_repo
                                .as_ref()
                                .map(|r| r.name.as_str())
                                .unwrap_or("local"),
                            version,
                            commit_hash
                        ),
                    )
                    .await;
                // Steam Deck always uses an integrated AMD APU (RDNA 2 / RADV).
                let effective_gpu = if target_os == TargetOs::Steamdeck {
                    Some(job.request.gpu_vendor.unwrap_or(GpuVendor::AmdIntegrated))
                } else {
                    job.request.gpu_vendor
                };
                if let Some(activity) = &mut game.build_activity {
                    activity.set_target(target_os, effective_gpu, target_idx + 1, total_targets);
                }
                if total_targets > 1 {
                    game.log(
                        "info",
                        format!(
                            "[Scheduler] [{}/{}] Starting build for {}.",
                            target_idx + 1,
                            total_targets,
                            target_os.display_name()
                        ),
                    );
                }
                self.save_build_state(&mut game).await;

                let (store, console_id) = (self.config.firmware(), game.console_id);
                let is_first_check = firmware_keys.is_none();
                let known_keys = firmware_keys.take();
                let (firmware, keys_check) = tokio::task::spawn_blocking(move || {
                    let adapter = ConsoleRegistry::new_default().get(console_id)?;
                    let keys = known_keys.unwrap_or_else(|| store.check_keys(adapter.as_ref()));
                    Some((store.find(adapter.as_ref()), keys))
                })
                .await
                .ok()
                .flatten()
                .unwrap_or_default();
                let keys_check = firmware_keys.insert(keys_check).clone();
                if keys_check.status == FirmwareKeysStatus::Mismatch && is_first_check {
                    let newest =
                        keys_check.newest_key.as_ref().map(|key| format!(", and the newest key is {key}"));
                    let msg = format!(
                        "[Scheduler] The console keys do not open the configured firmware: it needs {}{}. A game that needs data of the firmware may fail or miss some features. Upload both from the same console and version in Settings → Consoles & Target OS.",
                        keys_check.needed_key.as_deref().unwrap_or("another key"),
                        newest.unwrap_or_default(),
                    );
                    full_log.write("warn", &msg).await;
                    game.log("warn", msg);
                    self.save_build_state(&mut game).await;
                }

                let (prog_tx, mut prog_rx) = mpsc::channel::<BuildProgress>(256);
                let (metrics_tx, mut metrics_rx) = mpsc::channel::<BuildMetrics>(32);
                let game_repo_prog = Arc::clone(&self.game_repo);
                let sse_prog = self.sse_tx.clone();
                let sse_metrics = self.sse_tx.clone();
                let cancel_metrics = job.cancel.clone();
                let gid_prog = game.id.clone();
                let target_short = target_os.short_label();

                // Forward ephemeral CPU metrics directly over SSE without touching SQLite or
                // `BuildProgressWriter` (so telemetry ticks never reset stall detection).
                let metrics_task = tokio::spawn(async move {
                    loop {
                        tokio::select! {
                            biased;
                            _ = cancel_metrics.cancelled() => break,
                            sample = metrics_rx.recv() => match sample {
                                Some(metrics) => {
                                    let _ = sse_metrics.send(SseEvent::BuildMetrics(metrics));
                                }
                                None => break,
                            }
                        }
                    }
                });

                let stall_warning = self.config.build_stall_warning;
                let work = job.hold();
                let step_log = Arc::clone(&full_log);
                let progress_task = tokio::spawn(async move {
                    let _work = work;
                    let mut writer =
                        BuildProgressWriter::new(game_repo_prog, sse_prog, gid_prog, stall_warning);
                    // Retries and markers can go back to an earlier step, the progress cannot
                    let (mut progress, mut phase_index) = (0, 0);
                    while let Some(ev) = writer.next_event(&mut prog_rx).await {
                        // The runner writes the tool output itself, without cutting its lines
                        if let Some(step) = ev.log.as_ref().filter(|log| !log.detail) {
                            step_log.write_step(step).await;
                        }
                        progress = ev.progress.max(progress);
                        phase_index = ev.phase_index.max(phase_index);
                        let scaled_progress = if total_targets > 1 {
                            let base = (target_idx as u32 * 100) / total_targets as u32;
                            let span = 100 / total_targets as u32;
                            (base + (progress as u32 * span) / 100).min(99) as u8
                        } else {
                            progress
                        };
                        let label = if total_targets > 1 {
                            format!(
                                "[{}/{} {}] {}",
                                target_idx + 1,
                                total_targets,
                                target_short,
                                ev.label
                            )
                        } else {
                            ev.label
                        };
                        writer
                            .record(BuildProgressUpdate {
                                progress: scaled_progress,
                                progress_label: Some(label),
                                phase_index,
                                indeterminate: ev.indeterminate,
                                last_activity_at: None,
                                stalled_since: None,
                                new_logs: ev.log.into_iter().collect(),
                            })
                            .await;
                    }
                    writer.finish().await
                });

                let ai_cfg = resolved_ai.clone();
                let req = BuildRequest {
                    game_id: game.id.clone(),
                    console_id: game.console_id,
                    game_title: game.title.clone(),
                    title_id: game.title_id.clone(),
                    repo_url: target_repo.as_ref().map(|r| r.url.clone()),
                    commit_hash: commit_hash.clone(),
                    version: version.clone(),
                    strategy: target_strategy.clone(),
                    rom_path: resolved_rom_for_build.clone(),
                    keys_dir: build_keys.clone(),
                    firmware_path: firmware.as_ref().map(|(path, _)| path.clone()),
                    firmware_keys: keys_check,
                    work_dir: self.config.work_dir.clone(),
                    opencode_home: ai_cfg.agent_home_dir,
                    opencode_token: ai_cfg.api_key,
                    opencode_model: ai_cfg.model,
                    opencode_fallback_model: ai_cfg.opencode_fallback_model,
                    ai_provider: ai_cfg.provider,
                    ai_transport: ai_cfg.transport,
                    target_os,
                    gpu_vendor: effective_gpu,
                    cpu_cores,
                    memory_limit_mb: None,
                    simulate: self.config.simulate_pipeline,
                    cancel: job.cancel_build.clone(),
                    full_log: Arc::clone(&full_log),
                    metrics_tx: Some(metrics_tx),
                };

                let runner = Arc::clone(&self.build_runner);
                let work = job.hold();
                let build_task = tokio::spawn(async move {
                    let _work = work;
                    let output = runner.run_build(req, prog_tx).await?;
                    if let (Some((_, archive)), Some(dir)) = (firmware, output.staged_dir.clone()) {
                        let search = tokio::task::spawn_blocking(move || archive.find_raw_copy(&dir));
                        let found = search.await.map_err(|e| e.to_string())??;
                        if let Some(name) = found {
                            return Err(format!(
                                "The package has a raw file of the console firmware: {:?}. Only the data that the game needs, extracted from it, may be there.",
                                name
                            ));
                        }
                    }
                    Ok(output)
                });
                let build_res = build_task
                    .await
                    .unwrap_or_else(|e| Err(format!("build task failed: {}", e)));
                let _ = metrics_task.await;
                let unsaved_logs = progress_task.await.unwrap_or_default();

                // Reload latest game after progress updates
                match self.game_repo.find_by_id(&game.id).await {
                    Ok(Some(reloaded)) => game.reload(reloaded),
                    // Deleted meanwhile: saving it again would bring it back
                    Ok(None) => return,
                    Err(_) => {}
                }
                game.add_logs(unsaved_logs);

                let output = match build_res {
                    Ok(out) => out,
                    Err(_) if job.stop_reason().is_some() => {
                        stop_reason = job.stop_reason();
                        break;
                    }
                    Err(err) => {
                        full_log.write("error", &format!("[Build] Error: {}", err)).await;
                        game.log(
                            "error",
                            format!("[Build/{}] Error: {}", target_os.short_label(), err),
                        );
                        let failure = format!("{}: {}", target_os.display_name(), err);
                        let refusal =
                            BuildRefusal::from_error(&err).filter(|_| !job.cancel.is_cancelled());
                        let Some(refusal) = refusal else {
                            target_failures.push(failure);
                            continue;
                        };
                        match BlockedTarget::new(target_os, target_repo, &refusal) {
                            Some(target) => {
                                let next = self
                                    .save_refusal(&mut game, &target, &platforms, can_switch)
                                    .await;
                                blocked.push((target, failure, next));
                            }
                            None => {
                                user_files.push((target_os, refusal.clone()));
                                target_failures.push(failure);
                            }
                        }
                        if !project_key.is_empty() && refusal.is_for_every_platform() {
                            refused_projects.insert(project_key, refusal);
                        }
                        continue;
                    }
                };

                let cloud_provider = StorageScope::of(&game).cloud_provider();
                let is_encrypted = cloud_provider.is_some() && settings.cloud.encrypts_files();
                let artifact_id = format!("art-{}", Uuid::new_v4().simple());

                let source = PackageSource {
                    game_id: game.id.clone(),
                    game_title: game.title.clone(),
                    title_id: game.title_id.clone(),
                    version: version.clone(),
                    commit_hash: commit_hash.clone(),
                    target_os,
                    staged_dir: output.staged_dir.clone(),
                    allow_stub: self.config.simulate_pipeline,
                };
                let new_build = |packaged: &PackagedArtifact, file_path: String| BuildArtifact {
                    id: artifact_id.clone(),
                    game_id: game_id.clone(),
                    version: version.clone(),
                    commit_hash: commit_hash.clone(),
                    target_os,
                    gpu_vendor: effective_gpu,
                    file_name: packaged.file_name.clone(),
                    file_path,
                    size_bytes: packaged.size_bytes,
                    sha256: packaged.sha256.clone(),
                    is_current: true,
                    created_at: Utc::now().to_rfc3339(),
                    encrypted: is_encrypted,
                    repo_name: target_repo.as_ref().map(|r| r.name.clone()),
                    repo_url: target_repo.as_ref().map(|r| r.url.clone()),
                };
                // The file has no row in the database yet
                let unregistered_file;

                let packaged = if cloud_provider.is_some() {
                        let zip_pw = settings.cloud.zip_password().map(String::from);
                        let zip_pw = zip_pw.filter(|_| settings.cloud.encrypts_files());
                        if settings.cloud.encrypts_files() && zip_pw.is_none() {
                            for f in &temp_rom_cleanup {
                                let _ = std::fs::remove_file(f);
                            }
                            self.mark_job_failed(
                                &mut game,
                                "The game is stored in the cloud, but the ZIP password (AES-256) is missing in Settings → Storage."
                                    .to_string(),
                            )
                            .await;
                            return;
                        }

                        // The build has already run: do not write where it could have left a link
                        let tmp_pkg_dir = self.cloud_packages.folder_of(&artifact_id);
                        let remove_tmp = RemoveOnDrop::new(Some(tmp_pkg_dir.clone()), job);
                        let file = space.start_file(DiskPlace::Work);
                        let packaging = package_in_background(
                            source,
                            tmp_pkg_dir.clone(),
                            zip_pw,
                            remove_tmp,
                            file.progress().clone(),
                        );
                        let (packaged, remove_tmp) = match packaging.await {
                            Ok(done) => done,
                            Err(_) if file.is_stopped() => {
                                stop_reason = job.stop_reason();
                                break;
                            }
                            Err(err) => {
                                let _ = std::fs::remove_dir_all(&tmp_pkg_dir);
                                for f in &temp_rom_cleanup {
                                    let _ = std::fs::remove_file(f);
                                }
                                self.mark_job_failed(&mut game, err).await;
                                return;
                            }
                        };

                        drop(file); // it stops growing, and goes away once it is uploaded

                        if let Some(staged) = output.staged_dir.as_deref() {
                            let _ = std::fs::remove_dir_all(staged);
                        }
                        if let Some(note) = describe_skipped(&packaged.skipped) {
                            let note = format!("[Packager/{}] {}", target_os.short_label(), note);
                            game.log("warn", note);
                        }
                        log_library_notes(&mut game, &packaged, target_os);
                        let build = new_build(&packaged, String::new());
                        job.set_package(Some(build.id.clone()));
                        if let Err(err) = self.keep_package(&packaged.file_path, &build, &game).await {
                            job.set_package(None);
                            let _ = std::fs::remove_dir_all(&tmp_pkg_dir);
                            for f in &temp_rom_cleanup {
                                let _ = std::fs::remove_file(f);
                            }
                            self.mark_job_failed(&mut game, err.to_string()).await;
                            return;
                        }
                        remove_tmp.keep();
                        // From here on, a restart does not build this platform again
                        self.mark_target_built(&game.id, target_os);
                        self.persist_targets_left(&game.id, &target_oses, target_os).await;

                        let stored = self.cloud_packages.store(&build.id, &settings.cloud).await;
                        job.set_package(None);
                        let error = match stored {
                            Ok(Some(stored)) => {
                                self.prune_builds(&game.id, &settings).await;
                                let kind = if is_encrypted { ", AES-256 -> Cloud" } else { " -> Cloud" };
                                show_built(&mut game, &stored, kind);
                                succeeded_targets += 1;
                                continue;
                            }
                            // The loop of the uploads was faster, or somebody discarded it
                            Ok(None) => "Its upload has not ended.".to_string(),
                            Err(err) => err.message,
                        };
                        let note = format!(
                            "[Packager/{}] {} is ready, but it is not in the cloud yet: {}",
                            target_os.short_label(),
                            build.file_name,
                            error
                        );
                        full_log.write("warn", &note).await;
                        game.log("warn", note);
                        waiting_upload = Some(build.size_bytes);
                        continue;
                    } else {
                        let builds_dir = self.config.builds_dir.clone();
                        let remove_file = RemoveOnDrop::new(None, job);
                        let file = space.start_file(DiskPlace::Builds);
                        let progress = file.progress().clone();
                        let packaging =
                            package_in_background(source, builds_dir, None, remove_file, progress);
                        let (packaged, remove_file) = match packaging.await {
                            Ok(done) => done,
                            Err(_) if file.is_stopped() => {
                                stop_reason = job.stop_reason();
                                break;
                            }
                            Err(err) => {
                                for f in &temp_rom_cleanup {
                                    let _ = std::fs::remove_file(f);
                                }
                                self.mark_job_failed(&mut game, err).await;
                                return;
                            }
                        };
                        unregistered_file = Some(remove_file);
                        drop(file);
                        local_package_bytes += packaged.size_bytes;
                        space.set_written(DiskPlace::Builds, local_package_bytes);
                        packaged
                    };

                if let Some(note) = describe_skipped(&packaged.skipped) {
                    game.log(
                        "warn",
                        format!("[Packager/{}] {}", target_os.short_label(), note),
                    );
                }

                log_library_notes(&mut game, &packaged, target_os);

                let artifact = new_build(&packaged, packaged.file_path.to_string_lossy().to_string());

                // The package is ready: record it even if the job is cancelled now. From here on, only
                // this task decides what happens to the file.
                let artifact_repo = Arc::clone(&self.artifact_repo);
                let cloud_deletions = Arc::clone(&self.cloud_deletions);
                let (to_insert, cloud) = (artifact.clone(), settings.cloud.clone());
                let work = job.hold();
                let insert_task = tokio::spawn(async move {
                    let _work = work;
                    if let Some(file) = unregistered_file {
                        file.keep();
                    }
                    register_artifact(artifact_repo, &cloud_deletions, to_insert, &cloud).await
                });
                let inserted = insert_task
                    .await
                    .unwrap_or_else(|e| Err(RepoError::Database(e.to_string())));
                if let Err(err) = inserted {
                    for f in &temp_rom_cleanup {
                        let _ = std::fs::remove_file(f);
                    }
                    self.mark_job_failed(&mut game, err.to_string()).await;
                    return;
                }

                self.prune_builds(&game.id, &settings).await;
                self.mark_target_built(&game.id, target_os);
                succeeded_targets += 1;
                show_built(&mut game, &artifact, "");
            }

            pending.clear();
            if let Some(reason) = &stop_reason {
                full_log.write("error", &format!("[Scheduler] {}", reason)).await;
                game.log("error", format!("[Scheduler] {}", reason));
                target_failures.extend(blocked.into_iter().map(|(_, failure, _)| failure));
                target_failures.push(reason.clone());
                break;
            }
            if blocked.is_empty() {
                break;
            }

            // Platforms that share the blocked project are told together
            let mut discarded_now: Vec<(DiscardedAttempt, Vec<TargetOs>)> = Vec::new();
            for (target, _, _) in &blocked {
                let attempt = DiscardedAttempt::new(&game, target);
                match discarded_now.iter_mut().find(|(known, _)| known.is_same_project(&attempt)) {
                    Some((known, targets)) => {
                        known.reasons.extend(attempt.reasons);
                        targets.push(target.target_os);
                    }
                    None => discarded_now.push((attempt, vec![target.target_os])),
                }
            }
            for (attempt, targets) in discarded_now {
                let discard_log = format!(
                    "[Scheduler] Candidate {} ({}) for {} was discarded due to {}: {}",
                    attempt.name,
                    if attempt.url.is_empty() { "unknown URL" } else { &attempt.url },
                    platform_names(&targets),
                    if attempt.is_wrong_project { "INCOMPATIBLE" } else { "BUILD_BLOCKED" },
                    dedup_reasons(&attempt.reasons)
                );
                full_log.write("warn", &discard_log).await;
                game.log("warn", discard_log);
                match discarded_attempts.iter_mut().find(|known| known.is_same_project(&attempt)) {
                    Some(known) => known.reasons.extend(attempt.reasons),
                    None => discarded_attempts.push(attempt),
                }
            }

            // The new project has its own checkout, so the ones of platforms that are done can stay
            let is_all_blocked = succeeded_targets == 0 && target_failures.is_empty();
            for (target, failure, next) in blocked {
                let target_os = target.target_os;
                let (level, note) = match next {
                    Some(next) if can_switch => {
                        let note = format!(
                            "[Scheduler] Falling back to next viable candidate for {} (attempt {}/{}): {} ({}).",
                            target_os.display_name(),
                            attempts_made + 1,
                            MAX_CANDIDATE_FALLBACKS,
                            next.repo.name,
                            next.repo.url
                        );
                        pending.push(target_os);
                        ("info", note)
                    }
                    next => {
                        hit_limit |= next.is_some();
                        blocked_targets.push(target_os);
                        target_failures.push(failure);
                        let mut why = if next.is_some() {
                            format!("the limit of {} candidates was reached", MAX_CANDIDATE_FALLBACKS)
                        } else {
                            "no other viable candidate is available".to_string()
                        };
                        if let Some(next) = next.filter(|_| target.is_wrong_project) {
                            why.push_str(&format!(". The next build tries {}", next.repo.name));
                        }
                        let name = target_os.display_name();
                        ("warn", format!("[Scheduler] No fallback for {}: {}.", name, why))
                    }
                };
                full_log.write(level, &note).await;
                game.log(level, note);
            }
            if pending.is_empty() {
                break;
            }

            if is_all_blocked {
                if let Err(err) = self
                    .with_work_folder(&game.id, work_cleaner::reset_for_candidate_switch)
                    .await
                {
                    let warn_log = format!(
                        "[Scheduler] Work folder reset warning before switching candidate: {}",
                        err
                    );
                    full_log.write("warn", &warn_log).await;
                    game.log("warn", warn_log);
                }
            }

            let first_pending = target_oses.iter().position(|os| pending.contains(os)).unwrap_or(0);
            game.progress = (first_pending * 100 / total_targets).max(10) as u8;
            game.progress_label = Some("Switching to fallback candidate...".to_string());
            game.phase_index = 3;
            game.stalled_since = None;
            self.save_build_state(&mut game).await;
        }

        // Always remove temporary downloaded/decrypted ROM caches once compilation ends
        for f in &temp_rom_cleanup {
            let _ = std::fs::remove_file(f);
        }

        let has_failed = stop_reason.is_some() || !target_failures.is_empty();
        if let Some(size_bytes) = waiting_upload.filter(|_| succeeded_targets == 0 && !has_failed) {
            let is_full_job = total_targets >= settings.target_os.enabled_targets().len();
            job.finished_all.store(is_full_job, Ordering::SeqCst);
            show_waiting(&mut game, size_bytes, &settings.target_os);
            self.save_build_state(&mut game).await;
            return;
        }

        if let Some(reason) = stop_reason.filter(|_| succeeded_targets == 0) {
            self.save_failed(&mut game, reason).await;
            return;
        }

        if succeeded_targets == 0
            && !target_failures.is_empty()
            && blocked_targets.len() + user_files.len() == target_failures.len()
        {
            // The agent already gave the reasons, so there is nothing for the AI to diagnose
            let mut summaries = Vec::new();
            let reasons = |is_kind: fn(&BuildRefusal) -> bool| {
                let refusals = user_files.iter().filter(|(_, refusal)| is_kind(refusal));
                let reasons: Vec<String> = refusals
                    .map(|(os, refusal)| format!("{}: {}", os.display_name(), refusal.reason()))
                    .collect();
                Some(reasons.join(" | ")).filter(|text| !text.is_empty())
            };
            if let Some(reasons) = reasons(|refusal| matches!(refusal, BuildRefusal::WrongDump(_))) {
                summaries.push(format!(
                    "The uploaded dump is not the one that the project needs. {} — Upload the version that it asks for, or select another project.",
                    reasons
                ));
            }
            if let Some(reasons) =
                reasons(|refusal| matches!(refusal, BuildRefusal::MissingSystemData(_)))
            {
                summaries.push(format!(
                    "The game cannot start without data of the console. {} — Check the firmware and the keys in Settings → Consoles & Target OS, then build again.",
                    reasons
                ));
            }
            if !blocked_targets.is_empty() {
                summaries.push(format_blocked_candidates_summary(
                    &discarded_attempts,
                    &game.candidates,
                    &blocked_targets,
                    hit_limit,
                ));
            }
            let summary = summaries.join(" ");
            full_log
                .write("error", &format!("[Scheduler] {}", summary))
                .await;
            game.log("error", format!("[Scheduler] {}", summary));
            self.save_failed(&mut game, summary).await;
            return;
        }

        if succeeded_targets == 0
            && !target_failures.is_empty()
            && target_failures.iter().all(|failure| is_out_of_memory_stall(failure))
        {
            // It says the cause and the setting to change, which the AI could leave out
            self.save_failed(&mut game, target_failures.join(" | ")).await;
            return;
        }

        if succeeded_targets == 0 {
            let combined_err = if target_failures.is_empty() {
                if skipped_targets > 0 {
                    "None of the requested platforms have a compatible upstream repository."
                        .to_string()
                } else {
                    "The build finished without producing any artifacts.".to_string()
                }
            } else {
                target_failures.join(" | ")
            };
            self.mark_job_failed(&mut game, combined_err).await;
            return;
        }

        let is_full_job = total_targets >= settings.target_os.enabled_targets().len();
        job.finished_all.store(is_full_job && target_failures.is_empty(), Ordering::SeqCst);

        // Platforms that were not built now can still have a build of an older commit
        if let Ok(builds) = self.artifact_repo.list_by_game(&game.id).await {
            game.builds = builds;
        }
        game.settle_status(&settings.target_os);
        if game.status == GameStatus::Ready {
            game.update_summary = None;
        }
        game.error_diagnosis = if target_failures.is_empty() {
            None
        } else {
            Some(format!(
                "Partial build completed ({}/{} platforms ready). Failures: {}",
                succeeded_targets,
                total_targets,
                target_failures.join(" · ")
            ))
        };

        self.save_build_state(&mut game).await;
        app_logger::info(
            "RecompScheduler::execute_build_job",
            &format!("build completed cleanly for game={}", game.id),
        );
    }

    /// Searches only for `platforms`, which have no project. Returns false if the job ends here,
    /// because none of its platforms (`targets`) has a project.
    async fn search_for_platforms(
        &self,
        game: &mut JobGame,
        platforms: Vec<TargetOs>,
        targets: &[TargetOs],
        requested_by: Option<String>,
    ) -> bool {
        let names = platform_names(&platforms);
        let result = self
            .discovery_service
            .run_discovery_for_platforms(&game.id, platforms, requested_by)
            .await;
        let error = match result {
            Ok(outcome) => {
                game.reload(outcome.game);
                None
            }
            Err(err) => Some(err),
        };
        if targets.iter().any(|os| game.repo_for_target(*os).is_some()) {
            if error.is_some() {
                let note = format!(
                    "[Scheduler] The search for {} failed. The next build tries again, and this one goes on with the other platforms.",
                    names
                );
                game.log("warn", note);
            }
            return true;
        }
        match error {
            Some(err) => self.mark_job_failed(game, err).await,
            None => {
                game.settle_status(&self.enabled_platforms().await);
                self.save_build_state(game).await;
            }
        }
        false
    }

    /// Moves a package to its final name, and writes down that it waits for its upload.
    async fn keep_package(&self, file: &Path, build: &BuildArtifact, game: &Game) -> Result<(), RepoError> {
        let named = self.cloud_packages.folder_of(&build.id).join(&build.file_name);
        std::fs::rename(file, &named)
            .map_err(|err| RepoError::Database(format!("could not keep the package {named:?}: {err}")))?;
        let uri_prefix = StorageScope::of(game).uri_prefix().unwrap_or_default();
        self.cloud_packages.add(build, uri_prefix).await
    }

    /// Stores the platforms that a running job still has to build, for a restart.
    async fn persist_targets_left(&self, game_id: &str, all: &[TargetOs], built: TargetOs) {
        let Some(job) = self.running_job(game_id) else {
            return;
        };
        let mut left = job.request.targets.clone().unwrap_or_else(|| all.to_vec());
        left.retain(|os| *os != built);
        if let Some(job) = self.running.lock().unwrap().get_mut(game_id) {
            job.request.targets = Some(left.clone());
        }
        self.persist_job(&QueuedJob { targets: Some(left), ..job.request }).await;
        if let Err(err) = self.game_repo.mark_job_started(game_id).await {
            app_logger::warn("RecompScheduler::persist_targets_left", &format!("game={game_id}: {err}"));
        }
    }

    /// Deletes the builds that the retention does not keep, with their files and logs.
    pub(super) async fn prune_builds(&self, game_id: &str, settings: &AppSettings) {
        if let Ok(pruned) = self.artifact_repo.enforce_retention(game_id, &settings.retention).await {
            self.delete_pruned_files(game_id, &pruned, &settings.cloud).await;
            self.delete_old_full_logs(game_id).await;
        }
    }

    fn mark_target_built(&self, game_id: &str, target_os: TargetOs) {
        let mut running = self.running.lock().unwrap();
        let targets = running.get_mut(game_id).and_then(|j| j.request.targets.as_mut());
        if let Some(targets) = targets {
            targets.retain(|os| *os != target_os);
        }
    }

    /// Deletes the files of pruned builds, except those a remaining build still uses: older
    /// versions gave every build of the same commit the same path.
    async fn delete_pruned_files(
        &self,
        game_id: &str,
        pruned: &[BuildArtifact],
        cloud: &CloudConfig,
    ) {
        if pruned.is_empty() {
            return;
        }
        let remaining = match self.artifact_repo.list_by_game(game_id).await {
            Ok(list) => list,
            Err(err) => {
                // Leaving a file behind is better than deleting one that is still in use.
                app_logger::warn(
                    "RecompScheduler::delete_pruned_files",
                    &format!("keeping pruned files of {}: {}", game_id, err),
                );
                return;
            }
        };
        for old in pruned {
            if !remaining.iter().any(|kept| kept.file_path == old.file_path) {
                delete_artifact_file(&self.cloud_deletions, &old.file_path, TrashUse::Keep, cloud).await;
            }
        }
    }

    async fn mark_job_failed(&self, game: &mut JobGame, err_msg: String) {
        app_logger::error(
            "RecompScheduler::mark_job_failed",
            &format!("game={} failed: {}", game.id, err_msg),
        );
        game.log("error", format!("[Build] Error: {}", err_msg));
        let requested_by = self
            .running_job(&game.id)
            .and_then(|job| job.request.requested_by_user_id);
        let settings = self.settings_repo.get_settings().await.unwrap_or_default();
        let diagnosis_message = match AiRuntimeConfig::resolve_for_job(
            &settings,
            &self.config,
            self.user_ai_repo.as_ref(),
            requested_by.as_deref(),
        )
        .await
        {
            Ok(ai_cfg) => {
                let diagnosis = self
                    .ai_provider
                    .diagnose_error_with_config(game, &game.logs, &ai_cfg)
                    .await;
                game.add_logs(diagnosis.logs);
                diagnosis.message
            }
            Err(_) => {
                if game.has_build {
                    format!(
                        "The build stopped with: {}. The previous portable build is still intact and ready to download.",
                        err_msg
                    )
                } else {
                    format!(
                        "The build could not be completed: {}. Check the logs and your AI agent configuration.",
                        err_msg
                    )
                }
            }
        };
        self.save_failed(game, diagnosis_message).await;
    }

    /// Fails a job that could not copy its ROM, or that had to stop doing it.
    async fn fail_rom_copy(
        &self,
        game: &mut JobGame,
        job: &RunningJob,
        file: &UnfinishedFile,
        err: String,
    ) {
        match job.stop_reason().filter(|_| file.is_stopped()) {
            Some(reason) => {
                game.log("error", format!("[Scheduler] {}", reason));
                self.save_failed(game, reason).await;
            }
            None => self.mark_job_failed(game, err).await,
        }
    }

    /// Needs the platforms of the running job, so call it before `close_job`.
    async fn save_failed(&self, game: &mut JobGame, diagnosis: String) {
        let targets = self.running_job(&game.id).and_then(|job| job.request.targets);
        let enabled = self.enabled_platforms().await;
        show_as_failed(game, targets.as_deref(), diagnosis, &enabled);

        self.save_build_state(game).await;
    }

    /// Replaces a refused project and saves it at once: the other platforms can take hours, and a job
    /// that is cancelled meanwhile saves nothing more. Returns the next candidate, if there is one.
    async fn save_refusal(
        &self,
        game: &mut JobGame,
        blocked: &BlockedTarget,
        platforms: &[TargetOs],
        can_switch: bool,
    ) -> Option<ProjectCandidate> {
        let next = replace_refused_project(game, blocked, platforms, can_switch);
        game.mark_project_dirty();
        self.save_build_state(game).await;
        next
    }

    /// Saves a status change right away. A busy database is retried, because a lost change would
    /// leave the game "recompiling" and drop its last logs.
    pub(super) async fn save_build_state(&self, game: &mut JobGame) {
        const MAX_ATTEMPTS: u32 = 30;
        let enabled = self.enabled_platforms().await;
        let mut attempt = 1;
        loop {
            let enabled = enabled.clone();
            // In its own task, so that it ends even if the job is cancelled, which waits for it
            let job = self.running_job(&game.id);
            let work = job.as_ref().map(|job| job.hold());
            let (game_repo, to_save) = (Arc::clone(&self.game_repo), game.clone());
            let save_task = tokio::spawn(async move {
                let _work = work;
                let _saving = match &job {
                    Some(job) => match job.start_saving().await {
                        Some(saving) => Some(saving),
                        None => return Ok(None), // cancelled: the status is not of this job any more
                    },
                    None => None,
                };
                game_repo
                    .update(&to_save.id, &mut |stored| {
                        to_save.apply_to(stored);
                        show_ended_uploads(stored, &enabled);
                        true
                    })
                    .await
            });
            let result = save_task
                .await
                .unwrap_or_else(|e| Err(RepoError::Database(e.to_string())));
            match result {
                Ok(None) => return, // deleted or cancelled during the job
                Ok(Some(saved)) => {
                    let _ = self
                        .sse_tx
                        .send(SseEvent::GameUpdated(Box::new(saved.clone())));
                    game.saved(saved);
                    return;
                }
                Err(RepoError::Busy(err)) if attempt < MAX_ATTEMPTS => {
                    app_logger::warn(
                        "RecompScheduler::save_build_state",
                        &format!("game={} not saved yet, will retry: {}", game.id, err),
                    );
                    attempt += 1;
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                Err(err) => {
                    app_logger::error(
                        "RecompScheduler::save_build_state",
                        &format!("could not save game={}: {}", game.id, err),
                    );
                    return;
                }
            }
        }
    }

    async fn periodic_cpu_refresh_loop(self: Arc<Self>) {
        loop {
            tokio::time::sleep(CPU_REFRESH_INTERVAL).await;
            if let Err(err) = self.reconcile_cpu_cores().await {
                app_logger::warn(
                    "RecompScheduler::periodic_cpu_refresh_loop",
                    &format!("CPU core refresh failed: {}", err),
                );
            }
        }
    }

    async fn periodic_check_loop(self: Arc<Self>) {
        // Periodic background check respecting the configured CheckFrequency
        loop {
            tokio::time::sleep(Duration::from_secs(3600)).await;
            let settings = self.settings_repo.get_settings().await.unwrap_or_default();
            let Some(interval_days) = CheckFrequency::from_value(&settings.check_frequency)
                .and_then(|f| f.interval_days())
            else {
                continue;
            };
            let (quiet_active, _) =
                is_in_blackout_now(settings.quiet_enabled, &settings.quiet_rules);
            if quiet_active {
                continue;
            }

            self.run_periodic_check(interval_days).await;
        }
    }

    /// Looks for project updates in the games whose last check is older than `interval_days`, and
    /// for a project in the ones that still have none, also if their last search failed. Only in the
    /// active storage mode.
    pub async fn run_periodic_check(self: &Arc<Self>, interval_days: i64) {
        let Ok(games) = self.active_games.list(None, None, None, None).await else {
            return;
        };
        let cutoff = Utc::now() - chrono::Duration::days(interval_days);
        for listed in games {
            // Each discovery can take minutes, so the list and the storage mode may be out of date
            let entry = self.storage_gate.enter().await;
            let Ok(game) = self.active_games.require(&listed.id).await else {
                continue;
            };
            let _work = entry.start_work();
            drop(entry);
            let settings = self.settings_repo.get_settings().await.unwrap_or_default();
            let checked = match game.status {
                GameStatus::Ready | GameStatus::NoProjectFound => true,
                // A platform can be behind the others, for example because its last build failed
                GameStatus::UpdateAvailable => settings.auto_recompile,
                // Not the ones that failed while building a known project
                GameStatus::Failed => game.is_failed_without_project(),
                _ => false,
            };
            if !checked {
                continue;
            }
            if !game.is_check_due(cutoff) {
                continue;
            }

            let follow_up = if settings.auto_recompile {
                DiscoveryFollowUp::BuildIfUpdated
            } else {
                DiscoveryFollowUp::None
            };
            match self
                .discovery_service
                .run_discovery(&game.id, follow_up)
                .await
            {
                Ok(outcome) if outcome.build_requested => {
                    let enabled = &settings.target_os;
                    let targets = outcome.game.targets_to_update_automatically(enabled);
                    let is_partial = targets.len() < enabled.enabled_targets().len();
                    self.enqueue_after_discovery(
                        game.id,
                        false,
                        is_partial.then_some(targets),
                        None,
                    )
                    .await;
                }
                Ok(_) => {}
                Err(err) => {
                    app_logger::error(
                        "RecompScheduler::run_periodic_check",
                        &format!("discovery failed for {}: {}", game.id, err),
                    );
                }
            }
        }
    }
}

fn file_size(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |meta| meta.len())
}

/// Platforms that a job builds. Empty if none of the requested ones is enabled anymore.
pub(super) fn job_targets(enabled: &TargetOsFlags, requested: Option<&[TargetOs]>) -> Vec<TargetOs> {
    let mut targets = enabled.enabled_targets();
    if let Some(requested) = requested {
        targets.retain(|os| requested.contains(os));
    } else if targets.is_empty() {
        targets.push(TargetOs::Windows);
    }
    targets
}

/// Deletes a file or folder of a job unless it is kept, and holds the job until then.
struct RemoveOnDrop {
    path: Option<PathBuf>,
    /// Released after the deletion, because `drop` runs before the fields are dropped.
    _work: Option<OwnedRwLockReadGuard<()>>,
}

impl RemoveOnDrop {
    fn new(path: Option<PathBuf>, job: &RunningJob) -> Self {
        Self { path, _work: job.hold() }
    }

    fn keep(mut self) {
        self.path = None;
    }
}

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        if let Some(path) = &self.path {
            let _ = if path.is_dir() {
                std::fs::remove_dir_all(path)
            } else {
                std::fs::remove_file(path)
            };
        }
    }
}

struct PackageSource {
    game_id: String,
    game_title: String,
    title_id: String,
    version: String,
    commit_hash: String,
    target_os: TargetOs,
    staged_dir: Option<PathBuf>,
    allow_stub: bool,
}

/// Packages a build outside the async threads. This goes on if the job is cancelled, so `leftovers`
/// travels with the work and its result: whoever drops them last deletes them. Without a path, it
/// gets the one of the finished file.
async fn package_in_background(
    source: PackageSource,
    dest_dir: PathBuf,
    zip_password: Option<String>,
    leftovers: RemoveOnDrop,
    progress: FileProgress,
) -> Result<(PackagedArtifact, RemoveOnDrop), String> {
    tokio::task::spawn_blocking(move || {
        let mut leftovers = leftovers;
        let packaged = package_portable_zip(
            &source.game_id,
            &source.game_title,
            &source.title_id,
            &source.version,
            &source.commit_hash,
            source.target_os,
            source.staged_dir.as_deref(),
            &dest_dir,
            source.allow_stub,
            zip_password.as_deref(),
            &progress,
        )?;
        leftovers.path.get_or_insert_with(|| packaged.file_path.clone());
        Ok((packaged, leftovers))
    })
    .await
    .unwrap_or_else(|e| Err(format!("packaging task failed: {}", e)))
}

fn log_library_notes(game: &mut JobGame, packaged: &PackagedArtifact, target_os: TargetOs) {
    for (level, note) in &packaged.library_notes {
        game.log(level, format!("[Packager/{}] {}", target_os.short_label(), note));
    }
}

/// `kind` says where its file is, if it is not on the server.
fn show_built(game: &mut JobGame, build: &BuildArtifact, kind: &str) {
    game.os_ready.set_os(build.target_os, true);
    game.has_build = true;
    game.latest_build_size_bytes = build.size_bytes;
    game.latest_build_at = Some(build.created_at.clone());
    game.log(
        "ok",
        format!(
            "[Packager/{}] Created {} ({} bytes{}). SHA-256 {}.",
            build.target_os.short_label(),
            build.file_name,
            build.size_bytes,
            kind,
            &build.sha256[..12.min(build.sha256.len())]
        ),
    );
}

/// Records a finished package, or deletes it if it could not be recorded.
async fn register_artifact(
    artifact_repo: Arc<dyn ArtifactRepository>,
    cloud_deletions: &CloudDeletions,
    artifact: BuildArtifact,
    cloud: &CloudConfig,
) -> Result<(), RepoError> {
    let (repo, to_insert) = (Arc::clone(&artifact_repo), artifact.clone());
    // In its own task, so that a panic is one more failed insert
    let inserted = tokio::spawn(async move { repo.insert_and_mark_current(&to_insert).await })
        .await
        .unwrap_or_else(|e| Err(RepoError::Database(e.to_string())));
    let Err(err) = inserted else {
        cloud_deletions.keep(&artifact.file_path).await;
        return Ok(());
    };
    // No row points to the new file, so nothing else would ever remove it.
    match artifact_repo.find_by_id(&artifact.id).await {
        Ok(None) => {
            delete_artifact_file(cloud_deletions, &artifact.file_path, TrashUse::Skip, cloud).await
        }
        Ok(Some(_)) => {}
        Err(e) => app_logger::warn(
            "RecompScheduler::run_build_job",
            &format!("unregistered build left in {}: {}", artifact.file_path, e),
        ),
    }
    Err(err)
}

async fn delete_artifact_file(
    cloud_deletions: &CloudDeletions,
    file_path: &str,
    trash: TrashUse,
    cloud: &CloudConfig,
) {
    if is_cloud_uri(file_path) {
        cloud_deletions.delete(file_path, trash, cloud).await;
    } else {
        let _ = std::fs::remove_file(file_path);
    }
}

fn dedup_reasons(reasons: &[String]) -> String {
    let mut unique = Vec::new();
    for r in reasons {
        let trimmed = r.trim();
        if !trimmed.is_empty() && !unique.iter().any(|existing: &String| existing == trimmed) {
            unique.push(trimmed.to_string());
        }
    }
    if unique.is_empty() {
        "Build blocked in this server container.".to_string()
    } else {
        unique.join("; ")
    }
}

/// A project that was refused during a job.
struct DiscardedAttempt {
    name: String,
    url: String,
    releases_url: Option<String>,
    reasons: Vec<String>,
    is_wrong_project: bool,
}

impl DiscardedAttempt {
    fn new(game: &Game, blocked: &BlockedTarget) -> Self {
        let (name, url) = match &blocked.repo {
            Some(repo) => (repo.name.clone(), repo.url.clone()),
            None => ("current project".to_string(), String::new()),
        };
        let releases_url = game
            .candidates
            .iter()
            .find(|c| c.matches_url(&url))
            .and_then(|c| c.releases_url.clone())
            .or_else(|| ProjectCandidate::default_releases_url(&url));
        Self {
            name,
            url,
            releases_url,
            reasons: vec![blocked.reason.clone()],
            is_wrong_project: blocked.is_wrong_project,
        }
    }

    fn is_same_project(&self, other: &Self) -> bool {
        ProjectCandidate::normalize_url(&self.url) == ProjectCandidate::normalize_url(&other.url)
    }
}

/// `targets` are the platforms that were left without a project to try.
fn format_blocked_candidates_summary(
    discarded: &[DiscardedAttempt],
    candidates: &[ProjectCandidate],
    targets: &[TargetOs],
    hit_limit: bool,
) -> String {
    let mut parts = Vec::new();
    for attempt in discarded {
        let (name, url) = (&attempt.name, &attempt.url);
        let reason = dedup_reasons(&attempt.reasons);
        let link = attempt
            .releases_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(url.as_str());
        if link.is_empty() {
            parts.push(format!("{}: {}", name, reason));
        } else {
            parts.push(format!(
                "{} ({}): {} Releases/instructions: {}",
                name, url, reason, link
            ));
        }
    }
    for cand in candidates {
        let verdicts: Vec<_> = targets.iter().map(|os| cand.verdict_for(*os)).collect();
        if verdicts.iter().all(|v| !v.feasible)
            && !discarded.iter().any(|attempt| cand.matches_url(&attempt.url))
        {
            let reason = verdicts
                .iter()
                .find_map(|v| v.feasibility_reason.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Not buildable in this Debian Linux server container.");
            let link = cand
                .releases_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(cand.repo.url.as_str());
            parts.push(format!(
                "{} ({}, skipped): {} Releases/instructions: {}",
                cand.repo.name, cand.repo.url, reason, link
            ));
        }
    }
    let prefix = if hit_limit {
        format!(
            "Stopped after trying {} candidate(s) that could not be used (fallback limit of {} per platform reached).",
            discarded.len(),
            MAX_CANDIDATE_FALLBACKS
        )
    } else if discarded.len() > 1 {
        format!(
            "All {} viable candidate(s) were refused.",
            discarded.len()
        )
    } else if discarded.iter().any(|attempt| attempt.is_wrong_project) {
        "The project is for another game or console (no other viable candidates available).".to_string()
    } else {
        "Build blocked in this server container (no other viable candidates available).".to_string()
    };
    format!("{} {}", prefix, parts.join(" | "))
}

fn platform_names(targets: &[TargetOs]) -> String {
    let names: Vec<&str> = targets.iter().map(|os| os.display_name()).collect();
    names.join(", ")
}

fn show_as_queued(game: &mut Game, pos: u32, paused: bool, resume_time: Option<&str>) {
    // Kept for a cancellation, which has to show the game as failed again
    if !game.has_failure_to_keep() {
        game.error_diagnosis = None;
    }
    game.status = GameStatus::Queued;
    game.stalled_since = None;
    game.build_activity = None;
    game.progress = 0;
    game.queue_position = Some(pos);
    game.phase_index = 2;
    game.progress_label = Some(if paused {
        format!(
            "Paused during quiet hours (until {})",
            resume_time.unwrap_or("end")
        )
    } else {
        format!("Queued (#{})", pos)
    });
}

/// For the steps of a running job before it compiles, which can take minutes with a large ROM.
fn show_as_preparing(game: &mut Game, label: &str) {
    game.status = GameStatus::Preparing;
    game.progress = 0;
    game.progress_label = Some(label.to_string());
    game.queue_position = None;
    game.phase_index = 2;
}

/// A game with builds stays usable if the job was only for some platforms (`targets`).
fn show_as_failed(
    game: &mut Game,
    targets: Option<&[TargetOs]>,
    diagnosis: String,
    enabled: &TargetOsFlags,
) {
    if let Some(targets) = targets.filter(|_| game.has_build) {
        game.settle_status(enabled);
        game.error_diagnosis = Some(format!(
            "Could not build for {}. {}",
            platform_names(targets),
            diagnosis
        ));
        return;
    }
    game.status = GameStatus::Failed;
    game.stalled_since = None;
    game.build_activity = None;
    game.progress_label = Some("Build failed".to_string());
    game.queue_position = None;
    game.error_diagnosis = Some(diagnosis);
}

pub fn is_in_blackout_now(enabled: bool, rules: &[BlackoutWindow]) -> (bool, Option<String>) {
    let now = Local::now();
    let minutes = now.hour() * 60 + now.minute();
    is_in_blackout_at(now.weekday(), minutes, enabled, rules)
}

pub fn is_in_blackout_at(
    weekday: Weekday,
    minutes_since_midnight: u32,
    enabled: bool,
    rules: &[BlackoutWindow],
) -> (bool, Option<String>) {
    if !enabled || rules.is_empty() {
        return (false, None);
    }

    let prev_day = weekday.pred();

    for rule in rules {
        let (Some(start), Some(end)) = (parse_hhmm(&rule.start), parse_hhmm(&rule.end)) else {
            continue;
        };

        if start == end {
            continue;
        }

        if start < end {
            // Standard daytime range, e.g. 09:00 -> 23:00
            if rule_matches_weekday(&rule.days, weekday)
                && minutes_since_midnight >= start
                && minutes_since_midnight < end
            {
                return (true, Some(rule.end.clone()));
            }
        } else {
            // Overnight range, e.g. 22:00 -> 06:00
            let after_start_today =
                rule_matches_weekday(&rule.days, weekday) && minutes_since_midnight >= start;
            let before_end_from_yesterday =
                rule_matches_weekday(&rule.days, prev_day) && minutes_since_midnight < end;
            if after_start_today || before_end_from_yesterday {
                return (true, Some(rule.end.clone()));
            }
        }
    }

    (false, None)
}

fn parse_hhmm(raw: &str) -> Option<u32> {
    let mut parts = raw.trim().split(':');
    let h: u32 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || h > 23 || m > 59 {
        return None;
    }
    Some(h * 60 + m)
}

fn rule_matches_weekday(days: &[String], weekday: Weekday) -> bool {
    days.iter().any(|d| parse_day_code(d) == Some(weekday))
}

fn parse_day_code(code: &str) -> Option<Weekday> {
    match code.trim().to_uppercase().as_str() {
        "L" | "LU" | "LUN" | "MON" | "MO" => Some(Weekday::Mon),
        "M" | "MA" | "MAR" | "TUE" | "TU" => Some(Weekday::Tue),
        "X" | "MI" | "MIE" | "WED" | "WE" => Some(Weekday::Wed),
        "J" | "JU" | "JUE" | "THU" | "TH" => Some(Weekday::Thu),
        "V" | "VI" | "VIE" | "FRI" | "FR" => Some(Weekday::Fri),
        "S" | "SA" | "SAB" | "SAT" => Some(Weekday::Sat),
        "D" | "DO" | "DOM" | "SUN" | "SU" => Some(Weekday::Sun),
        _ => None,
    }
}
