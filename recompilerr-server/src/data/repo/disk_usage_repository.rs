use async_trait::async_trait;

use crate::data::model::game_disk_usage::GameDiskUsage;
use crate::data::repo::repo_error::RepoError;

#[async_trait]
pub trait DiskUsageRepository: Send + Sync {
    async fn find(&self, game_id: &str) -> Result<Option<GameDiskUsage>, RepoError>;
    async fn list(&self) -> Result<Vec<GameDiskUsage>, RepoError>;
    /// Does nothing if the game no longer exists.
    async fn save(&self, usage: &GameDiskUsage) -> Result<(), RepoError>;
}
