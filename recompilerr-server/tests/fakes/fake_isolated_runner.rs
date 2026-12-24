#![allow(dead_code)]

use std::sync::Mutex;

use async_trait::async_trait;
use recompilerr_server::engine::builder::build_runner::{
    BuildOutput, BuildProgress, BuildRequest, BuildRunner,
};
use tokio::sync::{mpsc, Semaphore};

/// Accepts one build at a time, and only after `ready` gets a permit.
pub struct FakeIsolatedRunner {
    pub ready: Semaphore,
    /// What the scheduler asked for, in order
    pub calls: Mutex<Vec<String>>,
}

impl FakeIsolatedRunner {
    pub fn not_ready() -> Self {
        Self { ready: Semaphore::new(0), calls: Mutex::default() }
    }

    fn record(&self, call: &str, game_id: &str) {
        self.calls.lock().unwrap().push(format!("{} {}", call, game_id));
    }
}

#[async_trait]
impl BuildRunner for FakeIsolatedRunner {
    fn mode_name(&self) -> &'static str {
        "worker"
    }

    fn isolates_builds(&self) -> bool {
        true
    }

    fn max_parallel_builds(&self) -> Option<usize> {
        Some(1)
    }

    async fn wait_until_ready(&self) -> Result<(), String> {
        self.ready.acquire().await.map_err(|e| e.to_string())?.forget();
        Ok(())
    }

    async fn run_build(
        &self,
        req: BuildRequest,
        _progress: mpsc::Sender<BuildProgress>,
    ) -> Result<BuildOutput, String> {
        self.record("build", &req.game_id);
        Err("fake failure".to_string())
    }

    async fn finish_job(&self, game_id: &str) {
        self.record("finish", game_id);
    }

    async fn remove_game(&self, game_id: &str) {
        self.record("remove", game_id);
    }
}
