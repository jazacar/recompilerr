use async_trait::async_trait;

use crate::data::model::build_progress_update::BuildProgressUpdate;
use crate::data::model::console_id::ConsoleId;
use crate::data::model::game::Game;
use crate::data::model::gpu_vendor::GpuVendor;
use crate::data::model::recomp_job::RecompJob;
use crate::data::model::target_os::TargetOs;
use crate::data::repo::repo_error::RepoError;

/// Changes the fields that its owner may change, and returns false to save nothing.
pub type GameChange<'a> = dyn FnMut(&mut Game) -> bool + Send + 'a;

/// Stores the games of every storage mode. `ActiveGames` has only those of the active one.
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
    /// Stores a new game in one atomic step. Returns `None`, and changes nothing, if another game has
    /// its ID.
    async fn create(&self, game: &Game) -> Result<Option<Game>, RepoError>;
    /// Stores a whole game, also over the one that has its ID. Only for sample data: use `create` for
    /// a new game, and `update` to change one, or this would undo what others changed since it was
    /// read, or bring it back after its deletion.
    async fn upsert(&self, game: &Game) -> Result<Game, RepoError>;
    /// Runs `change` on the stored game and saves the result (and `updated_at`) in one atomic step.
    /// Returns the stored game, or `None` if it does not exist.
    async fn update(
        &self,
        id: &str,
        change: &mut GameChange<'_>,
    ) -> Result<Option<Game>, RepoError>;
    /// Deletes a build of a game in one atomic step with `change`, which gets the game without it. If it
    /// was the current one of its platform, the newest one that is left takes its place. Returns `None`,
    /// and changes nothing, if the game does not have that build. Its file stays.
    async fn delete_build(
        &self,
        id: &str,
        build_id: &str,
        change: &mut GameChange<'_>,
    ) -> Result<Option<Game>, RepoError>;
    /// Applies `Game::apply_build_progress` to the stored game in one atomic step, without touching
    /// any other field. Returns false, and stores nothing, if the game no longer exists.
    async fn append_build_progress(
        &self,
        id: &str,
        update: &BuildProgressUpdate,
    ) -> Result<bool, RepoError>;
    /// Deletes a game and returns it as it was at that moment, without its builds. Returns `None`
    /// if it does not exist.
    async fn delete(&self, id: &str) -> Result<Option<Game>, RepoError>;
    /// Whether a game has this ROM.
    async fn uses_rom(&self, rom_path: &str) -> Result<bool, RepoError>;
    /// The games with a ROM or a build below this URI that has the ZIP password.
    async fn count_encrypted_games(&self, uri_prefix: &str) -> Result<u64, RepoError>;

    /// Pending build jobs, in queue order.
    async fn list_jobs(&self) -> Result<Vec<RecompJob>, RepoError>;
    /// Stores a requested job with its interruptions at zero. It replaces the one that the game
    /// has, but keeps its place.
    async fn save_job(
        &self,
        game_id: &str,
        force: bool,
        targets: Option<&[TargetOs]>,
        gpu_vendor: Option<GpuVendor>,
        requested_by_user_id: Option<&str>,
    ) -> Result<(), RepoError>;
    async fn mark_job_started(&self, game_id: &str) -> Result<(), RepoError>;
    async fn delete_job(&self, game_id: &str) -> Result<(), RepoError>;
}
