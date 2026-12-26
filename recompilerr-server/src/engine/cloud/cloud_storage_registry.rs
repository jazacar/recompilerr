use std::sync::Arc;

use crate::data::model::cloud_config::CloudConfig;
use crate::data::model::cloud_oauth_mode::CloudOAuthMode;
use crate::data::model::cloud_provider_id::CloudProviderId;
use crate::data::model::cloud_provider_info::CloudProviderInfo;
use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;
use crate::engine::cloud::cloud_storage_provider::{CloudCredentials, CloudStorageProvider};
use crate::engine::cloud::future_cloud_provider::FutureCloudProvider;
use crate::engine::cloud::google_drive_provider::GoogleDriveProvider;

pub struct CloudStorageRegistry {
    providers: Vec<Arc<dyn CloudStorageProvider>>,
    oauth_broker_url: Option<String>,
}

impl CloudStorageRegistry {
    pub fn new_default() -> Self {
        Self::new_default_with_broker(None)
    }

    pub fn new_default_with_broker(oauth_broker_url: Option<String>) -> Self {
        Self {
            providers: vec![
                Arc::new(GoogleDriveProvider::new()),
                Arc::new(FutureCloudProvider::dropbox()),
                Arc::new(FutureCloudProvider::onedrive()),
            ],
            oauth_broker_url: normalize_broker_url(oauth_broker_url),
        }
    }

    pub fn with_providers(providers: Vec<Arc<dyn CloudStorageProvider>>) -> Self {
        Self::with_providers_and_broker(providers, None)
    }

    pub fn with_providers_and_broker(
        providers: Vec<Arc<dyn CloudStorageProvider>>,
        oauth_broker_url: Option<String>,
    ) -> Self {
        Self {
            providers,
            oauth_broker_url: normalize_broker_url(oauth_broker_url),
        }
    }

    pub fn oauth_broker_url(&self) -> Option<&str> {
        self.oauth_broker_url.as_deref()
    }

    pub fn get(&self, id: CloudProviderId) -> Option<Arc<dyn CloudStorageProvider>> {
        self.providers.iter().find(|p| p.id() == id).cloned()
    }

    pub fn list_info(&self, cloud: &CloudConfig) -> Vec<CloudProviderInfo> {
        self.providers
            .iter()
            .map(|p| {
                let is_active_connected =
                    cloud.connected && cloud.active_provider == p.id() && p.enabled();
                CloudProviderInfo {
                    id: p.id(),
                    name: p.name().to_string(),
                    short_name: p.short_name().to_string(),
                    enabled: p.enabled(),
                    future: p.future(),
                    connected: is_active_connected,
                    account_email: if is_active_connected {
                        cloud.account_email.clone()
                    } else {
                        None
                    },
                    supports_primary_storage: p.enabled(),
                    supports_direct_transfer: p.enabled(),
                }
            })
            .collect()
    }

    pub fn credentials_for(&self, cloud: &CloudConfig) -> Result<CloudCredentials, CodedError> {
        Self::credentials_from_config_with_broker(cloud, self.oauth_broker_url.as_deref())
    }

    pub fn credentials_from_config(cloud: &CloudConfig) -> Result<CloudCredentials, CodedError> {
        Self::credentials_from_config_with_broker(cloud, None)
    }

    pub fn credentials_from_config_with_broker(
        cloud: &CloudConfig,
        broker_url: Option<&str>,
    ) -> Result<CloudCredentials, CodedError> {
        let refresh_token = cloud
            .refresh_token_raw
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                CodedError::new(
                    ErrorCode::CloudNotConnected,
                    "The cloud provider is not connected yet. Complete the OAuth2 authorization in Settings → Storage.",
                )
            })?
            .to_string();

        match cloud.oauth_mode {
            CloudOAuthMode::Broker => {
                let normalized_broker = broker_url
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| s.trim_end_matches('/').to_string())
                    .ok_or_else(|| {
                        CodedError::new(
                            ErrorCode::CloudOauthBrokerUnavailable,
                            "The managed Google Drive OAuth broker is not configured on this server. Set RECOMPILERR_GDRIVE_OAUTH_BROKER_URL or reconnect with your own Google Cloud credentials.",
                        )
                    })?;
                Ok(CloudCredentials {
                    oauth_mode: CloudOAuthMode::Broker,
                    client_id: cloud.client_id.clone().unwrap_or_default(),
                    client_secret: String::new(),
                    broker_url: Some(normalized_broker),
                    refresh_token,
                })
            }
            CloudOAuthMode::Custom => {
                let client_id = cloud
                    .client_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        CodedError::new(
                            ErrorCode::CloudClientIdMissing,
                            "The OAuth Client ID of the cloud provider is not configured in Settings → Storage.",
                        )
                    })?
                    .to_string();
                let client_secret = cloud
                    .client_secret_raw
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        CodedError::new(
                            ErrorCode::CloudClientSecretMissing,
                            "The OAuth Client Secret of the cloud provider is not configured in Settings → Storage.",
                        )
                    })?
                    .to_string();

                Ok(CloudCredentials {
                    oauth_mode: CloudOAuthMode::Custom,
                    client_id,
                    client_secret,
                    broker_url: None,
                    refresh_token,
                })
            }
        }
    }
}

fn normalize_broker_url(raw: Option<String>) -> Option<String> {
    raw.map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
}
