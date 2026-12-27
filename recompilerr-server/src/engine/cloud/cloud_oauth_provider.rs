use async_trait::async_trait;

use crate::engine::cloud::cloud_storage_provider::{CloudCredentials, CloudStorageProvider};
use crate::util::secret::Secret;

#[derive(Debug, Clone)]
pub struct OAuthTokens {
    pub access_token: Secret,
    pub refresh_token: Option<Secret>,
    pub expires_in_secs: u64,
}

#[derive(Debug, Clone)]
pub struct BrokerOAuthTokens {
    pub access_token: Secret,
    pub refresh_token: Secret,
    pub expires_in_secs: u64,
    pub state: String,
}

#[derive(Debug, Clone, Default)]
pub struct BrokerPickerConfig {
    pub client_id: Option<String>,
    pub app_id: Option<String>,
    pub api_key: Option<String>,
}

/// Sign-in of the providers that use OAuth. The others do not implement it, and
/// `CloudStorageProvider::oauth` returns `None` for them.
#[async_trait]
pub trait CloudOAuthProvider: CloudStorageProvider {
    fn build_oauth_url(
        &self,
        client_id: &str,
        redirect_uri: &str,
        state: &str,
    ) -> Result<String, String>;

    async fn exchange_auth_code(
        &self,
        client_id: &str,
        client_secret: &str,
        code: &str,
        redirect_uri: &str,
    ) -> Result<OAuthTokens, String>;

    fn build_broker_oauth_url(
        &self,
        _broker_url: &str,
        _state: &str,
        _return_url: Option<&str>,
        _handoff_mode: &str,
    ) -> Result<String, String> {
        Err(format!("{} does not support one-click broker OAuth.", self.name()))
    }

    async fn redeem_broker_handoff(
        &self,
        _broker_url: &str,
        _handoff_token: &str,
    ) -> Result<BrokerOAuthTokens, String> {
        Err(format!("{} does not support one-click broker OAuth.", self.name()))
    }

    async fn get_picker_access_token(&self, _creds: &CloudCredentials) -> Result<OAuthTokens, String> {
        Err(format!("{} does not support interactive cloud file picker.", self.name()))
    }

    async fn fetch_broker_picker_config(
        &self,
        _broker_url: &str,
    ) -> Result<BrokerPickerConfig, String> {
        Err(format!("{} does not expose broker picker configuration.", self.name()))
    }
}
