use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Short-lived credentials and public metadata used by the web UI to open Google Picker.
/// Never contains the OAuth refresh token or client secret.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CloudPickerSession {
    pub access_token: String,
    pub expires_in_secs: u64,
    pub client_id: Option<String>,
    pub app_id: Option<String>,
    pub api_key: String,
}
