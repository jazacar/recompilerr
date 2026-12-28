use std::collections::HashMap;
use std::sync::Mutex;

use async_trait::async_trait;

use crate::data::model::game_disk_usage::GameDiskUsage;
use crate::data::repo::disk_usage_repository::DiskUsageRepository;
use crate::data::repo::repo_error::RepoError;

/// Used by `AppState::from_parts` and tests.
#[derive(Default)]
pub struct InMemoryDiskUsageRepository {
    entries: Mutex<HashMap<String, GameDiskUsage>>,
}

#[async_trait]
impl DiskUsageRepository for InMemoryDiskUsageRepository {
    async fn find(&self, game_id: &str) -> Result<Option<GameDiskUsage>, RepoError> {
        Ok(self.entries.lock().unwrap().get(game_id).cloned())
    }

    async fn list(&self) -> Result<Vec<GameDiskUsage>, RepoError> {
        Ok(self.entries.lock().unwrap().values().cloned().collect())
    }

    async fn save(&self, usage: &GameDiskUsage) -> Result<(), RepoError> {
        self.entries.lock().unwrap().insert(usage.game_id.clone(), usage.clone());
        Ok(())
    }
}
