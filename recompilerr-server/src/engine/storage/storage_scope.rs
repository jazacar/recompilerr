use uuid::Uuid;

use crate::data::model::cloud_config::CloudConfig;
use crate::data::model::cloud_provider_id::CloudProviderId;
use crate::data::model::game::Game;
use crate::data::model::storage_backend_mode::StorageBackendMode;
use crate::engine::cloud::cloud_path::{format_cloud_uri, parse_cloud_uri};

/// Where a game is stored, and which games the server shows: only those of the active scope exist
/// for its clients and for the scheduler. This is the only place that decides it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StorageScope {
    #[default]
    Local,
    /// A provider that can only have one account at a time
    Cloud(CloudProviderId),
    /// A WebDAV storage, by its `storage-id`
    Webdav(Uuid),
}

impl StorageScope {
    /// The scope of a game is the one of its ROM. Its builds are stored in the same place.
    pub fn of(game: &Game) -> Self {
        game.rom_path.as_deref().map_or(Self::Local, Self::of_file)
    }

    /// The scope of a ROM or a build, from its path or its `cloud://` URI.
    pub fn of_file(path: &str) -> Self {
        match parse_cloud_uri(path) {
            Some((provider, file)) => {
                let storage = file.split('/').next().and_then(|id| Uuid::parse_str(id).ok());
                Self::of_provider(provider, storage)
            }
            None => Self::Local,
        }
    }

    /// The scope that the settings select.
    pub fn active(cloud: &CloudConfig) -> Self {
        match cloud.storage_backend {
            StorageBackendMode::Local => Self::Local,
            StorageBackendMode::Cloud => Self::connected(cloud),
        }
    }

    /// The scope of the active provider, also while the server shows the games of the local disk.
    pub fn connected(cloud: &CloudConfig) -> Self {
        let storage = cloud.webdav.as_ref().map(|webdav| webdav.storage_id);
        Self::of_provider(cloud.active_provider, storage)
    }

    /// How the URI of all its files starts, if it is in the cloud.
    pub fn uri_prefix(self) -> Option<String> {
        match self {
            Self::Local => None,
            Self::Cloud(provider) => Some(format_cloud_uri(provider, "")),
            Self::Webdav(storage_id) => {
                Some(format_cloud_uri(CloudProviderId::Webdav, &format!("{storage_id}/")))
            }
        }
    }

    /// `webdav_storage` only matters for WebDAV. Without it, the scope has no games.
    pub fn of_provider(provider: CloudProviderId, webdav_storage: Option<Uuid>) -> Self {
        match (provider, webdav_storage) {
            (CloudProviderId::Webdav, Some(storage_id)) => Self::Webdav(storage_id),
            _ => Self::Cloud(provider),
        }
    }

    pub fn contains(self, game: &Game) -> bool {
        Self::of(game) == self
    }

    pub fn cloud_provider(self) -> Option<CloudProviderId> {
        match self {
            Self::Local => None,
            Self::Cloud(provider) => Some(provider),
            Self::Webdav(_) => Some(CloudProviderId::Webdav),
        }
    }

    pub fn webdav_storage(self) -> Option<Uuid> {
        match self {
            Self::Webdav(storage_id) => Some(storage_id),
            Self::Local | Self::Cloud(_) => None,
        }
    }
}
