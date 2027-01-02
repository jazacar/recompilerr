use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::data::model::app_settings::DEFAULT_OPENCODE_FALLBACK_MODEL;
use crate::data::model::build_strategy::BuildStrategy;
use crate::data::model::console_id::ConsoleId;
use crate::data::model::firmware_keys_check::FirmwareKeysCheck;
use crate::data::model::gpu_vendor::GpuVendor;
use crate::data::model::target_os::TargetOs;

fn default_opencode_fallback_model() -> String {
    DEFAULT_OPENCODE_FALLBACK_MODEL.to_string()
}

/// What the worker needs to know to build one platform. It must not contain secrets.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerBuild {
    pub game_id: String,
    #[serde(default = "ConsoleId::default_switch")]
    pub console_id: ConsoleId,
    pub game_title: String,
    pub title_id: String,
    pub repo_url: Option<String>,
    pub commit_hash: String,
    pub version: String,
    pub strategy: Option<BuildStrategy>,
    pub rom_path: Option<PathBuf>,
    pub keys_dir: Option<PathBuf>,
    #[serde(default)]
    pub firmware_path: Option<PathBuf>,
    #[serde(default)]
    pub firmware_keys: FirmwareKeysCheck,
    /// Socket of the model gateway. Without it there is no agent.
    pub model_socket: Option<PathBuf>,
    pub opencode_model: String,
    #[serde(default = "default_opencode_fallback_model")]
    pub opencode_fallback_model: String,
    pub target_os: TargetOs,
    #[serde(default)]
    pub gpu_vendor: Option<GpuVendor>,
    pub cpu_cores: u32,
    /// The first build of the job removes what an interrupted one may have left.
    pub is_first: bool,
}
