use std::collections::HashMap;
use std::sync::Mutex;

use async_trait::async_trait;
use recompilerr_server::data::model::console_id::ConsoleId;
use recompilerr_server::data::model::game::Game;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::repo::game_repository::GameRepository;
use recompilerr_server::data::repo::repo_error::RepoError;

#[derive(Default)]
pub struct FakeGameRepository {
    games: Mutex<HashMap<String, Game>>,
}

#[allow(dead_code)]
impl FakeGameRepository {
    pub fn new() -> Self {
        Self::default()
    }
}

#[async_trait]
impl GameRepository for FakeGameRepository {
    async fn list(
        &self,
        console: Option<ConsoleId>,
        status_filter: Option<&str>,
        query: Option<&str>,
        sort: Option<&str>,
    ) -> Result<Vec<Game>, RepoError> {
        let mut out: Vec<Game> = self
            .games
            .lock()
            .unwrap()
            .values()
            .filter(|g| console.map(|c| g.console_id == c).unwrap_or(true))
            .cloned()
            .collect();

        if let Some(st) = status_filter.map(str::trim).filter(|s| !s.is_empty() && *s != "all") {
            let low = st.to_lowercase();
            out.retain(|g| match low.as_str() {
                "working" => g.status.is_working(),
                _ => GameStatus::from_filter_value(&low)
                    .map(|target| g.status == target)
                    .unwrap_or(true),
            });
        }

        if let Some(q) = query.map(str::trim).filter(|s| !s.is_empty()) {
            let ql = q.to_lowercase();
            out.retain(|g| {
                g.title.to_lowercase().contains(&ql) || g.title_id.to_lowercase().contains(&ql)
            });
        }

        match sort.unwrap_or("updated") {
            "alpha" => out.sort_by(|a, b| a.title.cmp(&b.title)),
            "status" => out.sort_by_key(|g| g.status.sort_rank()),
            _ => out.sort_by(|a, b| b.updated_at.cmp(&a.updated_at)),
        }

        Ok(out)
    }

    async fn find_by_id(&self, id: &str) -> Result<Option<Game>, RepoError> {
        Ok(self.games.lock().unwrap().get(id).cloned())
    }

    async fn count_by_console(&self, console: ConsoleId) -> Result<usize, RepoError> {
        Ok(self
            .games
            .lock()
            .unwrap()
            .values()
            .filter(|g| g.console_id == console)
            .count())
    }

    async fn upsert(&self, game: &Game) -> Result<Game, RepoError> {
        self.games
            .lock()
            .unwrap()
            .insert(game.id.clone(), game.clone());
        Ok(game.clone())
    }

    async fn delete(&self, id: &str) -> Result<bool, RepoError> {
        Ok(self.games.lock().unwrap().remove(id).is_some())
    }
}
