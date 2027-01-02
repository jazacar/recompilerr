use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::Utc;
use recompilerr_server::data::model::build_progress_update::BuildProgressUpdate;
use recompilerr_server::data::model::console_id::ConsoleId;
use recompilerr_server::data::model::game::Game;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::model::gpu_vendor::GpuVendor;
use recompilerr_server::data::model::recomp_job::RecompJob;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::data::repo::game_repository::{GameChange, GameRepository};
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
    /// Makes every `update` fail as with a locked database
    pub updates_busy: AtomicBool,
    failing_updates: Mutex<u32>,
    /// When set, the next `update` waits for one permit before it does anything
    pub next_update_gate: Mutex<Option<Arc<Semaphore>>>,
    /// When set, an `update` that takes a game to `recompiling` waits for one permit, and then
    /// runs its change again
    pub recompiling_gate: Mutex<Option<Arc<Semaphore>>>,
    /// Updates that got to that gate
    pub paused_saves: AtomicUsize,
    /// Statuses stored by `update`, in order
    pub saved_statuses: Mutex<Vec<GameStatus>>,
    jobs: Mutex<Vec<RecompJob>>,
}

#[allow(dead_code)]
impl FakeGameRepository {
    pub fn new() -> Self {
        Self::default()
    }

    /// The next `count` calls to `update` fail, like a locked database.
    pub fn fail_next_updates(&self, count: u32) {
        *self.failing_updates.lock().unwrap() = count;
    }

    fn check_failures(&self, game: &Game) -> Result<(), RepoError> {
        if self.updates_busy.load(Ordering::SeqCst) {
            return Err(RepoError::Busy("database is locked".to_string()));
        }
        let mut failing = self.failing_updates.lock().unwrap();
        if *failing > 0 {
            *failing -= 1;
            return Err(RepoError::Database("database is locked".to_string()));
        }
        if !matches!(game.status, GameStatus::Ready | GameStatus::Failed) {
            return Ok(());
        }
        let busy = &self.busy_final_saves;
        if busy
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_ok()
        {
            return Err(RepoError::Busy("database is locked".to_string()));
        }
        if self.final_saves_broken.load(Ordering::SeqCst) {
            return Err(RepoError::Database("disk I/O error".to_string()));
        }
        Ok(())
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

    async fn create(&self, game: &Game) -> Result<Option<Game>, RepoError> {
        let mut games = self.games.lock().unwrap();
        if games.contains_key(&game.id) {
            return Ok(None);
        }
        games.insert(game.id.clone(), game.clone());
        Ok(Some(game.clone()))
    }

    async fn upsert(&self, game: &Game) -> Result<Game, RepoError> {
        self.games
            .lock()
            .unwrap()
            .insert(game.id.clone(), game.clone());
        Ok(game.clone())
    }

    async fn update(
        &self,
        id: &str,
        change: &mut GameChange<'_>,
    ) -> Result<Option<Game>, RepoError> {
        let gate = self.next_update_gate.lock().unwrap().take();
        if let Some(gate) = gate {
            gate.acquire().await.unwrap().forget();
        }
        let gate = self.recompiling_gate.lock().unwrap().clone();
        let stored = self.games.lock().unwrap().get(id).cloned();
        if let (Some(gate), Some(mut game)) = (gate, stored) {
            let before = game.status;
            let is_saved = change(&mut game);
            if is_saved && before != game.status && game.status == GameStatus::Recompiling {
                self.paused_saves.fetch_add(1, Ordering::SeqCst);
                gate.acquire().await.unwrap().forget();
            }
        }
        let mut games = self.games.lock().unwrap();
        let Some(stored) = games.get_mut(id) else {
            return Ok(None);
        };
        let mut game = stored.clone();
        if !change(&mut game) {
            return Ok(Some(game));
        }
        self.check_failures(&game)?;
        game.updated_at = Utc::now().to_rfc3339();
        game.cover_url = game
            .cover_path
            .as_deref()
            .filter(|p| !p.trim().is_empty())
            .map(|_| format!("/api/v1/games/{}/cover", id));
        self.saved_statuses.lock().unwrap().push(game.status);
        *stored = game.clone();
        Ok(Some(game))
    }

    /// Only with the builds that are in the game itself.
    async fn delete_build(
        &self,
        id: &str,
        build_id: &str,
        change: &mut GameChange<'_>,
    ) -> Result<Option<Game>, RepoError> {
        let mut games = self.games.lock().unwrap();
        let Some(stored) = games.get_mut(id) else {
            return Ok(None);
        };
        let mut game = stored.clone();
        let Some(index) = game.builds.iter().position(|build| build.id == build_id) else {
            return Ok(None);
        };
        let deleted = game.builds.remove(index);
        let others = game.builds.iter_mut().filter(|build| {
            build.target_os == deleted.target_os && build.gpu_vendor == deleted.gpu_vendor
        });
        if let Some(newest) =
            others.max_by(|a, b| (a.is_current, &a.created_at).cmp(&(b.is_current, &b.created_at)))
        {
            newest.is_current = true;
        }
        if change(&mut game) {
            self.check_failures(&game)?;
            *stored = game.clone();
        }
        Ok(Some(game))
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

    async fn delete(&self, id: &str) -> Result<Option<Game>, RepoError> {
        let deleted = self.games.lock().unwrap().remove(id);
        Ok(deleted.map(|game| Game { builds: vec![], ..game }))
    }

    async fn uses_rom(&self, rom_path: &str) -> Result<bool, RepoError> {
        let games = self.games.lock().unwrap();
        Ok(games.values().any(|g| g.rom_path.as_deref() == Some(rom_path)))
    }

    async fn count_encrypted_games(&self, uri_prefix: &str) -> Result<u64, RepoError> {
        let games = self.games.lock().unwrap();
        let is_counted = |game: &&Game| {
            let has_rom = game.rom_path.as_deref().is_some_and(|rom| rom.starts_with(uri_prefix));
            let mut builds = game.builds.iter();
            (game.rom_encrypted && has_rom)
                || builds.any(|build| build.encrypted && build.file_path.starts_with(uri_prefix))
        };
        Ok(games.values().filter(is_counted).count() as u64)
    }

    async fn list_jobs(&self) -> Result<Vec<RecompJob>, RepoError> {
        Ok(self.jobs.lock().unwrap().clone())
    }

    async fn save_job(
        &self,
        game_id: &str,
        force: bool,
        targets: Option<&[TargetOs]>,
        gpu_vendor: Option<GpuVendor>,
        requested_by_user_id: Option<&str>,
    ) -> Result<(), RepoError> {
        let targets = targets.map(<[TargetOs]>::to_vec);
        let mut jobs = self.jobs.lock().unwrap();
        if let Some(job) = jobs.iter_mut().find(|j| j.game_id == game_id) {
            job.force = force;
            job.targets = targets;
            job.gpu_vendor = gpu_vendor;
            if job.requested_by_user_id.is_none() {
                job.requested_by_user_id = requested_by_user_id.map(String::from);
            }
            job.starts = 0;
        } else {
            jobs.push(RecompJob {
                game_id: game_id.to_string(),
                force,
                targets,
                gpu_vendor,
                starts: 0,
                requested_by_user_id: requested_by_user_id.map(String::from),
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
