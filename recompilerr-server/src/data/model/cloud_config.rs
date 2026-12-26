use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::cloud_oauth_mode::CloudOAuthMode;
use super::cloud_provider_id::CloudProviderId;
use super::storage_backend_mode::StorageBackendMode;
use crate::util::crypto::mask_secret;

fn default_roms_folder() -> String {
    "Recompilerr/roms".to_string()
}

fn default_builds_folder() -> String {
    "Recompilerr/builds".to_string()
}

fn default_exports_folder() -> String {
    "Recompilerr/downloads".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CloudConfig {
    #[serde(default)]
    pub storage_backend: StorageBackendMode,
    #[serde(default)]
    pub active_provider: CloudProviderId,
    #[serde(default)]
    pub oauth_mode: CloudOAuthMode,
    #[serde(default)]
    pub connected: bool,
    #[serde(default)]
    pub account_email: Option<String>,
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub client_secret_set: bool,
    #[serde(default)]
    pub client_secret_masked: Option<String>,
    #[serde(default)]
    pub refresh_token_set: bool,
    #[serde(default)]
    pub zip_password_set: bool,
    #[serde(default)]
    pub zip_password_masked: Option<String>,
    #[serde(default)]
    pub roms_folder_id: Option<String>,
    #[serde(default = "default_roms_folder")]
    pub roms_folder_name: String,
    #[serde(default)]
    pub builds_folder_id: Option<String>,
    #[serde(default = "default_builds_folder")]
    pub builds_folder_name: String,
    #[serde(default)]
    pub exports_folder_id: Option<String>,
    #[serde(default = "default_exports_folder")]
    pub exports_folder_name: String,
    #[serde(skip_serializing, skip_deserializing, default)]
    #[schema(ignore)]
    pub client_secret_raw: Option<String>,
    #[serde(skip_serializing, skip_deserializing, default)]
    #[schema(ignore)]
    pub refresh_token_raw: Option<String>,
    #[serde(skip_serializing, skip_deserializing, default)]
    #[schema(ignore)]
    pub zip_password_raw: Option<String>,
}

impl Default for CloudConfig {
    fn default() -> Self {
        Self {
            storage_backend: StorageBackendMode::Local,
            active_provider: CloudProviderId::GoogleDrive,
            oauth_mode: CloudOAuthMode::Custom,
            connected: false,
            account_email: None,
            client_id: None,
            client_secret_set: false,
            client_secret_masked: None,
            refresh_token_set: false,
            zip_password_set: false,
            zip_password_masked: None,
            roms_folder_id: None,
            roms_folder_name: default_roms_folder(),
            builds_folder_id: None,
            builds_folder_name: default_builds_folder(),
            exports_folder_id: None,
            exports_folder_name: default_exports_folder(),
            client_secret_raw: None,
            refresh_token_raw: None,
            zip_password_raw: None,
        }
    }
}

impl CloudConfig {
    pub fn refresh_masked_secrets(&mut self) {
        self.client_secret_set = self
            .client_secret_raw
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
        self.client_secret_masked = mask_secret(self.client_secret_raw.as_deref());

        self.refresh_token_set = self
            .refresh_token_raw
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);

        self.zip_password_set = self
            .zip_password_raw
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
        self.zip_password_masked = mask_secret(self.zip_password_raw.as_deref());
    }
}
