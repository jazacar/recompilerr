use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::{broadcast, RwLock, Semaphore};
use tokio_util::sync::{CancellationToken, DropGuard};

use crate::api::client::system_host_resolver::SystemHostResolver;
use crate::api::client::trusted_proxies::TrustedProxies;
use crate::api::downloads::download_links::DownloadLinks;
use crate::api::handlers::upload_handler::reap_uploads;
use crate::api::login::login_throttle::LoginThrottle;
use crate::config::ServerConfig;
use crate::data::local::database::init_database;
use crate::data::model::cloud_oauth_mode::CloudOAuthMode;
use crate::data::model::cloud_provider_id::CloudProviderId;
use crate::data::model::sse_event::SseEvent;
use crate::data::model::upload_session::UploadSession;

const UPLOAD_REAPER_INTERVAL: Duration = Duration::from_secs(5 * 60);
use crate::data::repo::api_token_repository::ApiTokenRepository;
use crate::data::repo::api_token_repository_impl::ApiTokenRepositoryImpl;
use crate::data::repo::artifact_repository::ArtifactRepository;
use crate::data::repo::artifact_repository_impl::ArtifactRepositoryImpl;
use crate::data::repo::cloud_deletion_repository::CloudDeletionRepository;
use crate::data::repo::cloud_deletion_repository_impl::CloudDeletionRepositoryImpl;
use crate::data::repo::cloud_import_repository::CloudImportRepository;
use crate::data::repo::cloud_import_repository_impl::CloudImportRepositoryImpl;
use crate::data::repo::cloud_package_repository::CloudPackageRepository;
use crate::data::repo::cloud_package_repository_impl::CloudPackageRepositoryImpl;
use crate::data::repo::disk_usage_repository::DiskUsageRepository;
use crate::data::repo::disk_usage_repository_impl::DiskUsageRepositoryImpl;
use crate::data::repo::game_repository::GameRepository;
use crate::data::repo::game_repository_impl::GameRepositoryImpl;
use crate::data::repo::in_memory_api_token_repository::InMemoryApiTokenRepository;
use crate::data::repo::in_memory_cloud_deletion_repository::InMemoryCloudDeletionRepository;
use crate::data::repo::in_memory_cloud_import_repository::InMemoryCloudImportRepository;
use crate::data::repo::in_memory_cloud_package_repository::InMemoryCloudPackageRepository;
use crate::data::repo::in_memory_disk_usage_repository::InMemoryDiskUsageRepository;
use crate::data::repo::in_memory_user_ai_settings_repository::InMemoryUserAiSettingsRepository;
use crate::data::repo::settings_repository::SettingsRepository;
use crate::data::repo::settings_repository_impl::SettingsRepositoryImpl;
use crate::data::repo::upstream_metadata_repository::UpstreamMetadataRepository;
use crate::data::repo::upstream_metadata_repository_impl::{
    InMemoryUpstreamMetadataRepository, UpstreamMetadataRepositoryImpl,
};
use crate::data::repo::user_ai_settings_repository::UserAiSettingsRepository;
use crate::data::repo::user_ai_settings_repository_impl::UserAiSettingsRepositoryImpl;
use crate::data::repo::user_repository::UserRepository;
use crate::data::repo::user_repository_impl::UserRepositoryImpl;
use crate::engine::ai::ai_provider::AiProvider;
use crate::engine::ai::ai_provider_registry::AiProviderRegistry;
use crate::engine::ai::discovery_service::DiscoveryService;
use crate::engine::ai::opencode_provider::OpenCodeProvider;
use crate::engine::ai::upstream_enrichment::UpstreamEnrichmentService;
use crate::engine::builder::build_runner::{create_build_runner, BuildRunner};
use crate::engine::cloud::cloud_storage_registry::CloudStorageRegistry;
use crate::engine::console::console_registry::ConsoleRegistry;
use crate::engine::cover::cover_fetcher::CoverFetcher;
use crate::engine::scheduler::recomp_scheduler::RecompScheduler;
use crate::engine::space::disk_meter::DiskMeter;
use crate::engine::space::space_manager::SpaceManager;
use crate::engine::space::system_disk_meter::SystemDiskMeter;
use crate::engine::space::unknown_disks::UnknownDisks;
use crate::engine::storage::active_games::ActiveGames;
use crate::engine::storage::cloud_deletions::CloudDeletions;
use crate::engine::storage::cloud_builds::CloudBuilds;
use crate::engine::storage::cloud_exports::CloudExports;
use crate::engine::storage::cloud_imports::CloudImports;
use crate::engine::storage::cloud_packages::CloudPackages;
use crate::engine::storage::storage_gate::StorageGate;
use crate::engine::storage::storage_switch::StorageSwitch;
use crate::seed::maybe_seed_demo_data;
use crate::util::app_logger;
use crate::util::cpu_count::CpuCountProvider;
use crate::util::password_worker::PasswordWorker;
use crate::util::system_clock::SystemClock;
use crate::util::system_cpu_count::SystemCpuCount;

