use std::fmt;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::cloud_oauth_mode::CloudOAuthMode;
use super::cloud_provider_id::CloudProviderId;
use super::coded_error::CodedError;
use super::error_code::ErrorCode;
use super::storage_backend_mode::StorageBackendMode;
use super::webdav_config::WebdavConfig;
use crate::util::crypto::{mask_key, mask_password};
use crate::util::secret::Secret;

fn default_roms_folder() -> String {
    "Recompilerr/roms".to_string()
}

fn default_builds_folder() -> String {
    "Recompilerr/builds".to_string()
}

fn default_exports_folder() -> String {
    "Recompilerr/downloads".to_string()
}

#[derive(Clone, Serialize, Deserialize, ToSchema)]
pub struct CloudConfig {
    #[serde(default)]
    pub storage_backend: StorageBackendMode,
    #[serde(default)]
    pub active_provider: CloudProviderId,
    #[serde(default)]
    pub oauth_mode: CloudOAuthMode,
    /// Whether the active provider is connected
    #[serde(default)]
    pub connected: bool,
    /// The account of the active provider
    #[serde(default)]
    pub account_email: Option<String>,
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub client_secret_set: bool,
    /// Text to show for the saved secret: dots, and the end of a long one
    #[serde(default)]
    pub client_secret_masked: Option<String>,
    #[serde(default)]
    pub refresh_token_set: bool,
    #[serde(default)]
    pub zip_password_set: bool,
    /// Text to show for the saved password: always the same dots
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
    /// Also while another provider is active
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(required = false)]
    pub webdav: Option<WebdavConfig>,
    /// `account_email` of Google Drive while another provider is active
    #[serde(skip)]
    #[schema(ignore)]
    pub google_account_email: Option<String>,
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
            webdav: None,
            google_account_email: None,
            client_secret_raw: None,
            refresh_token_raw: None,
            zip_password_raw: None,
        }
    }
}

/// Without the secrets. A new field does not compile until it is decided here whether it is one.
impl fmt::Debug for CloudConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            storage_backend,
            active_provider,
            oauth_mode,
            connected,
            account_email,
            client_id,
            client_secret_set,
            client_secret_masked: _,
            refresh_token_set,
            zip_password_set,
            zip_password_masked: _,
            roms_folder_id,
            roms_folder_name,
            builds_folder_id,
            builds_folder_name,
            exports_folder_id,
            exports_folder_name,
            webdav,
            google_account_email,
            client_secret_raw: _,
            refresh_token_raw: _,
            zip_password_raw: _,
        } = self;
        f.debug_struct("CloudConfig")
            .field("storage_backend", storage_backend)
            .field("active_provider", active_provider)
            .field("oauth_mode", oauth_mode)
            .field("connected", connected)
            .field("account_email", account_email)
            .field("client_id", client_id)
            .field("client_secret_set", client_secret_set)
            .field("refresh_token_set", refresh_token_set)
            .field("zip_password_set", zip_password_set)
            .field("roms_folder_id", roms_folder_id)
            .field("roms_folder_name", roms_folder_name)
            .field("builds_folder_id", builds_folder_id)
            .field("builds_folder_name", builds_folder_name)
            .field("exports_folder_id", exports_folder_id)
            .field("exports_folder_name", exports_folder_name)
            .field("webdav", webdav)
            .field("google_account_email", google_account_email)
            .finish_non_exhaustive()
    }
}

impl CloudConfig {
    /// Every secret of the cloud, of any provider, to remove them from the build logs.
    pub fn secrets(&self) -> [Option<&str>; 4] {
        [
            self.client_secret_raw.as_deref(),
            self.refresh_token_raw.as_deref(),
            self.zip_password_raw.as_deref(),
            self.webdav_password().map(Secret::expose),
        ]
    }

    fn webdav_password(&self) -> Option<&Secret> {
        self.webdav.as_ref()?.password.as_ref()
    }

    /// Whether the server keeps what it needs to sign in to a provider, which can be active or not.
    pub fn has_connection(&self, provider: CloudProviderId) -> bool {
        match provider {
            CloudProviderId::GoogleDrive => self.refresh_token_raw.is_some(),
            CloudProviderId::Webdav => self.webdav_password().is_some(),
            CloudProviderId::Dropbox | CloudProviderId::Onedrive => false,
        }
    }

    /// Makes a provider the active one. The connection of the previous one stays saved, to go back to
    /// it without another sign-in. Also needed after a change of `webdav`.
    pub fn activate(&mut self, provider: CloudProviderId) {
        if provider == self.active_provider && provider != CloudProviderId::Webdav {
            return;
        }
        if self.active_provider == CloudProviderId::GoogleDrive {
            self.google_account_email = self.account_email.take();
        }
        self.active_provider = provider;
        self.connected = self.has_connection(provider);
        self.account_email = match provider {
            CloudProviderId::GoogleDrive => self.google_account_email.take(),
            CloudProviderId::Webdav if self.connected => {
                self.webdav.as_ref().map(WebdavConfig::account_name)
            }
            _ => None,
        };
    }

    /// Whether new files are stored with the ZIP password: in WebDAV, as the administrator wants.
    pub fn encrypts_files(&self) -> bool {
        match self.active_provider {
            CloudProviderId::Webdav => self.webdav.as_ref().is_some_and(|webdav| webdav.encrypt_files),
            _ => true,
        }
    }

    /// It is an error if the server stores games in the cloud, encrypted, and has no ZIP password.
    pub fn require_zip_password(&self) -> Result<(), CodedError> {
        let is_local = self.storage_backend == StorageBackendMode::Local;
        if is_local || !self.encrypts_files() || self.zip_password().is_some() {
            return Ok(());
        }
        Err(CodedError::new(
            ErrorCode::CloudZipPasswordMissing,
            "Set the ZIP password (AES-256) before using cloud storage with encryption.",
        ))
    }

    /// The ZIP password, if there is one.
    pub fn zip_password(&self) -> Option<&str> {
        self.zip_password_raw.as_deref().map(str::trim).filter(|password| !password.is_empty())
    }

    /// Whether the provider and its account are still the ones of `other`.
    pub fn is_same_connection(&self, other: &Self) -> bool {
        self.active_provider == other.active_provider
            && match self.active_provider {
                CloudProviderId::Webdav => self.webdav == other.webdav,
                _ => self.refresh_token_raw == other.refresh_token_raw,
            }
    }

    pub fn refresh_masked_secrets(&mut self) {
        self.client_secret_set = self
            .client_secret_raw
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
        self.client_secret_masked = mask_key(self.client_secret_raw.as_deref());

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
        self.zip_password_masked = mask_password(self.zip_password_raw.as_deref());
    }
}
