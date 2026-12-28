use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::util::secret::Secret;

/// The WebDAV storage of the settings. It stays when it is disconnected, without the password.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct WebdavConfig {
    pub url: String,
    pub username: String,
    /// Path of the folder of Recompilerr in the account
    pub root_folder: String,
    /// The content of its `.recompilerr/storage-id` file, which every reference to a file has
    #[schema(value_type = String)]
    pub storage_id: Uuid,
    /// PEM text of the authority that signed the certificate of the server, if it is not a public one
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(required = false)]
    pub ca_certificate: Option<String>,
    /// Whether new files are stored with the ZIP password. The ones that are there do not change
    #[serde(default)]
    pub encrypt_files: bool,
    /// Stored apart, and never in an answer of the API. `None` if it is disconnected.
    #[serde(skip)]
    #[schema(ignore)]
    pub password: Option<Secret>,
}

impl WebdavConfig {
    /// How the clients name the account, such as `user@cloud.example.com`.
    pub fn account_name(&self) -> String {
        let host = reqwest::Url::parse(&self.url).ok();
        let host = host.as_ref().and_then(|url| url.host_str()).unwrap_or_default();
        format!("{}@{host}", self.username)
    }

    /// Without encryption, whoever is in the network of the server can read the password.
    pub fn is_insecure_http(&self) -> bool {
        self.url.starts_with("http://")
    }
}
