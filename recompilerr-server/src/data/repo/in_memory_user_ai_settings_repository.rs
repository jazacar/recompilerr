use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use async_trait::async_trait;

use crate::data::model::ai_config::AiConfig;
use crate::data::repo::repo_error::RepoError;
use crate::data::repo::user_ai_settings_repository::UserAiSettingsRepository;

/// Lightweight in-memory fallback used by `AppState::from_parts` and unit tests.
#[derive(Default)]
pub struct InMemoryUserAiSettingsRepository {
    entries: Mutex<HashMap<String, AiConfig>>,
}

impl InMemoryUserAiSettingsRepository {
    pub fn new() -> Self {
        Self::default()
    }
}

#[async_trait]
impl UserAiSettingsRepository for InMemoryUserAiSettingsRepository {
    async fn get(&self, user_id: &str) -> Result<Option<AiConfig>, RepoError> {
        Ok(self.entries.lock().unwrap().get(user_id).cloned())
    }

    async fn save(&self, user_id: &str, ai: &AiConfig) -> Result<AiConfig, RepoError> {
        let mut normalized = ai.clone();
        normalized.refresh_masked_keys();
        self.entries
            .lock()
            .unwrap()
            .insert(user_id.to_string(), normalized.clone());
        Ok(normalized)
    }

    async fn delete(&self, user_id: &str) -> Result<bool, RepoError> {
        Ok(self.entries.lock().unwrap().remove(user_id).is_some())
    }

    async fn list_configured_user_ids(&self) -> Result<HashSet<String>, RepoError> {
        let map = self.entries.lock().unwrap();
        Ok(map
            .iter()
            .filter(|(_, cfg)| cfg.is_configured_for_jobs())
            .map(|(uid, _)| uid.clone())
            .collect())
    }
}
