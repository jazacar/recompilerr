use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Target GPU vendor for a platform recompilation build.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum GpuVendor {
    Nvidia,
    AmdDedicated,
    AmdIntegrated,
    Intel,
}

impl GpuVendor {
    pub const ALL: [GpuVendor; 4] = [
        GpuVendor::Nvidia,
        GpuVendor::AmdDedicated,
        GpuVendor::AmdIntegrated,
        GpuVendor::Intel,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            GpuVendor::Nvidia => "nvidia",
            GpuVendor::AmdDedicated => "amd_dedicated",
            GpuVendor::AmdIntegrated => "amd_integrated",
            GpuVendor::Intel => "intel",
        }
    }

    pub fn from_storage_value(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "nvidia" => Some(GpuVendor::Nvidia),
            "amd_dedicated" | "amd-dedicated" => Some(GpuVendor::AmdDedicated),
            "amd_integrated" | "amd-integrated" => Some(GpuVendor::AmdIntegrated),
            "intel" => Some(GpuVendor::Intel),
            _ => None,
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            GpuVendor::Nvidia => "NVIDIA",
            GpuVendor::AmdDedicated => "AMD Dedicated",
            GpuVendor::AmdIntegrated => "AMD Integrated",
            GpuVendor::Intel => "Intel",
        }
    }

    /// Short vendor-specific guidance forwarded to the AI build agent prompt.
    pub fn prompt_guidance(&self) -> &'static str {
        match self {
            GpuVendor::Nvidia => {
                "Target NVIDIA discrete GPUs: keep Vulkan/OpenGL backend defaults compatible with NVIDIA drivers and avoid AMD-only or Intel-only workarounds."
            }
            GpuVendor::AmdDedicated => {
                "Target AMD discrete GPUs (RDNA / RX series): ensure Vulkan (RADV on Linux / AMDVLK/Adrenalin on Windows) compatibility and apply any AMD discrete shader/driver workarounds documented by the project."
            }
            GpuVendor::AmdIntegrated => {
                "Target AMD integrated APUs (Radeon Vega/RDNA iGPU, Steam Deck Van Gogh): prefer Vulkan (RADV on Linux/SteamOS), respect shared unified-memory constraints, and apply any AMD APU/iGPU shader or memory workarounds documented by the project."
            }
            GpuVendor::Intel => {
                "Target Intel GPUs (Arc / Iris Xe / UHD): ensure Vulkan (ANV on Linux / Intel Windows driver) compatibility and apply any Intel-specific shader/driver workarounds documented by the project."
            }
        }
    }
}