#[derive(Debug, Clone)]
pub struct PendingCloudOAuthState {
    pub provider_id: CloudProviderId,
    pub mode: CloudOAuthMode,
    pub created_at: Instant,
}

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<ServerConfig>,
    pub user_repo: Arc<dyn UserRepository>,
    pub user_ai_repo: Arc<dyn UserAiSettingsRepository>,
    pub api_token_repo: Arc<dyn ApiTokenRepository>,
    /// Every game, also those of the inactive storage modes. See `active_games`.
    pub game_repo: Arc<dyn GameRepository>,
    pub active_games: Arc<ActiveGames>,
    pub artifact_repo: Arc<dyn ArtifactRepository>,
    pub settings_repo: Arc<dyn SettingsRepository>,
    pub console_registry: Arc<ConsoleRegistry>,
    pub cloud_registry: Arc<CloudStorageRegistry>,
    pub cloud_deletions: Arc<CloudDeletions>,
    pub cloud_imports: Arc<CloudImports>,
    pub cloud_packages: Arc<CloudPackages>,
    pub cloud_exports: Arc<CloudExports>,
    pub ai_provider: Arc<dyn AiProvider>,
    pub ai_registry: Arc<AiProviderRegistry>,
    pub discovery_service: Arc<DiscoveryService>,
    pub cover_fetcher: Arc<CoverFetcher>,
    pub build_runner: Arc<dyn BuildRunner>,
    pub scheduler: Arc<RecompScheduler>,
    pub space: Arc<SpaceManager>,
    pub upload_sessions: Arc<RwLock<HashMap<String, UploadSession>>>,
    pub cloud_oauth_states: Arc<RwLock<HashMap<String, PendingCloudOAuthState>>>,
    pub storage_gate: Arc<StorageGate>,
    pub storage_switch: Arc<StorageSwitch>,
    pub sse_tx: broadcast::Sender<SseEvent>,
    /// Held while a login saves `last_login_at`, so that these writes use one connection at most.
    pub last_login_slot: Arc<Semaphore>,
    pub login_throttle: Arc<LoginThrottle>,
    pub trusted_proxies: Arc<TrustedProxies>,
    pub download_links: Arc<DownloadLinks>,
    pub password_worker: PasswordWorker,
    /// Stops the upload reaper when the last `AppState` that holds it drops.
    upload_reaper_guard: Option<Arc<DropGuard>>,
    /// The same for the failed deletions of the cloud
    cloud_deletions_guard: Option<Arc<DropGuard>>,
}

impl AppState {
    pub async fn from_config(config: ServerConfig) -> Result<Self, String> {
        Self::from_config_with_cpu_count(config, Arc::new(SystemCpuCount)).await
    }

