use std::collections::HashMap;
use std::sync::Mutex;

use async_trait::async_trait;

use crate::data::model::api_token::ApiToken;
use crate::data::repo::api_token_repository::ApiTokenRepository;
use crate::data::repo::repo_error::RepoError;

/// Lightweight in-memory fallback used by `AppState::from_parts` when no SQLite pool is wired.
#[derive(Default)]
pub struct InMemoryApiTokenRepository {
    tokens: Mutex<HashMap<String, ApiToken>>,
}

impl InMemoryApiTokenRepository {
    pub fn new() -> Self {
        Self::default()
    }
}

#[async_trait]
impl ApiTokenRepository for InMemoryApiTokenRepository {
    async fn list_active(&self) -> Result<Vec<ApiToken>, RepoError> {
        let mut out: Vec<ApiToken> = self
            .tokens
            .lock()
            .unwrap()
            .values()
            .filter(|t| t.revoked_at.is_none())
            .cloned()
            .collect();
        out.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        Ok(out)
    }

    async fn find_active_by_hash(&self, token_hash: &str) -> Result<Option<ApiToken>, RepoError> {
        Ok(self
            .tokens
            .lock()
            .unwrap()
            .values()
            .find(|t| t.revoked_at.is_none() && t.token_hash == token_hash)
            .cloned())
    }

    async fn create(&self, token: &ApiToken) -> Result<ApiToken, RepoError> {
        self.tokens
            .lock()
            .unwrap()
            .insert(token.id.clone(), token.clone());
        Ok(token.clone())
    }

    async fn touch_last_used(&self, id: &str, timestamp: &str) -> Result<(), RepoError> {
        if let Some(tok) = self.tokens.lock().unwrap().get_mut(id) {
            if tok.revoked_at.is_none() {
                tok.last_used_at = Some(timestamp.to_string());
            }
        }
        Ok(())
    }

    async fn revoke(&self, id: &str, revoked_at: &str) -> Result<bool, RepoError> {
        let mut map = self.tokens.lock().unwrap();
        if let Some(tok) = map.get_mut(id) {
            if tok.revoked_at.is_none() {
                tok.revoked_at = Some(revoked_at.to_string());
                return Ok(true);
            }
        }
        Ok(false)
    }

    async fn revoke_by_user(&self, user_id: &str, revoked_at: &str) -> Result<u64, RepoError> {
        let mut map = self.tokens.lock().unwrap();
        let mut count = 0;
        for tok in map.values_mut() {
            if tok.user_id == user_id && tok.revoked_at.is_none() {
                tok.revoked_at = Some(revoked_at.to_string());
                count += 1;
            }
        }
        Ok(count)
    }
}
