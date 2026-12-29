use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::api::client::trusted_proxy::TrustedProxy;
use crate::api::login::login_limits::LoginLimits;
use crate::data::model::app_settings::{DEFAULT_OPENCODE_FALLBACK_MODEL, DEFAULT_OPENCODE_MODEL};
use crate::engine::ai::opencode_fallback::normalize_fallback_setting;
use crate::engine::builder::build_log_store::BuildLogStore;
use crate::engine::console::firmware_store::FirmwareStore;
use crate::util::crypto::load_or_create_jwt_secret;

/// Set from the release tag at image build time; local builds report the `Cargo.toml` placeholder.
pub const APP_VERSION: &str = match option_env!("APP_VERSION") {
    Some(version) if !version.is_empty() => version,
    _ => env!("CARGO_PKG_VERSION"),
};

const DEFAULT_BUILD_STALL_WARNING_SECS: u64 = 15 * 60;
const MAX_LOGIN_DELAY_SECS: u64 = 24 * 60 * 60;
pub const GIB: u64 = 1024 * 1024 * 1024;
pub const DEFAULT_WORKER_MIN_FREE_GB: u64 = 5;
pub const DEFAULT_MIN_FREE_GB: u64 = 1;
/// Size of the first build of a game, until it is measured
pub const DEFAULT_BUILD_SIZE_GB: u64 = 10;
/// The folder of the worker in `docker-compose.yml`.
pub const DEFAULT_WORKER_DIR: &str = "/worker";
/// Official managed Google Drive OAuth broker URL when deployed; `None` until configured.
/// Operators can override or explicitly disable it with `RECOMPILERR_GDRIVE_OAUTH_BROKER_URL=""`.
pub const DEFAULT_GDRIVE_OAUTH_BROKER_URL: Option<&str> = None;

