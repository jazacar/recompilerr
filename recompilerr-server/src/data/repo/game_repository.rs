use async_trait::async_trait;

use crate::data::model::build_progress_update::BuildProgressUpdate;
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
    /// Stores only the fields that a build changes, so it never undoes an edit made meanwhile, and
    /// returns the stored game. Returns `None`, and stores nothing, if the game no longer exists.
    async fn update_build_state(&self, game: &Game) -> Result<Option<Game>, RepoError>;
    /// Applies `Game::apply_build_progress` to the stored game in one atomic step, without touching
    /// any other field. Returns false, and stores nothing, if the game no longer exists.
    async fn append_build_progress(
        &self,
        id: &str,
        update: &BuildProgressUpdate,
    ) -> Result<bool, RepoError>;
    async fn delete(&self, id: &str) -> Result<bool, RepoError>;
}
