use std::sync::Arc;

use crate::data::model::cloud_config::CloudConfig;
use crate::data::model::cloud_provider_id::CloudProviderId;
use crate::data::model::cloud_provider_info::CloudProviderInfo;
use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;
use crate::engine::cloud::cloud_storage_provider::{CloudCredentials, CloudStorageProvider};
use crate::engine::cloud::future_cloud_provider::FutureCloudProvider;
use crate::engine::cloud::google_drive_provider::GoogleDriveProvider;

pub struct CloudStorageRegistry {
    providers: Vec<Arc<dyn CloudStorageProvider>>,
}

impl CloudStorageRegistry {
    pub fn new_default() -> Self {
        Self {
            providers: vec![
                Arc::new(GoogleDriveProvider::new()),
                Arc::new(FutureCloudProvider::dropbox()),
                Arc::new(FutureCloudProvider::onedrive()),
            ],
        }
    }

    pub fn with_providers(providers: Vec<Arc<dyn CloudStorageProvider>>) -> Self {
        Self { providers }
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

    pub fn credentials_from_config(cloud: &CloudConfig) -> Result<CloudCredentials, CodedError> {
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

        Ok(CloudCredentials {
            client_id,
            client_secret,
            refresh_token,
        })
    }
}
