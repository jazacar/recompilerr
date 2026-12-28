use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Address of one file, which a browser can open without the session for a short time.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DownloadLink {
    /// Relative to the address of the server
    pub url: String,
    /// Time to start the download. One that has started goes on until its end.
    pub expires_in_secs: u64,
}
