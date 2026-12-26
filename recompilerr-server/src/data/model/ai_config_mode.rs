use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Controls whether every user shares the administrator's global AI agent settings (`global`)
/// or each user manages and spends from their own personal AI agent configuration (`per_user`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AiConfigMode {
    #[default]
    Global,
    PerUser,
}

impl AiConfigMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            AiConfigMode::Global => "global",
            AiConfigMode::PerUser => "per_user",
        }
    }
}