    pub async fn from_config_with_cpu_count(
        config: ServerConfig,
        cpu_count: Arc<dyn CpuCountProvider>,
    ) -> Result<Self, String> {
        let pool = init_database(&config.db_path()).await?;

        let user_repo: Arc<dyn UserRepository> = Arc::new(UserRepositoryImpl::new(pool.clone()));
        let user_ai_repo: Arc<dyn UserAiSettingsRepository> =
            Arc::new(UserAiSettingsRepositoryImpl::new(pool.clone()));
        let api_token_repo: Arc<dyn ApiTokenRepository> =
            Arc::new(ApiTokenRepositoryImpl::new(pool.clone()));
        let game_repo: Arc<dyn GameRepository> = Arc::new(GameRepositoryImpl::new(pool.clone()));
        let artifact_repo: Arc<dyn ArtifactRepository> =
            Arc::new(ArtifactRepositoryImpl::new(pool.clone()));
        let settings_repo: Arc<dyn SettingsRepository> =
            Arc::new(SettingsRepositoryImpl::with_defaults(
                pool.clone(),
                config.opencode_model.clone(),
                config.opencode_fallback_model.clone(),
            ));
        let upstream_repo: Arc<dyn UpstreamMetadataRepository> =
            Arc::new(UpstreamMetadataRepositoryImpl::new(pool.clone()));

        let console_registry = Arc::new(ConsoleRegistry::new_default());
        let broker_url = config.gdrive_oauth_broker_url.clone();
        let cloud_registry = CloudStorageRegistry::new_default_with_broker(broker_url)
            .with_webdav_preview(config.webdav_preview);
        let cloud_registry = Arc::new(cloud_registry);
        let ai_provider: Arc<dyn AiProvider> = Arc::new(OpenCodeProvider::with_config(
            config.opencode_home_dir(),
            config.opencode_model.clone(),
            config.simulate_pipeline,
        ));
        let build_runner = create_build_runner(
            &config.build_runner,
            &config.data_dir,
            config.worker_dir.as_deref(),
        );

        let usage_repo = Arc::new(DiskUsageRepositoryImpl::new(pool.clone()));
        let disk_meter = disk_meter_for(&config);
        let mut state = Self::from_parts_with_disks(
            Arc::new(config),
            user_repo,
            user_ai_repo,
            api_token_repo,
            game_repo,
            artifact_repo,
            settings_repo,
            upstream_repo,
            console_registry,
            cloud_registry,
            ai_provider,
            build_runner,
            cpu_count,
            usage_repo,
            Arc::new(CloudDeletionRepositoryImpl::new(pool.clone())),
            Arc::new(CloudImportRepositoryImpl::new(pool.clone())),
            Arc::new(CloudPackageRepositoryImpl::new(pool.clone())),
            disk_meter,
        );

        if let Ok(settings) = state.settings_repo.get_settings().await {
            if !settings.api_auth_required && !state.config.force_auth {
                crate::util::app_logger::warn(
                    "AppState::from_config",
                    "UNAUTHENTICATED API/MCP ACCESS IS ENABLED (api_auth_required=false). Anyone who can reach this server can execute admin actions.",
                );
            }
        }

        // All of this runs before anything can start a job or an upload. Old containers go first,
        // because they write to the folders that are cleaned next and that resumed builds use.
        state.build_runner.remove_leftovers().await;
        // Then the files, so that no interrupted job is in the queue while its folder is cleaned.
        state.scheduler.clean_leftovers().await;
        // Before the deletions start, which delete the files of the ones without a game
        if let Err(err) = state.cloud_imports.recover().await {
            app_logger::warn("AppState::from_config", &format!("interrupted imports: {err}"));
        }
        // Before the seed, whose sample games show working statuses without a real job
        state.scheduler.recover_interrupted_jobs().await?;

        if state.config.demo_seed {
            maybe_seed_demo_data(&state).await?;
        }

        // Clamp persisted cpu_assigned if available cores decreased while the server was stopped.
        if let Err(err) = state.scheduler.reconcile_cpu_cores().await {
            app_logger::warn(
                "AppState::from_config",
                &format!("initial CPU core reconciliation failed: {}", err),
            );
        }

        state.scheduler.start_background_loops();
        state.cover_fetcher.spawn_backfill_missing_covers();
        state.spawn_upload_reaper();
        state.cloud_deletions_guard = Some(Arc::new(state.cloud_deletions.start().await));
        Ok(state)
    }

