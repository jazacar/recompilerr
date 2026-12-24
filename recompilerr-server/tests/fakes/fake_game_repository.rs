use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use recompilerr_server::data::model::build_progress_update::BuildProgressUpdate;
use recompilerr_server::data::model::console_id::ConsoleId;
use recompilerr_server::data::model::game::Game;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::model::recomp_job::RecompJob;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::data::repo::game_repository::GameRepository;
use recompilerr_server::data::repo::repo_error::RepoError;
use tokio::sync::Semaphore;

#[derive(Default)]
pub struct FakeGameRepository {
    games: Mutex<HashMap<String, Game>>,
    /// Calls to `append_build_progress`, failed ones included
    pub progress_writes: AtomicUsize,
    /// Makes every `append_build_progress` fail as with a locked database
    pub progress_busy: AtomicBool,
    /// Makes this many saves of a finished build fail as with a locked database
    pub busy_final_saves: AtomicUsize,
    /// Makes every save of a finished build fail with an error that is not worth retrying
    pub final_saves_broken: AtomicBool,
    /// Makes every `find_by_id` fail as with a locked database
    pub reads_busy: AtomicBool,
    failing_upserts: Mutex<u32>,
    /// When set, saving a game as `searching` waits for one permit
    pub searching_gate: Mutex<Option<Arc<Semaphore>>>,
    /// When set, `update_build_state` waits for one permit to save a game as `recompiling`
    pub recompiling_gate: Mutex<Option<Arc<Semaphore>>>,
    /// Saves that got to that gate
    pub paused_saves: AtomicUsize,
    /// Statuses stored by `update_build_state`, in order
    pub saved_statuses: Mutex<Vec<GameStatus>>,
    jobs: Mutex<Vec<RecompJob>>,
}

#[allow(dead_code)]
impl FakeGameRepository {
    pub fn new() -> Self {
        Self::default()
    }

    /// The next `count` calls to `upsert` fail, like a locked database.
    pub fn fail_next_upserts(&self, count: u32) {
        *self.failing_upserts.lock().unwrap() = count;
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
        if self.reads_busy.load(Ordering::SeqCst) {
            return Err(RepoError::Busy("database is locked".to_string()));
        }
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
        let gate = self.searching_gate.lock().unwrap().clone();
        if let (Some(gate), GameStatus::Searching) = (gate, game.status) {
            gate.acquire().await.unwrap().forget();
        }
        {
            let mut failing = self.failing_upserts.lock().unwrap();
            if *failing > 0 {
                *failing -= 1;
                return Err(RepoError::Database("database is locked".to_string()));
            }
        }
        self.games
            .lock()
            .unwrap()
            .insert(game.id.clone(), game.clone());
        Ok(game.clone())
    }

    async fn update_build_state(&self, game: &Game) -> Result<Option<Game>, RepoError> {
        if matches!(game.status, GameStatus::Ready | GameStatus::Failed)
            && self
                .busy_final_saves
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                .is_ok()
        {
            return Err(RepoError::Busy("database is locked".to_string()));
        }
        if matches!(game.status, GameStatus::Ready | GameStatus::Failed)
            && self.final_saves_broken.load(Ordering::SeqCst)
        {
            return Err(RepoError::Database("disk I/O error".to_string()));
        }
        let gate = self.recompiling_gate.lock().unwrap().clone();
        if let (Some(gate), GameStatus::Recompiling) = (gate, game.status) {
            self.paused_saves.fetch_add(1, Ordering::SeqCst);
            gate.acquire().await.unwrap().forget();
        }
        self.saved_statuses.lock().unwrap().push(game.status);
        let mut games = self.games.lock().unwrap();
        let Some(stored) = games.get_mut(&game.id) else {
            return Ok(None);
        };
        *stored = Game {
            title: stored.title.clone(),
            initials: stored.initials.clone(),
            title_id: stored.title_id.clone(),
            cover_url: stored.cover_url.clone(),
            cover_path: stored.cover_path.clone(),
            rom_path: stored.rom_path.clone(),
            rom_file_name: stored.rom_file_name.clone(),
            rom_size_bytes: stored.rom_size_bytes,
            repo: stored.repo.clone(),
            strategy: stored.strategy.clone(),
            improvements: stored.improvements.clone(),
            ..game.clone()
        };
        Ok(Some(stored.clone()))
    }

    async fn append_build_progress(
        &self,
        id: &str,
        update: &BuildProgressUpdate,
    ) -> Result<bool, RepoError> {
        self.progress_writes.fetch_add(1, Ordering::SeqCst);
        if self.progress_busy.load(Ordering::SeqCst) {
            return Err(RepoError::Busy("database is locked".to_string()));
        }
        let mut games = self.games.lock().unwrap();
        let game = games.get_mut(id);
        let exists = game.is_some();
        if let Some(game) = game {
            game.apply_build_progress(update);
        }
        Ok(exists)
    }

    async fn delete(&self, id: &str) -> Result<bool, RepoError> {
        Ok(self.games.lock().unwrap().remove(id).is_some())
    }

    async fn list_jobs(&self) -> Result<Vec<RecompJob>, RepoError> {
        Ok(self.jobs.lock().unwrap().clone())
    }

    async fn save_job(
        &self,
        game_id: &str,
        force: bool,
        targets: Option<&[TargetOs]>,
    ) -> Result<(), RepoError> {
        let targets = targets.map(<[TargetOs]>::to_vec);
        let mut jobs = self.jobs.lock().unwrap();
        if let Some(job) = jobs.iter_mut().find(|j| j.game_id == game_id) {
            job.force = force;
            job.targets = targets;
            job.starts = 0;
        } else {
            jobs.push(RecompJob {
                game_id: game_id.to_string(),
                force,
                targets,
                starts: 0,
            });
        }
        Ok(())
    }

    async fn mark_job_started(&self, game_id: &str) -> Result<(), RepoError> {
        let mut jobs = self.jobs.lock().unwrap();
        if let Some(job) = jobs.iter_mut().find(|j| j.game_id == game_id) {
            job.starts += 1;
        }
        Ok(())
    }

    async fn delete_job(&self, game_id: &str) -> Result<(), RepoError> {
        self.jobs.lock().unwrap().retain(|j| j.game_id != game_id);
        Ok(())
    }
}
