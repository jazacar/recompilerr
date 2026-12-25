use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum AiTransportMode {
    #[default]
    Cli,
    Api,
}

impl AiTransportMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            AiTransportMode::Cli => "cli",
            AiTransportMode::Api => "api",
        }
    }

    pub fn from_storage_value(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "cli" => Some(AiTransportMode::Cli),
            "api" => Some(AiTransportMode::Api),
            _ => None,
        }
    }
}
