use chrono::{DateTime, Utc};

use crate::engine::cloud::webdav::account_path::AccountPath;

/// What a WebDAV server says about one of its files or folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteEntry {
    pub path: AccountPath,
    pub is_folder: bool,
    /// `None` for a folder, or if the server does not say it
    pub size_bytes: Option<u64>,
    pub etag: Option<String>,
    pub modified_at: Option<DateTime<Utc>>,
}
