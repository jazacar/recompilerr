use std::sync::Arc;

use crate::data::model::cloud_config::CloudConfig;
use crate::data::model::cloud_provider_id::CloudProviderId;
use crate::data::model::cloud_provider_info::CloudProviderInfo;
use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;
use crate::engine::cloud::cloud_storage_provider::{CloudCredentials, CloudStorageProvider};
use crate::engine::cloud::future_cloud_provider::FutureCloudProvider;
use crate::engine::cloud::google_drive_credentials::GoogleDriveCredentials;
use crate::engine::cloud::google_drive_provider::GoogleDriveProvider;
use crate::engine::cloud::webdav::webdav_connection::WebdavConnection;
use crate::engine::cloud::webdav::webdav_provider::WebdavProvider;
use crate::engine::cloud::webdav::webdav_storage::WebdavStorage;
use crate::engine::cloud::webdav::webdav_timeouts::WebdavTimeouts;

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
                Arc::new(FutureCloudProvider::webdav()),
            ],
            oauth_broker_url: normalize_broker_url(oauth_broker_url),
        }
    }

    /// Changes the "coming soon" of WebDAV for the real provider, if `is_enabled`.
    pub fn with_webdav_preview(mut self, is_enabled: bool) -> Self {
        if is_enabled {
            self.providers.retain(|provider| provider.id() != CloudProviderId::Webdav);
            self.providers.push(Arc::new(WebdavProvider::new(WebdavTimeouts::default())));
        }
        self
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
                    has_connection: p.enabled() && cloud.has_connection(p.id()),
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

    /// The connected WebDAV storage. It makes no request.
    pub fn webdav_storage(&self, cloud: &CloudConfig) -> Result<WebdavStorage, CodedError> {
        let credentials = self.credentials_for(cloud)?;
        let provider = self.get(cloud.active_provider);
        match provider.as_ref().and_then(|provider| provider.webdav()) {
            Some(webdav) => webdav.storage(&credentials),
            None => Err(CodedError::new(
                ErrorCode::CloudNotConnected,
                "WebDAV is not the active provider.",
            )),
        }
    }

    /// The credentials of the active provider, from the settings.
    pub fn credentials_for(&self, cloud: &CloudConfig) -> Result<CloudCredentials, CodedError> {
        match cloud.active_provider {
            CloudProviderId::GoogleDrive => {
                GoogleDriveCredentials::from_config(cloud, self.oauth_broker_url())
                    .map(CloudCredentials::GoogleDrive)
            }
            CloudProviderId::Webdav if self.get(CloudProviderId::Webdav).is_some_and(|p| p.enabled()) => {
                WebdavConnection::from_config(cloud).map(CloudCredentials::Webdav)
            }
            id => {
                let name = self.get(id).map_or(id.as_str(), |p| p.name());
                Err(CodedError::new(
                    ErrorCode::CloudProviderNotEnabled,
                    format!("{} is not enabled yet", name),
                )
                .with("provider", name))
            }
        }
    }
}

fn normalize_broker_url(raw: Option<String>) -> Option<String> {
    raw.map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
}
