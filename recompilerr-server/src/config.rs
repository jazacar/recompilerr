use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::engine::builder::build_log_store::BuildLogStore;
use crate::util::crypto::load_or_create_jwt_secret;

/// Set from the release tag at image build time; local builds report the `Cargo.toml` placeholder.
pub const APP_VERSION: &str = match option_env!("APP_VERSION") {
    Some(version) if !version.is_empty() => version,
    _ => env!("CARGO_PKG_VERSION"),
};

const DEFAULT_BUILD_STALL_WARNING_SECS: u64 = 15 * 60;

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub host: String,
    pub port: u16,
    pub data_dir: PathBuf,
    pub roms_dir: PathBuf,
    pub builds_dir: PathBuf,
    pub work_dir: PathBuf,
    pub jwt_secret: String,
    pub build_runner: String,
    /// Folder shared with the build worker. Set only if there is one.
    pub worker_dir: Option<PathBuf>,
    pub opencode_model: String,
    pub simulate_pipeline: bool,
    pub demo_seed: bool,
    pub demo_password: Option<String>,
    /// Time without build output before the game shows a warning. `None` disables it.
    pub build_stall_warning: Option<Duration>,
}

impl ServerConfig {
    pub fn from_env() -> Result<Self, String> {
        let host = std::env::var("RECOMPILERR_HOST")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "127.0.0.1".to_string());

        let port = std::env::var("RECOMPILERR_PORT")
            .ok()
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(8080);

        let data_dir = PathBuf::from(
            std::env::var("RECOMPILERR_DATA_DIR")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "./data".to_string()),
        );

        let roms_dir = std::env::var("RECOMPILERR_ROMS_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| data_dir.join("roms"));

        let builds_dir = std::env::var("RECOMPILERR_BUILDS_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| data_dir.join("builds"));

        let work_dir = std::env::var("RECOMPILERR_WORK_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| data_dir.join("work"));

        let build_runner = std::env::var("RECOMPILERR_BUILD_RUNNER")
            .ok()
            .map(|s| s.trim().to_lowercase())
            .filter(|s| matches!(s.as_str(), "auto" | "local" | "docker" | "worker"))
            .unwrap_or_else(|| "auto".to_string());

        let worker_dir = std::env::var("RECOMPILERR_WORKER_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from);

        let opencode_model = std::env::var("RECOMPILERR_OPENCODE_MODEL")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "opencode/big-pickle".to_string());

        let simulate_pipeline = parse_env_bool("RECOMPILERR_SIMULATE_PIPELINE", false);
        let demo_seed = parse_env_bool("RECOMPILERR_DEMO_SEED", false);
        let demo_password = std::env::var("RECOMPILERR_DEMO_PASSWORD")
            .ok()
            .filter(|s| !s.trim().is_empty());

        let stall_secs = std::env::var("RECOMPILERR_BUILD_STALL_WARNING_SECS")
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(DEFAULT_BUILD_STALL_WARNING_SECS);
        let build_stall_warning = (stall_secs > 0).then(|| Duration::from_secs(stall_secs));

        std::fs::create_dir_all(&data_dir)
            .map_err(|e| format!("failed to create data_dir {:?}: {}", data_dir, e))?;

        let env_jwt = std::env::var("RECOMPILERR_JWT_SECRET").ok();
        let jwt_secret = load_or_create_jwt_secret(env_jwt, &data_dir)?;

        let cfg = Self {
            host,
            port,
            data_dir,
            roms_dir,
            builds_dir,
            work_dir,
            jwt_secret,
            build_runner,
            worker_dir,
            opencode_model,
            simulate_pipeline,
            demo_seed,
            demo_password,
            build_stall_warning,
        };
        cfg.ensure_dirs()?;
        Ok(cfg)
    }

    pub fn for_temp_dir(base_dir: &Path, simulate_pipeline: bool) -> Result<Self, String> {
        let data_dir = base_dir.to_path_buf();
        let roms_dir = data_dir.join("roms");
        let builds_dir = data_dir.join("builds");
        let work_dir = data_dir.join("work");
        std::fs::create_dir_all(&data_dir)
            .map_err(|e| format!("failed to create temp data_dir: {}", e))?;
        let jwt_secret = load_or_create_jwt_secret(None, &data_dir)?;
        let cfg = Self {
            host: "127.0.0.1".to_string(),
            port: 0,
            data_dir,
            roms_dir,
            builds_dir,
            work_dir,
            jwt_secret,
            build_runner: "local".to_string(),
            worker_dir: None,
            opencode_model: "opencode/big-pickle".to_string(),
            simulate_pipeline,
            demo_seed: false,
            demo_password: None,
            build_stall_warning: Some(Duration::from_secs(DEFAULT_BUILD_STALL_WARNING_SECS)),
        };
        cfg.ensure_dirs()?;
        Ok(cfg)
    }

    pub fn ensure_dirs(&self) -> Result<(), String> {
        for dir in [
            &self.data_dir,
            &self.roms_dir,
            &self.builds_dir,
            &self.work_dir,
            &self.covers_dir(),
            &self.keys_dir(),
            &self.uploads_dir(),
            &self.logs_dir(),
            &self.opencode_home_dir(),
        ] {
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("failed to create dir {:?}: {}", dir, e))?;
        }
        Ok(())
    }

    pub fn db_path(&self) -> PathBuf {
        self.data_dir.join("recompilerr.db")
    }

    pub fn covers_dir(&self) -> PathBuf {
        self.data_dir.join("covers")
    }

    pub fn keys_dir(&self) -> PathBuf {
        self.data_dir.join("keys")
    }

    pub fn uploads_dir(&self) -> PathBuf {
        self.work_dir.join("uploads")
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.data_dir.join("logs")
    }

    /// Complete output of the builds
    pub fn build_logs(&self) -> BuildLogStore {
        BuildLogStore::new(self.logs_dir().join("builds"))
    }

    pub fn opencode_home_dir(&self) -> PathBuf {
        self.work_dir.join(".opencode")
    }
}

fn parse_env_bool(key: &str, default: bool) -> bool {
    match std::env::var(key) {
        Ok(val) => matches!(val.trim().to_lowercase().as_str(), "1" | "true" | "yes" | "on"),
        Err(_) => default,
    }
}
