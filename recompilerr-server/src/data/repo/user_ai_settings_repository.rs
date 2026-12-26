use std::collections::HashSet;

use async_trait::async_trait;

use crate::data::model::ai_config::AiConfig;
use crate::data::repo::repo_error::RepoError;

#[async_trait]
pub trait UserAiSettingsRepository: Send + Sync {
    async fn get(&self, user_id: &str) -> Result<Option<AiConfig>, RepoError>;
    async fn save(&self, user_id: &str, ai: &AiConfig) -> Result<AiConfig, RepoError>;
    async fn delete(&self, user_id: &str) -> Result<bool, RepoError>;
    async fn list_configured_user_ids(&self) -> Result<HashSet<String>, RepoError>;
}