    /// Periodically settles uploads with an unconfirmed commit, and sweeps expired completed cache
    /// entries, abandoned upload sessions, and unreferenced temporary files in `uploads_dir`. Stops
    /// when this `AppState` and all the clones made from it afterwards drop, once the pass it may be
    /// running ends.
    fn spawn_upload_reaper(&mut self) {
        // Cloned before the guard is set: a task that held its own guard would never stop.
        let state = self.clone();
        let stop = CancellationToken::new();
        self.upload_reaper_guard = Some(Arc::new(stop.clone().drop_guard()));
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(UPLOAD_REAPER_INTERVAL);
            // Skip the immediate first tick because `clean_leftovers` just ran on startup.
            interval.tick().await;
            loop {
                tokio::select! {
                    biased;
                    _ = stop.cancelled() => break,
                    _ = interval.tick() => {}
                }
                reap_uploads(&state, Instant::now()).await;
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub fn from_parts(
        config: Arc<ServerConfig>,
        user_repo: Arc<dyn UserRepository>,
        game_repo: Arc<dyn GameRepository>,
        artifact_repo: Arc<dyn ArtifactRepository>,
        settings_repo: Arc<dyn SettingsRepository>,
        console_registry: Arc<ConsoleRegistry>,
        ai_provider: Arc<dyn AiProvider>,
        build_runner: Arc<dyn BuildRunner>,
    ) -> Self {
        Self::from_parts_with_cloud(
            config,
            user_repo,
            game_repo,
            artifact_repo,
            settings_repo,
            console_registry,
            Arc::new(CloudStorageRegistry::new_default()),
            ai_provider,
            build_runner,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn from_parts_with_cloud(
        config: Arc<ServerConfig>,
        user_repo: Arc<dyn UserRepository>,
        game_repo: Arc<dyn GameRepository>,
        artifact_repo: Arc<dyn ArtifactRepository>,
        settings_repo: Arc<dyn SettingsRepository>,
        console_registry: Arc<ConsoleRegistry>,
        cloud_registry: Arc<CloudStorageRegistry>,
        ai_provider: Arc<dyn AiProvider>,
        build_runner: Arc<dyn BuildRunner>,
    ) -> Self {
        Self::from_parts_with_cpu_count(
            config,
            user_repo,
            game_repo,
            artifact_repo,
            settings_repo,
            console_registry,
            cloud_registry,
            ai_provider,
            build_runner,
            Arc::new(SystemCpuCount),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn from_parts_with_cpu_count(
        config: Arc<ServerConfig>,
        user_repo: Arc<dyn UserRepository>,
        game_repo: Arc<dyn GameRepository>,
        artifact_repo: Arc<dyn ArtifactRepository>,
        settings_repo: Arc<dyn SettingsRepository>,
        console_registry: Arc<ConsoleRegistry>,
        cloud_registry: Arc<CloudStorageRegistry>,
        ai_provider: Arc<dyn AiProvider>,
        build_runner: Arc<dyn BuildRunner>,
        cpu_count: Arc<dyn CpuCountProvider>,
    ) -> Self {
        Self::from_parts_full_with_cpu_count(
            config,
            user_repo,
            Arc::new(InMemoryUserAiSettingsRepository::new()),
            Arc::new(InMemoryApiTokenRepository::new()),
            game_repo,
            artifact_repo,
            settings_repo,
            Arc::new(InMemoryUpstreamMetadataRepository::default()),
            console_registry,
            cloud_registry,
            ai_provider,
            build_runner,
            cpu_count,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn from_parts_full(
        config: Arc<ServerConfig>,
        user_repo: Arc<dyn UserRepository>,
        user_ai_repo: Arc<dyn UserAiSettingsRepository>,
        api_token_repo: Arc<dyn ApiTokenRepository>,
        game_repo: Arc<dyn GameRepository>,
        artifact_repo: Arc<dyn ArtifactRepository>,
        settings_repo: Arc<dyn SettingsRepository>,
        upstream_repo: Arc<dyn UpstreamMetadataRepository>,
        console_registry: Arc<ConsoleRegistry>,
        cloud_registry: Arc<CloudStorageRegistry>,
        ai_provider: Arc<dyn AiProvider>,
        build_runner: Arc<dyn BuildRunner>,
    ) -> Self {
        Self::from_parts_full_with_cpu_count(
            config,
            user_repo,
            user_ai_repo,
            api_token_repo,
            game_repo,
            artifact_repo,
            settings_repo,
            upstream_repo,
            console_registry,
            cloud_registry,
            ai_provider,
            build_runner,
            Arc::new(SystemCpuCount),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn from_parts_full_with_cpu_count(
        config: Arc<ServerConfig>,
        user_repo: Arc<dyn UserRepository>,
        user_ai_repo: Arc<dyn UserAiSettingsRepository>,
        api_token_repo: Arc<dyn ApiTokenRepository>,
        game_repo: Arc<dyn GameRepository>,
        artifact_repo: Arc<dyn ArtifactRepository>,
        settings_repo: Arc<dyn SettingsRepository>,
        upstream_repo: Arc<dyn UpstreamMetadataRepository>,
        console_registry: Arc<ConsoleRegistry>,
        cloud_registry: Arc<CloudStorageRegistry>,
        ai_provider: Arc<dyn AiProvider>,
        build_runner: Arc<dyn BuildRunner>,
        cpu_count: Arc<dyn CpuCountProvider>,
    ) -> Self {
        let disk_meter = disk_meter_for(&config);
        Self::from_parts_with_disks(
            config,
            user_repo,
            user_ai_repo,
            api_token_repo,
            game_repo,
            artifact_repo,
            settings_repo,
            upstream_repo,
            console_registry,
            cloud_registry,
            ai_provider,
            build_runner,
            cpu_count,
            Arc::new(InMemoryDiskUsageRepository::default()),
            Arc::new(InMemoryCloudDeletionRepository::default()),
            Arc::new(InMemoryCloudImportRepository::default()),
            Arc::new(InMemoryCloudPackageRepository::default()),
            disk_meter,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn from_parts_with_disks(
        config: Arc<ServerConfig>,
        user_repo: Arc<dyn UserRepository>,
        user_ai_repo: Arc<dyn UserAiSettingsRepository>,
        api_token_repo: Arc<dyn ApiTokenRepository>,
        game_repo: Arc<dyn GameRepository>,
        artifact_repo: Arc<dyn ArtifactRepository>,
        settings_repo: Arc<dyn SettingsRepository>,
        upstream_repo: Arc<dyn UpstreamMetadataRepository>,
        console_registry: Arc<ConsoleRegistry>,
        cloud_registry: Arc<CloudStorageRegistry>,
        ai_provider: Arc<dyn AiProvider>,
        build_runner: Arc<dyn BuildRunner>,
        cpu_count: Arc<dyn CpuCountProvider>,
        disk_usage_repo: Arc<dyn DiskUsageRepository>,
        cloud_deletion_repo: Arc<dyn CloudDeletionRepository>,
        cloud_import_repo: Arc<dyn CloudImportRepository>,
        cloud_package_repo: Arc<dyn CloudPackageRepository>,
        disk_meter: Arc<dyn DiskMeter>,
    ) -> Self {
        let (sse_tx, _) = broadcast::channel(256);
        let ai_registry = Arc::new(AiProviderRegistry::new(
            config.opencode_home_dir(),
            config.opencode_model.clone(),
            config.simulate_pipeline,
        ));
        let storage_gate = Arc::new(StorageGate::default());
        let active_games = Arc::new(ActiveGames::new(
            Arc::clone(&game_repo),
            Arc::clone(&settings_repo),
        ));

        let enrichment = Arc::new(UpstreamEnrichmentService::new(upstream_repo, config.online_lookups));
        let discovery_service = Arc::new(DiscoveryService::new(
            Arc::clone(&config),
            Arc::clone(&game_repo),
            Arc::clone(&settings_repo),
            Arc::clone(&user_ai_repo),
            Arc::clone(&ai_provider),
            enrichment,
            sse_tx.clone(),
        ));

        let cover_fetcher = Arc::new(CoverFetcher::new(
            Arc::clone(&config),
            Arc::clone(&game_repo),
            Arc::clone(&active_games),
            Arc::clone(&storage_gate),
            sse_tx.clone(),
        ));

        let space = Arc::new(SpaceManager::new(
            Arc::clone(&config),
            Arc::clone(&game_repo),
            disk_usage_repo,
            Arc::clone(&build_runner),
            Arc::default(),
            disk_meter,
        ));
        let cloud_deletions = Arc::new(CloudDeletions::new(
            cloud_deletion_repo,
            Arc::clone(&game_repo),
            Arc::clone(&artifact_repo),
            Arc::clone(&settings_repo),
            Arc::clone(&cloud_registry),
        ));
        let cloud_imports = Arc::new(CloudImports::new(
            cloud_import_repo,
            Arc::clone(&game_repo),
            Arc::clone(&cloud_deletions),
        ));
        let cloud_packages = Arc::new(CloudPackages::new(
            cloud_package_repo,
            Arc::clone(&artifact_repo),
            CloudBuilds::new(
                Arc::clone(&cloud_registry),
                Arc::clone(&cloud_deletions),
                Arc::clone(&settings_repo),
            ),
            Arc::clone(&cloud_deletions),
            Arc::clone(&space),
            config.uploads_dir(),
        ));
        let scheduler = Arc::new(RecompScheduler::new_with_cpu_count(
            Arc::clone(&config),
            Arc::clone(&game_repo),
            Arc::clone(&artifact_repo),
            Arc::clone(&settings_repo),
            Arc::clone(&user_ai_repo),
            Arc::clone(&active_games),
            Arc::clone(&storage_gate),
            Arc::clone(&cloud_registry),
            Arc::clone(&cloud_deletions),
            Arc::clone(&cloud_packages),
            Arc::clone(&ai_provider),
            Arc::clone(&discovery_service),
            Arc::clone(&build_runner),
            Arc::clone(&space),
            cpu_count,
            sse_tx.clone(),
        ));

        let upload_sessions = Arc::new(RwLock::new(HashMap::new()));
        let storage_switch = Arc::new(StorageSwitch::new(
            Arc::clone(&storage_gate),
            Arc::clone(&settings_repo),
            Arc::clone(&game_repo),
            Arc::clone(&scheduler),
            Arc::clone(&cover_fetcher),
            Arc::clone(&upload_sessions),
        ));

        let login_throttle =
            Arc::new(LoginThrottle::new(config.login_limits.clone(), Arc::new(SystemClock)));
        let trusted_proxies = Arc::new(TrustedProxies::new(
            config.trusted_proxies.clone(),
            Arc::new(SystemHostResolver),
            Arc::new(SystemClock),
        ));

        Self {
            config,
            user_repo,
            user_ai_repo,
            api_token_repo,
            game_repo,
            active_games,
            artifact_repo,
            settings_repo,
            console_registry,
            cloud_registry,
            cloud_deletions,
            cloud_imports,
            cloud_packages,
            cloud_exports: Arc::default(),
            ai_provider,
            ai_registry,
            discovery_service,
            cover_fetcher,
            build_runner,
            scheduler,
            space,
            upload_sessions,
            cloud_oauth_states: Arc::new(RwLock::new(HashMap::new())),
            storage_gate,
            storage_switch,
            sse_tx,
            last_login_slot: Arc::new(Semaphore::new(1)),
            login_throttle,
            trusted_proxies,
            download_links: Arc::new(DownloadLinks::new(Arc::new(SystemClock))),
            password_worker: PasswordWorker::new(),
            upload_reaper_guard: None,
            cloud_deletions_guard: None,
        }
    }
}

fn disk_meter_for(config: &ServerConfig) -> Arc<dyn DiskMeter> {
    if config.measures_disks { Arc::new(SystemDiskMeter) } else { Arc::new(UnknownDisks) }
}
