use std::sync::Arc;

use crate::data::model::console_id::ConsoleId;
use crate::data::model::game::Game;
use crate::data::repo::game_repository::GameRepository;
use crate::data::repo::repo_error::RepoError;
use crate::data::repo::settings_repository::SettingsRepository;
use crate::engine::storage::storage_scope::StorageScope;

/// The games of the active storage mode. Use it wherever a game is listed, counted or chosen by its
/// id: `GameRepository` also has the games of the other modes, which must look as if they did not
/// exist.
pub struct ActiveGames {
    game_repo: Arc<dyn GameRepository>,
    settings_repo: Arc<dyn SettingsRepository>,
}

impl ActiveGames {
    pub fn new(
        game_repo: Arc<dyn GameRepository>,
        settings_repo: Arc<dyn SettingsRepository>,
    ) -> Self {
        Self {
            game_repo,
            settings_repo,
        }
    }

    pub async fn scope(&self) -> Result<StorageScope, RepoError> {
        let settings = self.settings_repo.get_settings().await?;
        Ok(StorageScope::active(&settings.cloud))
    }

    pub async fn list(
        &self,
        console: Option<ConsoleId>,
        status_filter: Option<&str>,
        query: Option<&str>,
        sort: Option<&str>,
    ) -> Result<Vec<Game>, RepoError> {
        let scope = self.scope().await?;
        let mut games = self
            .game_repo
            .list(console, status_filter, query, sort)
            .await?;
        games.retain(|game| scope.contains(game));
        Ok(games)
    }

    /// `RepoError::GameNotFound` if the game does not exist or belongs to another storage mode.
    pub async fn require(&self, id: &str) -> Result<Game, RepoError> {
        let scope = self.scope().await?;
        self.game_repo
            .find_by_id(id)
            .await?
            .filter(|game| scope.contains(game))
            .ok_or_else(|| RepoError::GameNotFound(format!("game '{}' not found", id)))
    }
}
