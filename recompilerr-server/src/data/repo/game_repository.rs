use async_trait::async_trait;

use crate::data::model::console_id::ConsoleId;
use crate::data::model::game::Game;
use crate::data::repo::repo_error::RepoError;

#[async_trait]
pub trait GameRepository: Send + Sync {
    async fn list(
        &self,
        console: Option<ConsoleId>,
        status_filter: Option<&str>,
        query: Option<&str>,
        sort: Option<&str>,
    ) -> Result<Vec<Game>, RepoError>;
    async fn find_by_id(&self, id: &str) -> Result<Option<Game>, RepoError>;
    async fn count_by_console(&self, console: ConsoleId) -> Result<usize, RepoError>;
    async fn upsert(&self, game: &Game) -> Result<Game, RepoError>;
    async fn delete(&self, id: &str) -> Result<bool, RepoError>;
}
