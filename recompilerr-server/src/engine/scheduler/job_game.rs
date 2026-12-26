use std::ops::{Deref, DerefMut};

use crate::data::model::game::Game;
use crate::data::model::job_log::JobLog;

/// The game that a job works on: a copy with the changes of the job, which others can edit in the
/// database meanwhile. Add log lines with `log`, so that they are stored without losing theirs.
#[derive(Clone)]
pub struct JobGame {
    game: Game,
    /// Lines that are in `game` but not in the database yet
    unsaved_logs: Vec<JobLog>,
    /// True when the job changed `repo`, `strategy`, or `candidates` (e.g. candidate fallback).
    project_dirty: bool,
}

impl JobGame {
    pub fn new(game: Game) -> Self {
        Self {
            game,
            unsaved_logs: Vec::new(),
            project_dirty: false,
        }
    }

    pub fn mark_project_dirty(&mut self) {
        self.project_dirty = true;
    }

    pub fn log(&mut self, level: &str, msg: impl Into<String>) {
        self.add_logs([JobLog::now(level, msg)]);
    }

    pub fn add_logs(&mut self, lines: impl IntoIterator<Item = JobLog>) {
        for line in lines {
            JobLog::append_capped(&mut self.game.logs, [line.clone()]);
            JobLog::append_capped(&mut self.unsaved_logs, [line]);
        }
    }

    /// Replaces the copy with a newer one from the database, which lacks the unsaved lines.
    pub fn reload(&mut self, stored: Game) {
        self.game = stored;
        JobLog::append_capped(&mut self.game.logs, self.unsaved_logs.iter().cloned());
    }

    /// Replaces the copy with the game that `apply_to` changed and that is now stored.
    pub fn saved(&mut self, stored: Game) {
        self.game = stored;
        self.unsaved_logs.clear();
        self.project_dirty = false;
    }

    /// Changes only what a build owns.
    pub fn apply_to(&self, stored: &mut Game) {
        let game = &self.game;
        stored.status = game.status;
        stored.progress = game.progress;
        stored.progress_label = game.progress_label.clone();
        stored.phase_index = game.phase_index;
        stored.queue_position = game.queue_position;
        stored.stalled_since = game.stalled_since.clone();
        stored.build_activity = game.build_activity.clone();
        stored.has_build = game.has_build;
        stored.latest_build_size_bytes = game.latest_build_size_bytes;
        stored.latest_build_at = game.latest_build_at.clone();
        stored.os_ready = game.os_ready.clone();
        stored.update_summary = game.update_summary.clone();
        stored.error_diagnosis = game.error_diagnosis.clone();
        if self.project_dirty {
            stored.repo = game.repo.clone();
            stored.strategy = game.strategy.clone();
            stored.candidates = game.candidates.clone();
            stored.platform_repos = game.platform_repos.clone();
        }
        JobLog::append_capped(&mut stored.logs, self.unsaved_logs.iter().cloned());
    }
}

impl Deref for JobGame {
    type Target = Game;

    fn deref(&self) -> &Game {
        &self.game
    }
}

impl DerefMut for JobGame {
    fn deref_mut(&mut self) -> &mut Game {
        &mut self.game
    }
}