/// Parses and validates `RECOMPILERR_GDRIVE_OAUTH_BROKER_URL`.
/// - `Some("")` / whitespace explicitly disables the broker (`Ok(None)`), overriding any default.
/// - `None` falls back to `default_url`.
/// - Any non-empty value must be a valid `http://` or `https://` URL without embedded credentials.
pub fn parse_gdrive_oauth_broker_url(
    raw: Option<&str>,
    default_url: Option<&str>,
) -> Result<Option<String>, String> {
    let candidate = match raw {
        Some(value) => {
            let trimmed = value.trim();
            if trimmed.is_empty() {
                return Ok(None);
            }
            trimmed
        }
        None => match default_url.map(str::trim).filter(|s| !s.is_empty()) {
            Some(url) => url,
            None => return Ok(None),
        },
    };

    let parsed = reqwest::Url::parse(candidate)
        .map_err(|e| format!("invalid URL '{}': {}", candidate, e))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(format!("broker URL must use http:// or https://: '{}'", candidate));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("broker URL must not include embedded credentials".to_string());
    }
    if parsed.host_str().is_none() {
        return Err(format!("broker URL is missing a host: '{}'", candidate));
    }

    Ok(Some(parsed.as_str().trim_end_matches('/').to_string()))
}

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub host: String,
    pub port: u16,
    pub data_dir: PathBuf,
    pub roms_dir: PathBuf,
    pub builds_dir: PathBuf,
    pub work_dir: PathBuf,
    /// Directory scanned for `<lang>.json` translation files (`RECOMPILERR_LOCALES_DIR`).
    pub locales_dir: PathBuf,
    pub jwt_secret: String,
    pub build_runner: String,
    /// Folder shared with the build worker. Set only if there is one.
    pub worker_dir: Option<PathBuf>,
    /// Minimum free bytes kept on the worker disk (`RECOMPILERR_WORKER_MIN_FREE_GB`, 0 disables).
    pub worker_min_free_bytes: u64,
    /// The same for the disks of the server (`RECOMPILERR_MIN_FREE_GB`, 0 disables).
    pub min_free_bytes: u64,
    /// Size of a build that was never measured (`RECOMPILERR_BUILD_SIZE_GB`). `None` is a guess,
    /// which never stops a build that could fit.
    pub build_size_bytes: Option<u64>,
    /// False in tests, which must not depend on the free space of the machine.
    pub measures_disks: bool,
    /// Searches covers and the details of projects on the internet. False in tests, which must not
    /// need it.
    pub online_lookups: bool,
    pub opencode_model: String,
    pub opencode_fallback_model: String,
    pub simulate_pipeline: bool,
    pub demo_seed: bool,
    pub demo_password: Option<String>,
    /// Time without build output before the game shows a warning. `None` disables it.
    pub build_stall_warning: Option<Duration>,
    pub login_limits: LoginLimits,
    /// Proxies that tell the address of their clients in `X-Real-IP`
    pub trusted_proxies: Vec<TrustedProxy>,
    /// Hard-locks `api_auth_required = true` when `RECOMPILERR_FORCE_AUTH=true`.
    pub force_auth: bool,
    /// Optional stateless Google Drive OAuth broker base URL (`RECOMPILERR_GDRIVE_OAUTH_BROKER_URL`).
    pub gdrive_oauth_broker_url: Option<String>,
    /// Optional Google Picker browser API key override (`RECOMPILERR_GDRIVE_PICKER_API_KEY`).
    pub gdrive_picker_api_key: Option<String>,
    /// Optional Google Picker numeric Cloud project App ID override (`RECOMPILERR_GDRIVE_PICKER_APP_ID`).
    pub gdrive_picker_app_id: Option<String>,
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

        let locales_dir = std::env::var("RECOMPILERR_LOCALES_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| default_locales_dir(&data_dir));

        let build_runner = std::env::var("RECOMPILERR_BUILD_RUNNER")
            .ok()
            .map(|s| s.trim().to_lowercase())
            .filter(|s| matches!(s.as_str(), "auto" | "local" | "docker" | "worker"))
            .unwrap_or_else(|| "auto".to_string());

        let worker_dir = std::env::var("RECOMPILERR_WORKER_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from);
        let gigabytes = |key: &str| parse_env_number::<u64>(key).map(|gb| gb.saturating_mul(GIB));
        let worker_min_free_bytes = gigabytes("RECOMPILERR_WORKER_MIN_FREE_GB")
            .unwrap_or(DEFAULT_WORKER_MIN_FREE_GB * GIB);
        let min_free_bytes =
            gigabytes("RECOMPILERR_MIN_FREE_GB").unwrap_or(DEFAULT_MIN_FREE_GB * GIB);
        let build_size_bytes = gigabytes("RECOMPILERR_BUILD_SIZE_GB");

        let opencode_model = std::env::var("RECOMPILERR_OPENCODE_MODEL")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_OPENCODE_MODEL.to_string());

        let opencode_fallback_model = std::env::var("RECOMPILERR_OPENCODE_FALLBACK_MODEL")
            .ok()
            .and_then(|s| normalize_fallback_setting(&s).ok())
            .unwrap_or_else(|| DEFAULT_OPENCODE_FALLBACK_MODEL.to_string());

        let simulate_pipeline = parse_env_bool("RECOMPILERR_SIMULATE_PIPELINE", false);
        let demo_seed = parse_env_bool("RECOMPILERR_DEMO_SEED", false);
        let force_auth = parse_env_bool("RECOMPILERR_FORCE_AUTH", false);
        let demo_password = std::env::var("RECOMPILERR_DEMO_PASSWORD")
            .ok()
            .filter(|s| !s.trim().is_empty());

        let stall_secs = std::env::var("RECOMPILERR_BUILD_STALL_WARNING_SECS")
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(DEFAULT_BUILD_STALL_WARNING_SECS);
        let build_stall_warning = (stall_secs > 0).then(|| Duration::from_secs(stall_secs));

        // A mistake here would weaken the login limit without notice, so the server does not start
        let trusted_proxies =
            TrustedProxy::parse_list(&std::env::var("RECOMPILERR_TRUSTED_PROXIES").unwrap_or_default())
                .map_err(|e| format!("RECOMPILERR_TRUSTED_PROXIES: {}", e))?;

        let raw_broker = std::env::var("RECOMPILERR_GDRIVE_OAUTH_BROKER_URL").ok();
        let gdrive_oauth_broker_url = parse_gdrive_oauth_broker_url(
            raw_broker.as_deref(),
            DEFAULT_GDRIVE_OAUTH_BROKER_URL,
        )
        .map_err(|e| format!("RECOMPILERR_GDRIVE_OAUTH_BROKER_URL: {}", e))?;

        let gdrive_picker_api_key = std::env::var("RECOMPILERR_GDRIVE_PICKER_API_KEY")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let gdrive_picker_app_id = std::env::var("RECOMPILERR_GDRIVE_PICKER_APP_ID")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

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
            locales_dir,
            jwt_secret,
            build_runner,
            worker_dir,
            worker_min_free_bytes,
            min_free_bytes,
            build_size_bytes,
            measures_disks: true,
            online_lookups: true,
            opencode_model,
            opencode_fallback_model,
            simulate_pipeline,
            demo_seed,
            demo_password,
            build_stall_warning,
            login_limits: login_limits_from_env(),
            trusted_proxies,
            force_auth,
            gdrive_oauth_broker_url,
            gdrive_picker_api_key,
            gdrive_picker_app_id,
        };
        cfg.ensure_dirs()?;
        Ok(cfg)
    }

    pub fn for_temp_dir(base_dir: &Path, simulate_pipeline: bool) -> Result<Self, String> {
        let data_dir = base_dir.to_path_buf();
        let roms_dir = data_dir.join("roms");
        let builds_dir = data_dir.join("builds");
        let work_dir = data_dir.join("work");
        let locales_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("i18n");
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
            locales_dir,
            jwt_secret,
            build_runner: "local".to_string(),
            worker_dir: None,
            worker_min_free_bytes: DEFAULT_WORKER_MIN_FREE_GB * GIB,
            min_free_bytes: DEFAULT_MIN_FREE_GB * GIB,
            build_size_bytes: None,
            measures_disks: false,
            online_lookups: false,
            opencode_model: DEFAULT_OPENCODE_MODEL.to_string(),
            opencode_fallback_model: DEFAULT_OPENCODE_FALLBACK_MODEL.to_string(),
            simulate_pipeline,
            demo_seed: false,
            demo_password: None,
            build_stall_warning: Some(Duration::from_secs(DEFAULT_BUILD_STALL_WARNING_SECS)),
            login_limits: LoginLimits::default(),
            trusted_proxies: Vec::new(),
            force_auth: false,
            gdrive_oauth_broker_url: None,
            gdrive_picker_api_key: None,
            gdrive_picker_app_id: None,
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
            &self.firmware_dir(),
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

    pub fn firmware_dir(&self) -> PathBuf {
        self.data_dir.join("firmware")
    }

    /// The firmware archive of each console
    pub fn firmware(&self) -> FirmwareStore {
        FirmwareStore::new(self.firmware_dir(), self.keys_dir())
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

    /// Build worker folder when the configured build runner actually uses the isolated worker
    /// (mirrors `create_build_runner`: `worker` uses `worker_dir` or `DEFAULT_WORKER_DIR`, `auto`
    /// uses `worker_dir` when set, `local`/`docker` ignore `worker_dir`, and non-Linux hosts cannot
    /// run the isolated worker).
    pub fn effective_worker_dir(&self) -> Option<&Path> {
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
        #[cfg(target_os = "linux")]
        {
            match self.build_runner.trim().to_lowercase().as_str() {
                "worker" => Some(
                    self.worker_dir
                        .as_deref()
                        .unwrap_or_else(|| Path::new(DEFAULT_WORKER_DIR)),
                ),
                "local" | "docker" => None,
                _ => self.worker_dir.as_deref(),
            }
        }
    }
}

fn login_limits_from_env() -> LoginLimits {
    let defaults = LoginLimits::default();
    let secs = |key: &str, default: Duration| {
        let value = parse_env_number(key).unwrap_or(default.as_secs());
        Duration::from_secs(value.clamp(1, MAX_LOGIN_DELAY_SECS))
    };
    LoginLimits {
        max_failures: parse_env_number("RECOMPILERR_LOGIN_MAX_FAILURES")
            .unwrap_or(defaults.max_failures),
        max_failures_per_address: parse_env_number("RECOMPILERR_LOGIN_MAX_FAILURES_PER_ADDRESS")
            .unwrap_or(defaults.max_failures_per_address),
        base_delay: secs("RECOMPILERR_LOGIN_BASE_DELAY_SECS", defaults.base_delay),
        max_delay: secs("RECOMPILERR_LOGIN_MAX_DELAY_SECS", defaults.max_delay),
        reset_after: secs("RECOMPILERR_LOGIN_RESET_SECS", defaults.reset_after),
        max_addresses: defaults.max_addresses,
    }
}

fn parse_env_number<T: std::str::FromStr>(key: &str) -> Option<T> {
    std::env::var(key).ok()?.trim().parse().ok()
}

fn default_locales_dir(data_dir: &Path) -> PathBuf {
    let custom = data_dir.join("i18n");
    let has_custom_json = std::fs::read_dir(&custom)
        .ok()
        .is_some_and(|entries| {
            entries
                .flatten()
                .any(|e| e.path().extension().and_then(|s| s.to_str()) == Some("json"))
        });
    if has_custom_json {
        return custom;
    }
    PathBuf::from("i18n")
}

fn parse_env_bool(key: &str, default: bool) -> bool {
    match std::env::var(key) {
        Ok(val) => matches!(val.trim().to_lowercase().as_str(), "1" | "true" | "yes" | "on"),
        Err(_) => default,
    }
}
