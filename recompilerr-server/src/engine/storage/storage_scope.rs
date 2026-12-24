use crate::data::model::cloud_config::CloudConfig;
use crate::data::model::cloud_provider_id::CloudProviderId;
use crate::data::model::game::Game;
use crate::data::model::storage_backend_mode::StorageBackendMode;
use crate::engine::cloud::cloud_path::parse_cloud_uri;

/// Where a game is stored, and which games the server shows: only those of the active scope exist
/// for its clients and for the scheduler. This is the only place that decides it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StorageScope {
    #[default]
    Local,
    Cloud(CloudProviderId),
}

impl StorageScope {
    /// The scope of a game is the one of its ROM. Its builds are stored in the same place.
    pub fn of(game: &Game) -> Self {
        match game.rom_path.as_deref().and_then(parse_cloud_uri) {
            Some((provider, _)) => Self::Cloud(provider),
            None => Self::Local,
        }
    }

    /// The scope that the settings select.
    pub fn active(cloud: &CloudConfig) -> Self {
        Self::from_mode(cloud.storage_backend, cloud.active_provider)
    }

    pub fn from_mode(mode: StorageBackendMode, provider: CloudProviderId) -> Self {
        match mode {
            StorageBackendMode::Local => Self::Local,
            StorageBackendMode::Cloud => Self::Cloud(provider),
        }
    }

    pub fn contains(self, game: &Game) -> bool {
        Self::of(game) == self
    }

    pub fn cloud_provider(self) -> Option<CloudProviderId> {
        match self {
            Self::Local => None,
            Self::Cloud(provider) => Some(provider),
        }
    }
}
