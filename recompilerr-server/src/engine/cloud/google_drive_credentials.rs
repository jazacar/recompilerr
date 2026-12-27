use crate::data::model::cloud_config::CloudConfig;
use crate::data::model::cloud_oauth_mode::CloudOAuthMode;
use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;
use crate::util::secret::Secret;

/// A connected Google Drive account.
#[derive(Debug, Clone)]
pub struct GoogleDriveCredentials {
    pub refresh_token: Secret,
    pub client: GoogleOAuthClient,
}

/// Who renews the access tokens. See `CloudOAuthMode`.
#[derive(Debug, Clone)]
pub enum GoogleOAuthClient {
    Broker { broker_url: String },
    Custom { client_id: String, client_secret: Secret },
}

impl GoogleDriveCredentials {
    /// `broker_url` is the one of this server, if it has a broker.
    pub fn from_config(cloud: &CloudConfig, broker_url: Option<&str>) -> Result<Self, CodedError> {
        let refresh_token = filled(cloud.refresh_token_raw.as_deref()).ok_or_else(|| {
            CodedError::new(
                ErrorCode::CloudNotConnected,
                "The cloud provider is not connected yet. Complete the OAuth2 authorization in Settings → Storage.",
            )
        })?;
        let client = match cloud.oauth_mode {
            CloudOAuthMode::Broker => {
                let broker_url = filled(broker_url).ok_or_else(|| {
                    CodedError::new(
                        ErrorCode::CloudOauthBrokerUnavailable,
                        "The managed Google Drive OAuth broker is not configured on this server. Set RECOMPILERR_GDRIVE_OAUTH_BROKER_URL or reconnect with your own Google Cloud credentials.",
                    )
                })?;
                GoogleOAuthClient::Broker {
                    broker_url: broker_url.trim_end_matches('/').to_string(),
                }
            }
            CloudOAuthMode::Custom => {
                let client_id = filled(cloud.client_id.as_deref()).ok_or_else(|| {
                    CodedError::new(
                        ErrorCode::CloudClientIdMissing,
                        "The OAuth Client ID of the cloud provider is not configured in Settings → Storage.",
                    )
                })?;
                let client_secret = filled(cloud.client_secret_raw.as_deref()).ok_or_else(|| {
                    CodedError::new(
                        ErrorCode::CloudClientSecretMissing,
                        "The OAuth Client Secret of the cloud provider is not configured in Settings → Storage.",
                    )
                })?;
                GoogleOAuthClient::Custom {
                    client_id: client_id.to_string(),
                    client_secret: Secret::new(client_secret),
                }
            }
        };
        Ok(Self { refresh_token: Secret::new(refresh_token), client })
    }

    /// Whether both are the same authorization, so that an access token of one is good for the other.
    pub fn is_same_authorization(&self, other: &Self) -> bool {
        use GoogleOAuthClient::{Broker, Custom};
        self.refresh_token == other.refresh_token
            && match (&self.client, &other.client) {
                (Broker { broker_url: a }, Broker { broker_url: b }) => a == b,
                (Custom { client_id: a, .. }, Custom { client_id: b, .. }) => a == b,
                _ => false,
            }
    }
}

fn filled(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}
