use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// What happens to the repository and the compiled objects of a game after a build.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum BuildCacheMode {
    /// They stay while there is space, so the next build of the game is much faster.
    #[default]
    Automatic,
    /// They are deleted when the build ends, so every build starts from zero.
    Minimal,
}
