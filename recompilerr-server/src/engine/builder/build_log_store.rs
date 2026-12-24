use std::path::PathBuf;

use chrono::{DateTime, NaiveDateTime, Utc};

use crate::data::model::build_artifact::BuildArtifact;
use crate::data::model::build_log_info::BuildLogInfo;
use crate::engine::builder::build_log::{BuildLog, MAX_PART_BYTES, PARTS};
use crate::util::app_logger;
use crate::util::secret_redactor::SecretRedactor;

const ID_FORMAT: &str = "%Y%m%dT%H%M%S%3fZ";
const MAX_LOGS_PER_GAME: usize = 10;

/// Complete build logs in `<dir>/<game>/<log>/`. The ID of a log is the time when its job started.
pub struct BuildLogStore {
    dir: PathBuf,
}

impl BuildLogStore {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// Starts a log and removes the oldest ones over the limit.
    pub fn create(&self, game_id: &str, redactor: SecretRedactor) -> BuildLog {
        for old in self.list(game_id).iter().skip(MAX_LOGS_PER_GAME - 1) {
            self.delete(game_id, &old.id);
        }
        let id = Utc::now().format(ID_FORMAT).to_string();
        BuildLog::create(&self.dir.join(game_id).join(id), redactor, MAX_PART_BYTES)
    }

    /// Newest first
    pub fn list(&self, game_id: &str) -> Vec<BuildLogInfo> {
        let entries = std::fs::read_dir(self.dir.join(game_id)).into_iter().flatten().flatten();
        let mut logs: Vec<BuildLogInfo> = entries
            .filter_map(|entry| {
                let id = entry.file_name().into_string().ok()?;
                let started_at = started_at(&id)?.to_rfc3339();
                let size_bytes = PARTS
                    .iter()
                    .filter_map(|part| std::fs::metadata(entry.path().join(part)).ok())
                    .map(|meta| meta.len())
                    .sum();
                Some(BuildLogInfo { id, started_at, size_bytes })
            })
            .collect();
        logs.sort_by(|a, b| b.id.cmp(&a.id));
        logs
    }

    /// Files of a log in reading order. Empty if there is no such log.
    pub fn files(&self, game_id: &str, log_id: &str) -> Vec<PathBuf> {
        // An ID that is a time cannot leave the folder
        if started_at(log_id).is_none() {
            return Vec::new();
        }
        let dir = self.dir.join(game_id).join(log_id);
        PARTS.iter().map(|part| dir.join(part)).filter(|path| path.is_file()).collect()
    }

    /// Removes the logs of builds that are not kept any more: those whose job ended (because the
    /// next one started) before the oldest remaining build was created.
    pub fn delete_older_than_builds(&self, game_id: &str, remaining: &[BuildArtifact]) {
        let oldest = remaining
            .iter()
            .filter_map(|build| DateTime::parse_from_rfc3339(&build.created_at).ok())
            .min();
        let Some(oldest) = oldest else {
            return;
        };
        for pair in self.list(game_id).windows(2) {
            let [next, log] = pair else { continue };
            if started_at(&next.id).is_some_and(|next_start| next_start < oldest) {
                self.delete(game_id, &log.id);
            }
        }
    }

    pub fn delete_game(&self, game_id: &str) {
        self.remove_dir(self.dir.join(game_id));
    }

    fn delete(&self, game_id: &str, log_id: &str) {
        self.remove_dir(self.dir.join(game_id).join(log_id));
    }

    fn remove_dir(&self, dir: PathBuf) {
        match std::fs::remove_dir_all(&dir) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => app_logger::warn(
                "BuildLogStore::remove_dir",
                &format!("could not remove {:?}: {}", dir, err),
            ),
            _ => {}
        }
    }
}

fn started_at(log_id: &str) -> Option<DateTime<Utc>> {
    let time = NaiveDateTime::parse_from_str(log_id, ID_FORMAT).ok()?.and_utc();
    // The parser accepts other spellings of the same time
    (time.format(ID_FORMAT).to_string() == log_id).then_some(time)
}
