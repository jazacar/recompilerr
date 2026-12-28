use serde::Serialize;
use utoipa::ToSchema;

/// What the connection test of WebDAV does, in this order. The error of a test has the one that
/// failed in its `step` parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum WebdavTestStep {
    /// The address is of a WebDAV folder that the user can read
    Address,
    /// The folder of Recompilerr exists, or the client allows to create it
    RootFolder,
    CreateFolder,
    Upload,
    Stat,
    /// Every upload needs it. A proxy that adds HTTPS can break it alone
    Rename,
    List,
    /// Only a part of a file
    Read,
    Delete,
    /// The storage is the known one, or a new one
    StorageId,
}

impl WebdavTestStep {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Address => "address",
            Self::RootFolder => "root_folder",
            Self::CreateFolder => "create_folder",
            Self::Upload => "upload",
            Self::Stat => "stat",
            Self::Rename => "rename",
            Self::List => "list",
            Self::Read => "read",
            Self::Delete => "delete",
            Self::StorageId => "storage_id",
        }
    }
}
