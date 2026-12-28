use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use recompilerr_server::data::model::job_log::JobLog;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::engine::builder::build_runner::{
    BuildOutput, BuildProgress, BuildRequest, BuildRunner,
};
use tokio::sync::{mpsc, Semaphore};

#[derive(Default)]
pub struct FakeBuildRunner {
    pub should_fail: bool,
    /// Platforms whose builds fail, even without `should_fail`
    pub failing_targets: Mutex<Vec<TargetOs>>,
    /// Platforms that were asked for, in order
    pub requested: Mutex<Vec<TargetOs>>,
    /// When set, each build waits for one permit
    pub gate: Option<Arc<Semaphore>>,
    /// Extra output lines, named "output line N" from 1
    pub output_lines: usize,
    /// When set, the cleanup of each job waits for one permit
    pub cleanup_gate: Option<Arc<Semaphore>>,
    /// Jobs whose cleanup started
    pub cleanups: AtomicUsize,
}

#[allow(dead_code)]
impl FakeBuildRunner {
    pub fn succeeding() -> Self {
        Self::default()
    }

    pub fn failing() -> Self {
        Self { should_fail: true, ..Default::default() }
    }

    pub fn printing(output_lines: usize) -> Self {
        Self { output_lines, ..Default::default() }
    }

    pub fn succeeding_when_released(gate: Arc<Semaphore>) -> Self {
        Self { gate: Some(gate), ..Default::default() }
    }
}

#[async_trait]
impl BuildRunner for FakeBuildRunner {
    fn mode_name(&self) -> &'static str {
        "local"
    }

    async fn run_build(
        &self,
        req: BuildRequest,
        progress_tx: mpsc::Sender<BuildProgress>,
    ) -> Result<BuildOutput, String> {
        self.requested.lock().unwrap().push(req.target_os);
        if let Some(gate) = &self.gate {
            gate.acquire().await.map_err(|e| e.to_string())?.forget();
        }
        let _ = progress_tx
            .send(BuildProgress {
                progress: 50,
                phase_index: 3,
                label: "Fake compiling · 50%".to_string(),
                indeterminate: false,
                log: Some(JobLog::now("info", "[FakeRunner] Compiling half-way")),
            })
            .await;

        for n in 1..=self.output_lines {
            let _ = progress_tx
                .send(BuildProgress {
                    progress: 60,
                    phase_index: 3,
                    label: "Fake compiling · 60%".to_string(),
                    indeterminate: false,
                    log: Some(JobLog::now("info", format!("output line {}", n))),
                })
                .await;
        }

        let target_fails = self.failing_targets.lock().unwrap().contains(&req.target_os);
        if self.should_fail || target_fails {
            return Err("simulated linker error code 2".to_string());
        }

        let staged_dir = req
            .work_dir
            .join(&req.game_id)
            .join(format!("staged-{}", req.target_os.as_str()));
        if staged_dir.exists() {
            let _ = std::fs::remove_dir_all(&staged_dir);
        }
        std::fs::create_dir_all(&staged_dir).map_err(|e| e.to_string())?;
        let (file_name, bytes): (&str, &[u8]) = match req.target_os {
            TargetOs::Windows => ("game.exe", b"MZ-FAKE-PORTABLE-BIN"),
            TargetOs::Linux => ("game.sh", b"#!/usr/bin/env bash\necho linux\n"),
            TargetOs::Steamdeck => ("game-SteamDeck.sh", b"#!/usr/bin/env bash\necho steamdeck\n"),
            TargetOs::Macos => ("game.command", b"#!/usr/bin/env sh\necho macos\n"),
        };
        std::fs::write(staged_dir.join(file_name), bytes).map_err(|e| e.to_string())?;

        Ok(BuildOutput {
            staged_dir: Some(staged_dir),
            logs: vec![JobLog::now("ok", "[FakeRunner] Build succeeded")],
        })
    }

    async fn finish_job(&self, _game_id: &str) {
        self.cleanups.fetch_add(1, Ordering::SeqCst);
        if let Some(gate) = &self.cleanup_gate {
            gate.acquire().await.unwrap().forget();
        }
    }
}
