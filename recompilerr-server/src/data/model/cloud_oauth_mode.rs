use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// How the active Google Drive connection authenticates with Google OAuth2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CloudOAuthMode {
    /// One-click OAuth via a configured stateless OAuth broker (`drive.file` scope).
    Broker,
    /// User-provided Google Cloud OAuth Client ID and Client Secret (BYOC).
    #[default]
    Custom,
}

impl CloudOAuthMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Broker => "broker",
            Self::Custom => "custom",
        }
    }
}
