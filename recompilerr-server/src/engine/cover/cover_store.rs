use std::path::Path;

use chrono::Utc;
use uuid::Uuid;

use crate::data::model::coded_error::CodedError;
use crate::data::model::game::Game;
use crate::data::repo::game_repository::GameRepository;

/// Result of `save_cover`, with the stored game.
pub enum CoverSave {
    Saved(Game),
    /// The game has a cover already, and it was not to be overwritten
    Kept(Game),
    NoGame,
}

/// Writes a cover to a new file, points the game to it and deletes the file that it replaces.
/// Without `overwrite_existing`, keeps the cover that the game may have got meanwhile.
pub async fn save_cover(
    game_repo: &dyn GameRepository,
    covers_dir: &Path,
    game_id: &str,
    ext: &str,
    bytes: &[u8],
    overwrite_existing: bool,
) -> Result<CoverSave, CodedError> {
    std::fs::create_dir_all(covers_dir)
        .map_err(|e| CodedError::internal(format!("failed to create covers dir: {}", e)))?;
    // A name of its own, so that the file of the current cover stays intact until it is replaced
    let path = covers_dir.join(format!("{}-{}.{}", game_id, Uuid::new_v4().simple(), ext));
    if let Err(e) = std::fs::write(&path, bytes) {
        remove_cover_file(path.to_str());
        return Err(CodedError::internal(format!("failed to write cover image: {}", e)));
    }

    let new_path = path.to_string_lossy().to_string();
    let mut replaced = None;
    let mut saved = false;
    let result = game_repo
        .update(game_id, &mut |game| {
            if !overwrite_existing && has_cover_file(game) {
                return false;
            }
            replaced = game.cover_path.replace(new_path.clone());
            saved = true;
            true
        })
        .await;
    if !saved || !matches!(result, Ok(Some(_))) {
        remove_cover_file(Some(&new_path));
    }
    let Some(mut game) = result? else {
        return Ok(CoverSave::NoGame);
    };
    if !saved {
        return Ok(CoverSave::Kept(game));
    }
    remove_cover_file(replaced.as_deref());
    // Another URL, or browsers would show the old cover from their cache
    let version = Utc::now().timestamp();
    game.cover_url = Some(format!("/api/v1/games/{}/cover?v={}", game.id, version));
    Ok(CoverSave::Saved(game))
}

pub fn has_cover_file(game: &Game) -> bool {
    game.cover_path
        .as_deref()
        .is_some_and(|p| !p.trim().is_empty() && Path::new(p).exists())
}

/// Call it once no game points to the file.
pub fn remove_cover_file(path: Option<&str>) {
    if let Some(path) = path {
        let _ = std::fs::remove_file(path);
    }
}
