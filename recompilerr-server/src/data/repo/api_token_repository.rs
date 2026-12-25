use async_trait::async_trait;

use crate::data::model::api_token::ApiToken;
use crate::data::repo::repo_error::RepoError;

#[async_trait]
pub trait ApiTokenRepository: Send + Sync {
    async fn list_active(&self) -> Result<Vec<ApiToken>, RepoError>;
    async fn find_active_by_hash(&self, token_hash: &str) -> Result<Option<ApiToken>, RepoError>;
    async fn create(&self, token: &ApiToken) -> Result<ApiToken, RepoError>;
    async fn touch_last_used(&self, id: &str, timestamp: &str) -> Result<(), RepoError>;
    async fn revoke(&self, id: &str, revoked_at: &str) -> Result<bool, RepoError>;
    async fn revoke_by_user(&self, user_id: &str, revoked_at: &str) -> Result<u64, RepoError>;
}
