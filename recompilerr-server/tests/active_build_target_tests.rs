//! Tests verifying that `build_activity` exposes the active target platform during builds.

#[allow(dead_code)]
mod fakes;

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::local::database::init_database;
use recompilerr_server::data::model::build_activity::BuildActivity;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::model::sse_event::SseEvent;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::data::model::target_os_flags::TargetOsFlags;
use recompilerr_server::data::repo::game_repository::GameRepository;
use recompilerr_server::data::repo::game_repository_impl::GameRepositoryImpl;
use recompilerr_server::data::repo::settings_repository::SettingsRepository;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::builder::build_runner::{
    BuildOutput, BuildProgress, BuildRequest, BuildRunner,
};
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use tempfile::TempDir;
use tokio::sync::mpsc;

use crate::fakes::fake_ai_provider::FakeAiProvider;
use crate::fakes::fake_artifact_repository::FakeArtifactRepository;
use crate::fakes::fake_settings_repository::FakeSettingsRepository;
use crate::fakes::fake_user_repository::FakeUserRepository;
use crate::fakes::sample_game::sample_game;

#[derive(Debug, Clone, PartialEq, Eq)]
struct TargetSnapshot {
    requested: TargetOs,
    target_os: Option<TargetOs>,
    target_index: Option<u32>,
    target_total: Option<u32>,
}

#[derive(Default)]
struct ObservedBuild {
    snapshots: Mutex<Vec<TargetSnapshot>>,
}

struct InspectingBuildRunner {
    game_repo: Arc<dyn GameRepository>,
    observed: Arc<ObservedBuild>,
}

#[async_trait]
impl BuildRunner for InspectingBuildRunner {
    fn mode_name(&self) -> &'static str {
        "inspecting"
    }

    async fn run_build(
        &self,
        req: BuildRequest,
        _progress_tx: mpsc::Sender<BuildProgress>,
    ) -> Result<BuildOutput, String> {
        let stored = self
            .game_repo
            .find_by_id(&req.game_id)
            .await
            .unwrap()
            .unwrap();
        let activity = stored.build_activity.expect("expected build_activity during build");
        self.observed.snapshots.lock().unwrap().push(TargetSnapshot {
            requested: req.target_os,
            target_os: activity.target_os,
            target_index: activity.target_index,
            target_total: activity.target_total,
        });
        // Produce a valid minimal staged artifact for each target so the scheduler advances.
        let staged = req
            .work_dir
            .join(&req.game_id)
            .join(format!("staged-{}", req.target_os.as_str()));
        std::fs::create_dir_all(&staged).unwrap();
        match req.target_os {
            TargetOs::Windows => {
                let mut pe = vec![b'M', b'Z'];
                pe.resize(2048, 0);
                std::fs::write(staged.join("game.exe"), pe).unwrap();
            }
            TargetOs::Linux | TargetOs::Steamdeck => {
                let mut elf = vec![0x7F, b'E', b'L', b'F'];
                elf.resize(2048, 0);
                std::fs::write(staged.join("game"), elf).unwrap();
                std::fs::write(staged.join("run.sh"), "#!/bin/sh\n").unwrap();
            }
            TargetOs::Macos => {}
        }
        Ok(BuildOutput {
            staged_dir: Some(staged),
            logs: vec![],
        })
    }
}

#[test]
fn test_legacy_build_activity_json_deserializes_without_target_fields() {
    let raw = r#"{"started_at":"2026-12-24T08:00:00Z","last_activity_at":"2026-12-24T08:01:00Z","indeterminate":false}"#;
    let activity: BuildActivity = serde_json::from_str(raw).unwrap();
    assert_eq!(activity.target_os, None);
    assert_eq!(activity.target_index, None);
    assert_eq!(activity.target_total, None);
    assert!(!activity.indeterminate);

    let serialized = serde_json::to_string(&activity).unwrap();
    assert!(!serialized.contains("target_os"));
    assert!(!serialized.contains("target_index"));
    assert!(!serialized.contains("target_total"));
}

#[tokio::test]
async fn test_multi_platform_build_updates_active_target_and_clears_on_finish() {
    let tmp = TempDir::new().unwrap();
    let cfg = Arc::new(ServerConfig::for_temp_dir(tmp.path(), true).unwrap());
    let pool = init_database(&cfg.db_path()).await.unwrap();
    let game_repo: Arc<dyn GameRepository> = Arc::new(GameRepositoryImpl::new(pool));
    let observed = Arc::new(ObservedBuild::default());

    let settings_repo = Arc::new(FakeSettingsRepository::default());
    settings_repo
        .update_settings(&mut |s| {
            s.target_os = TargetOsFlags {
                windows: true,
                linux: true,
                steamdeck: true,
                macos: false,
            };
            true
        })
        .await
        .unwrap();

    let mut game = sample_game("multi-target-game");
    game.status = GameStatus::Queued;
    game_repo.upsert(&game).await.unwrap();

    let state = AppState::from_parts(
        Arc::clone(&cfg),
        Arc::new(FakeUserRepository::new()),
        Arc::clone(&game_repo),
        Arc::new(FakeArtifactRepository::new()),
        settings_repo,
        Arc::new(ConsoleRegistry::new_default()),
        Arc::new(FakeAiProvider::found()),
        Arc::new(InspectingBuildRunner {
            game_repo: Arc::clone(&game_repo),
            observed: Arc::clone(&observed),
        }),
    );

    let mut rx = state.sse_tx.subscribe();
    state
        .scheduler
        .execute_build_job("multi-target-game".to_string())
        .await;

    let mut sse_targets = Vec::new();
    while let Ok(ev) = rx.try_recv() {
        if let SseEvent::GameUpdated(g) = ev {
            if let Some(act) = g.build_activity {
                if let Some(os) = act.target_os {
                    sse_targets.push((os, act.target_index, act.target_total));
                }
            }
        }
    }

    let snapshots = observed.snapshots.lock().unwrap().clone();
    assert_eq!(
        snapshots,
        vec![
            TargetSnapshot {
                requested: TargetOs::Windows,
                target_os: Some(TargetOs::Windows),
                target_index: Some(1),
                target_total: Some(3),
            },
            TargetSnapshot {
                requested: TargetOs::Linux,
                target_os: Some(TargetOs::Linux),
                target_index: Some(2),
                target_total: Some(3),
            },
            TargetSnapshot {
                requested: TargetOs::Steamdeck,
                target_os: Some(TargetOs::Steamdeck),
                target_index: Some(3),
                target_total: Some(3),
            },
        ]
    );
    assert!(sse_targets.contains(&(TargetOs::Windows, Some(1), Some(3))));
    assert!(sse_targets.contains(&(TargetOs::Linux, Some(2), Some(3))));
    assert!(sse_targets.contains(&(TargetOs::Steamdeck, Some(3), Some(3))));

    let finished = game_repo.find_by_id("multi-target-game").await.unwrap().unwrap();
    assert_eq!(finished.build_activity, None);
    // Target metadata is preserved for standard users too (non-sensitive status info).
    let mut active = sample_game("user-visible");
    active.status = GameStatus::Recompiling;
    let mut act = BuildActivity::starting_now();
    act.set_target(TargetOs::Linux, None, 2, 3);
    active.build_activity = Some(act);
    let redacted = active.redact_for_user().build_activity.unwrap();
    assert_eq!(redacted.target_os, Some(TargetOs::Linux));
    assert_eq!(redacted.target_index, Some(2));
    assert_eq!(redacted.target_total, Some(3));
}
