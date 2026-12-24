use async_trait::async_trait;
use recompilerr_server::data::model::job_log::JobLog;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::engine::builder::build_runner::{
    BuildOutput, BuildProgress, BuildRequest, BuildRunner,
};
use tokio::sync::mpsc;

pub struct FakeBuildRunner {
    pub should_fail: bool,
}

#[allow(dead_code)]
impl FakeBuildRunner {
    pub fn succeeding() -> Self {
        Self { should_fail: false }
    }

    pub fn failing() -> Self {
        Self { should_fail: true }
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
        let _ = progress_tx
            .send(BuildProgress {
                progress: 50,
                phase_index: 3,
                label: "Fake compiling · 50%".to_string(),
                log: Some(JobLog::now("info", "[FakeRunner] Compiling half-way")),
            })
            .await;

        if self.should_fail {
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
}
