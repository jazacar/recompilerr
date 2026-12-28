use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::data::model::game::Game;
use crate::data::model::sse_event::SseEvent;
use crate::data::repo::game_repository::GameRepository;
use crate::data::repo::repo_error::RepoError;
use crate::di::app_state::AppState;
use crate::engine::console::rom_intake::RomIntake;
use crate::util::app_logger;

/// The answer to a request that adds a ROM
#[derive(Debug, Serialize, ToSchema)]
pub struct NewGameResponse {
    #[serde(flatten)]
    pub game: Game,
    /// Why the console of the game can be wrong. `PATCH /api/v1/games/{id}` changes it
    pub console_warning: Option<String>,
}

impl From<Game> for NewGameResponse {
    fn from(game: Game) -> Self {
        Self { console_warning: RomIntake::warning_in(&game.logs), game }
    }
}

/// The first advice of a game that comes from the cloud
pub(super) const CLOUD_HINT: &str =
    "File verified from the cloud. Start an OpenCode scan to find a recompilation project.";

/// The ID that a new game can have now. IDs are unique among the games of every storage mode. Another
/// game can still take it before `save`, so use it only for names that stay right with another ID.
pub(super) async fn free_id(game_repo: &dyn GameRepository, title: &str) -> Result<String, RepoError> {
    let slug = Game::slugify(title);
    if game_repo.find_by_id(&slug).await?.is_none() {
        return Ok(slug);
    }
    Ok(another_id(&slug))
}

pub(super) fn another_id(slug: &str) -> String {
    format!("{slug}-{}", &Uuid::new_v4().simple().to_string()[..6])
}

/// Stores a new game, and never over another one: if its ID was taken meanwhile, it gets another.
/// After an error, `game` has the ID of the last attempt.
pub(super) async fn save(game_repo: &dyn GameRepository, game: &mut Game) -> Result<Game, RepoError> {
    loop {
        if let Some(created) = game_repo.create(game).await? {
            return Ok(created);
        }
        game.id = another_id(&Game::slugify(&game.title));
    }
}

/// Tells the clients about a game that is already in the database, and starts what comes next. It
/// returns the game as it is then.
///
/// Call it without `StorageEntry`: the discovery enters the storage gate.
pub(super) async fn announce(state: &AppState, game: Game, auto_recompile: bool) -> Game {
    let _ = state.sse_tx.send(SseEvent::GameUpdated(Box::new(game.clone())));
    state.scheduler.broadcast_server_status().await;
    state.cover_fetcher.spawn_fetch_if_missing(game.id.clone());
    if !auto_recompile {
        return game;
    }
    match state.scheduler.trigger_discovery(game.id.clone(), true).await {
        Ok(searching_game) => searching_game,
        Err(err) => {
            app_logger::warn(
                "new_game::announce",
                &format!("could not start the discovery of game={}: {}", game.id, err.message),
            );
            game
        }
    }
}
