use async_trait::async_trait;

use crate::data::model::user::User;
use crate::data::repo::repo_error::RepoError;

#[async_trait]
pub trait UserRepository: Send + Sync {
    async fn count(&self) -> Result<i64, RepoError>;
    async fn list(&self) -> Result<Vec<User>, RepoError>;
    async fn find_by_id(&self, id: &str) -> Result<Option<User>, RepoError>;
    async fn find_by_username(&self, username: &str) -> Result<Option<User>, RepoError>;
    async fn create(&self, user: &User) -> Result<User, RepoError>;
    async fn update(&self, user: &User) -> Result<User, RepoError>;
    async fn update_last_login(&self, id: &str, timestamp: &str) -> Result<(), RepoError>;
    async fn delete(&self, id: &str) -> Result<bool, RepoError>;
}
