//! The keys that the builds of a job get.

use std::path::{Path, PathBuf};

use crate::engine::console::build_keys::copy_build_keys;
use crate::engine::console::console_registry::ConsoleRegistry;
use crate::engine::scheduler::job_game::JobGame;
use crate::engine::scheduler::recomp_scheduler::RecompScheduler;

const MAX_NAMES: usize = 20;

impl RecompScheduler {
    /// Copies the keys of the console of a game to a new folder in `job_dir`. Returns it, and the names
    /// of the keys that are not in the copy. `None` if the console has no keys.
    pub(super) async fn copy_keys(
        &self,
        game: &JobGame,
        job_dir: &Path,
    ) -> Result<Option<(PathBuf, Vec<String>)>, String> {
        let keys_dir = self.config.keys_dir().join(game.console_id.as_str());
        let (copy, console_id) = (job_dir.join("keys"), game.console_id);
        tokio::task::spawn_blocking(move || {
            let Some(adapter) = ConsoleRegistry::new_default().get(console_id) else {
                return Ok(None);
            };
            if !keys_dir.exists() {
                return Ok(None);
            }
            let left_out = copy_build_keys(&keys_dir, &copy, adapter.as_ref())?;
            Ok(Some((copy, left_out)))
        })
        .await
        .map_err(|e| format!("copying the keys failed: {}", e))?
    }
}

/// The line for the log of a job. It only has names.
pub(super) fn left_out_note(names: &[String]) -> Option<String> {
    if names.is_empty() {
        return None;
    }
    let mut shown = names[..names.len().min(MAX_NAMES)].join(", ");
    if names.len() > MAX_NAMES {
        shown += &format!(" and {} more", names.len() - MAX_NAMES);
    }
    Some(format!(
        "[Scheduler] The build gets a copy of the console keys without {} line(s) whose value is not hexadecimal or has the wrong length, because some tools stop at them: {}. The uploaded files did not change.",
        names.len(),
        shown
    ))
}
