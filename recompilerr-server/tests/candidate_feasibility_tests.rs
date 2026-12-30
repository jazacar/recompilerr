//! Tests for build feasibility discovery, candidate ranking, `BUILD_BLOCKED` automatic fallback,
//! admin candidate selection, RBAC redaction, OpenAPI schema, and SQLite migration `010`.

#[allow(dead_code)]
mod fakes;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use chrono::Utc;
use http_body_util::BodyExt;
use recompilerr_server::api::router::build_router;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::local::database::init_database;
use recompilerr_server::data::model::ai_provider_id::AiProviderId;
use recompilerr_server::data::model::ai_transport_mode::AiTransportMode;
use recompilerr_server::data::model::app_settings::AppSettings;
use recompilerr_server::data::model::build_strategy::BuildStrategy;
use recompilerr_server::data::model::game::Game;
use recompilerr_server::data::model::game_repo_info::GameRepoInfo;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::model::job_log::JobLog;
use recompilerr_server::data::model::opencode_usage_response::OpenCodeUsageResponse;
use recompilerr_server::data::model::project_candidate::ProjectCandidate;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::data::model::user::User;
use recompilerr_server::data::model::user_role::UserRole;
use recompilerr_server::data::repo::artifact_repository::ArtifactRepository;
use recompilerr_server::data::repo::artifact_repository_impl::ArtifactRepositoryImpl;
use recompilerr_server::data::repo::game_repository::GameRepository;
use recompilerr_server::data::repo::game_repository_impl::GameRepositoryImpl;
use recompilerr_server::data::repo::settings_repository_impl::SettingsRepositoryImpl;
use recompilerr_server::data::repo::user_repository::UserRepository;
use recompilerr_server::data::repo::user_repository_impl::UserRepositoryImpl;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::ai::ai_provider::{AiConnectionTest, AiProvider, DiscoveryResult};
use recompilerr_server::engine::ai::opencode_provider::{
    assess_candidate_feasibility, rank_candidates, CandidateMeta,
};
use recompilerr_server::engine::builder::out_of_memory::out_of_memory_stall;
use recompilerr_server::engine::builder::build_runner::{
    BuildOutput, BuildProgress, BuildRequest, BuildRunner, BUILD_CANCELLED,
};
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use recompilerr_server::engine::scheduler::recomp_scheduler::MAX_CANDIDATE_FALLBACKS;
use recompilerr_server::util::crypto::sign_jwt;
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::sync::{mpsc, Semaphore};
use tower::ServiceExt;

use fakes::fake_artifact_repository::FakeArtifactRepository;
use fakes::fake_game_repository::FakeGameRepository;
use fakes::fake_settings_repository::FakeSettingsRepository;
use fakes::fake_user_repository::FakeUserRepository;
use fakes::sample_game::sample_game;

fn make_candidate(
    name: &str,
    commit: &str,
    version: &str,
    deps: &str,
    feasible: bool,
    reason: Option<&str>,
) -> ProjectCandidate {
    let url = format!("https://github.com/{}", name);
    ProjectCandidate {
        platform_verdicts: Vec::new(),
        releases_url: ProjectCandidate::default_releases_url(&url),
        repo: GameRepoInfo {
            name: name.to_string(),
            url,
            commit_hash: commit.to_string(),
            version: version.to_string(),
            last_check_at: Some(Utc::now().to_rfc3339()),
            next_check_at: None,
        },
        strategy: Some(BuildStrategy {
            deps: deps.to_string(),
            command: "opencode-agent".to_string(),
            packaging: "Portable zip".to_string(),
        }),
        feasible,
        feasibility_reason: reason.map(String::from),
        feasibility_source: None,
        discarded_reason: None,
    }
}

/// Configurable AI provider returning a prebuilt list of candidates.
struct ScriptedAiProvider {
    candidates: Vec<ProjectCandidate>,
}

#[async_trait]
impl AiProvider for ScriptedAiProvider {
    fn name(&self) -> &'static str {
        "ScriptedOpenCode"
    }

    async fn list_models(&self, _opencode_token: Option<&str>) -> (Vec<String>, String) {
        (vec!["opencode/big-pickle".to_string()], "fallback".to_string())
    }

    async fn get_usage(&self, _opencode_token: Option<&str>) -> OpenCodeUsageResponse {
        OpenCodeUsageResponse {
            quota_available: false,
            quota_source: "unavailable".to_string(),
            quota_message: None,
            rolling_5h: None,
            weekly: None,
            monthly: None,
            local_stats: None,
            fetched_at: Utc::now().to_rfc3339(),
        }
    }

    async fn test_connection(
        &self,
        _opencode_token: Option<&str>,
        _opencode_model: Option<&str>,
    ) -> AiConnectionTest {
        AiConnectionTest {
            ok: true,
            latency_ms: 1,
            message: "ok".to_string(),
            cli_detected: true,
            provider: AiProviderId::Opencode,
            transport: AiTransportMode::Cli,
        }
    }

    async fn discover_project(
        &self,
        _game: &Game,
        _enabled_targets: &[TargetOs],
        _opencode_token: Option<&str>,
        _opencode_model: Option<&str>,
        _opencode_fallback_model: Option<&str>,
        _github_token: Option<&str>,
        _simulate: bool,
        _progress_tx: Option<mpsc::Sender<String>>,
    ) -> Result<DiscoveryResult, String> {
        let first = self.candidates.first();
        Ok(DiscoveryResult {
            inconclusive: false,
            found: !self.candidates.is_empty(),
            repo: first.map(|c| c.repo.clone()),
            strategy: first.and_then(|c| c.strategy.clone()),
            platform_repos: Vec::new(),
            candidates: self.candidates.clone(),
            improvements: vec!["Evaluated candidates".to_string()],
            update_summary: None,
            logs: vec![JobLog::now("info", "[ScriptedAI] Evaluated candidates")],
        })
    }

    async fn diagnose_error(
        &self,
        game: &Game,
        _error_logs: &[JobLog],
        _opencode_token: Option<&str>,
        _opencode_model: Option<&str>,
        _opencode_fallback_model: Option<&str>,
    ) -> recompilerr_server::engine::ai::ai_provider::DiagnosisResult {
        recompilerr_server::engine::ai::ai_provider::DiagnosisResult {
            message: format!("Scripted diagnosis for {}", game.title),
            logs: Vec::new(),
        }
    }
}

/// Build runner whose outcome can be configured per repository URL, recording every attempted URL
/// and verifying work folder isolation across candidate switches.
struct PerRepoBuildRunner {
    outcomes: Mutex<HashMap<String, Result<(), String>>>,
    attempted_urls: Mutex<Vec<String>>,
    /// If set, writes a marker file inside `<work_dir>/<game_id>/repo/` on attempt 1 and checks
    /// that it is absent on attempt 2.
    check_repo_cleaned: bool,
    saw_stale_repo_file: Mutex<bool>,
    gate: Option<Arc<Semaphore>>,
}

impl PerRepoBuildRunner {
    fn new(outcomes: HashMap<String, Result<(), String>>) -> Self {
        Self {
            outcomes: Mutex::new(outcomes),
            attempted_urls: Mutex::new(Vec::new()),
            check_repo_cleaned: true,
            saw_stale_repo_file: Mutex::new(false),
            gate: None,
        }
    }

    fn with_gate(mut self, gate: Arc<Semaphore>) -> Self {
        self.gate = Some(gate);
        self
    }

    fn attempted(&self) -> Vec<String> {
        self.attempted_urls.lock().unwrap().clone()
    }
}

#[async_trait]
impl BuildRunner for PerRepoBuildRunner {
    fn mode_name(&self) -> &'static str {
        "local"
    }

    async fn run_build(
        &self,
        req: BuildRequest,
        progress_tx: mpsc::Sender<BuildProgress>,
    ) -> Result<BuildOutput, String> {
        let repo_url = req.repo_url.clone().unwrap_or_default();
        let attempt_num = {
            let mut list = self.attempted_urls.lock().unwrap();
            list.push(repo_url.clone());
            list.len()
        };

        if let Some(gate) = &self.gate {
            tokio::select! {
                _ = req.cancel.cancelled() => return Err(BUILD_CANCELLED.to_string()),
                permit = gate.acquire() => {
                    permit.map_err(|e| e.to_string())?.forget();
                }
            }
        }
        if req.cancel.is_cancelled() {
            return Err(BUILD_CANCELLED.to_string());
        }

        let repo_dir = req.work_dir.join(&req.game_id).join("repo");
        let stale_marker = repo_dir.join("stale_candidate_1.txt");
        if self.check_repo_cleaned {
            if attempt_num == 1 {
                std::fs::create_dir_all(&repo_dir).map_err(|e| e.to_string())?;
                std::fs::write(&stale_marker, b"from candidate 1").map_err(|e| e.to_string())?;
            } else if stale_marker.exists() {
                *self.saw_stale_repo_file.lock().unwrap() = true;
            }
        }

        let _ = progress_tx
            .send(BuildProgress {
                progress: 40,
                phase_index: 3,
                label: format!("Building {}...", repo_url),
                indeterminate: false,
                log: Some(JobLog::now(
                    "info",
                    format!("[PerRepoRunner] Attempt #{} for {}", attempt_num, repo_url),
                )),
            })
            .await;

        let outcome = self
            .outcomes
            .lock()
            .unwrap()
            .get(&repo_url)
            .cloned()
            .unwrap_or(Ok(()));

        outcome?;

        let staged_dir = req
            .work_dir
            .join(&req.game_id)
            .join(format!("staged-{}", req.target_os.as_str()));
        if staged_dir.exists() {
            let _ = std::fs::remove_dir_all(&staged_dir);
        }
        std::fs::create_dir_all(&staged_dir).map_err(|e| e.to_string())?;
        let file_name = match req.target_os {
            TargetOs::Windows => "game.exe",
            TargetOs::Linux => "game.sh",
            TargetOs::Steamdeck => "game-SteamDeck.sh",
            TargetOs::Macos => "game.command",
        };
        std::fs::write(staged_dir.join(file_name), b"MZ-PORTABLE-TEST-BINARY")
            .map_err(|e| e.to_string())?;
        Ok(BuildOutput {
            staged_dir: Some(staged_dir),
            logs: vec![JobLog::now("ok", "[PerRepoRunner] Build succeeded")],
        })
    }
}

#[test]
fn visual_studio_and_webview2_candidate_is_ranked_below_viable_candidate() {
    let blocked_raw = make_candidate(
        "bigteam/msvc-webview-recomp",
        "aaa1111",
        "v2.4.0",
        "Visual Studio 2022, MSVC, Windows 11 SDK, Microsoft WebView2 SDK",
        true, // even if LLM optimistically claims feasible = true!
        Some("Popular project"),
    );
    let (blocked_feasible, blocked_reason) = assess_candidate_feasibility(
        &blocked_raw.repo,
        blocked_raw.strategy.as_ref(),
        Some(true),
        blocked_raw.feasibility_reason.as_deref(),
    );
    let mut blocked = blocked_raw;
    blocked.feasible = blocked_feasible;
    blocked.feasibility_reason = blocked_reason;
    assert!(!blocked.feasible);

    let viable_raw = make_candidate(
        "indie/rust-switch-recomp",
        "bbb2222",
        "v0.9.0",
        "Rust (Cargo), x86_64-pc-windows-gnu, mingw-w64",
        true,
        Some("Pure Rust cross-compile in Debian"),
    );
    let (viable_feasible, viable_reason) = assess_candidate_feasibility(
        &viable_raw.repo,
        viable_raw.strategy.as_ref(),
        Some(true),
        viable_raw.feasibility_reason.as_deref(),
    );
    let mut viable = viable_raw;
    viable.feasible = viable_feasible;
    viable.feasibility_reason = viable_reason;
    assert!(viable.feasible);

    let ranked = rank_candidates(vec![
        (
            blocked,
            CandidateMeta {
                stars: 4000,
                has_release: true,
                pushed_at: Some("2026-04-12T00:00:00Z".to_string()),
                unsure_console: false,
                original_order: 0,
            },
        ),
        (
            viable,
            CandidateMeta {
                stars: 35,
                has_release: false,
                pushed_at: Some("2026-02-01T00:00:00Z".to_string()),
                unsure_console: false,
                original_order: 1,
            },
        ),
    ]);

    assert_eq!(ranked[0].repo.name, "indie/rust-switch-recomp");
    assert!(ranked[0].feasible);
    assert_eq!(ranked[1].repo.name, "bigteam/msvc-webview-recomp");
    assert!(!ranked[1].feasible);
}

#[tokio::test]
async fn discovery_with_no_viable_candidates_records_reason_and_link_without_building() {
    let tmp = TempDir::new().unwrap();
    let config = Arc::new(ServerConfig::for_temp_dir(tmp.path(), false).unwrap());
    let game_repo = Arc::new(FakeGameRepository::new());
    let runner = Arc::new(PerRepoBuildRunner::new(HashMap::new()));
    let infeasible = make_candidate(
        "winonly/game-recomp",
        "111aaaa",
        "v1.5.0",
        "Visual Studio 2022, Windows SDK, WebView2",
        false,
        Some("Requires Visual Studio 2022 and WebView2 SDK (not available in Debian Linux)."),
    );

    let state = AppState::from_parts(
        config,
        Arc::new(FakeUserRepository::new()),
        Arc::clone(&game_repo) as Arc<dyn GameRepository>,
        Arc::new(FakeArtifactRepository::new()),
        Arc::new(FakeSettingsRepository::new(AppSettings::default())),
        Arc::new(ConsoleRegistry::new_default()),
        Arc::new(ScriptedAiProvider {
            candidates: vec![infeasible],
        }),
        Arc::clone(&runner) as Arc<dyn BuildRunner>,
    );

    game_repo.upsert(&sample_game("g-auto")).await.unwrap();
    game_repo.upsert(&sample_game("g-direct")).await.unwrap();

    // 1. Trigger discovery with auto_compile_after = true: MUST NOT enqueue or run any build!
    state
        .scheduler
        .trigger_discovery("g-auto".to_string(), true)
        .await
        .unwrap();

    let mut settled = None;
    for _ in 0..200 {
        let g = game_repo.find_by_id("g-auto").await.unwrap().unwrap();
        if g.status != GameStatus::Searching {
            settled = Some(g);
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let game = settled.expect("discovery should finish");
    assert_eq!(game.status, GameStatus::Failed);
    assert_eq!(state.scheduler.queue_len().await, 0);
    assert!(game_repo.list_jobs().await.unwrap().is_empty());
    assert!(runner.attempted().is_empty());
    assert_eq!(game.candidates.len(), 1);
    assert!(!game.candidates[0].feasible);
    assert!(game.strategy.is_none());
    assert_eq!(
        game.repo.as_ref().map(|r| r.name.as_str()),
        Some("winonly/game-recomp")
    );
    let diagnosis = game.error_diagnosis.as_deref().unwrap_or("");
    assert!(diagnosis.contains("Visual Studio 2022"), "{diagnosis}");
    assert!(
        diagnosis.contains("https://github.com/winonly/game-recomp/releases"),
        "{diagnosis}"
    );

    // 1b. Manually retrying a build on that same game MUST re-check discovery and STILL not waste a build!
    state
        .scheduler
        .execute_build_job("g-auto".to_string())
        .await;
    assert!(runner.attempted().is_empty());
    let retried = game_repo.find_by_id("g-auto").await.unwrap().unwrap();
    assert_eq!(retried.status, GameStatus::Failed);
    assert!(retried.strategy.is_none());
    assert!(
        game.logs
            .iter()
            .any(|l| l.msg.contains("https://github.com/winonly/game-recomp/releases")),
        "logs must include releases link"
    );

    // 2. Direct execute_build_job on a game without repo runs discovery and skips building cleanly.
    state
        .scheduler
        .execute_build_job("g-direct".to_string())
        .await;
    let direct = game_repo.find_by_id("g-direct").await.unwrap().unwrap();
    assert_eq!(direct.status, GameStatus::Failed);
    assert!(runner.attempted().is_empty(), "must never run a build for infeasible-only candidates");
}

#[tokio::test]
async fn build_blocked_falls_back_to_next_viable_candidate_cleans_repo_and_succeeds() {
    let tmp = TempDir::new().unwrap();
    let config = Arc::new(ServerConfig::for_temp_dir(tmp.path(), false).unwrap());
    let game_repo = Arc::new(FakeGameRepository::new());
    let artifact_repo = Arc::new(FakeArtifactRepository::new());

    let c1 = make_candidate(
        "owner/cand-1",
        "1111111",
        "v1.0.0",
        "CMake, Ninja",
        true,
        Some("Looks cross-compilable"),
    );
    let c2_infeasible = make_candidate(
        "owner/cand-2-msvc",
        "2222222",
        "v2.0.0",
        "Visual Studio 2022",
        false,
        Some("Requires Visual Studio 2022"),
    );
    let c3 = make_candidate(
        "owner/cand-3-rust",
        "3333333",
        "v3.1.0",
        "Rust, mingw-w64",
        true,
        Some("Pure Rust cross-compile"),
    );

    let mut outcomes = HashMap::new();
    outcomes.insert(
        c1.repo.url.clone(),
        Err("BUILD_BLOCKED: requires proprietary Windows SDK header".to_string()),
    );
    outcomes.insert(c3.repo.url.clone(), Ok(()));
    let runner = Arc::new(PerRepoBuildRunner::new(outcomes));

    let state = AppState::from_parts(
        config,
        Arc::new(FakeUserRepository::new()),
        Arc::clone(&game_repo) as Arc<dyn GameRepository>,
        Arc::clone(&artifact_repo) as Arc<dyn ArtifactRepository>,
        Arc::new(FakeSettingsRepository::new(AppSettings::default())),
        Arc::new(ConsoleRegistry::new_default()),
        Arc::new(ScriptedAiProvider { candidates: vec![] }),
        Arc::clone(&runner) as Arc<dyn BuildRunner>,
    );

    let mut game = sample_game("fallback-ok");
    game.repo = Some(c1.repo.clone());
    game.strategy = c1.strategy.clone();
    game.candidates = vec![c1.clone(), c2_infeasible, c3.clone()];
    game_repo.upsert(&game).await.unwrap();

    state
        .scheduler
        .execute_build_job("fallback-ok".to_string())
        .await;

    // Candidate #1 was tried, #2 (infeasible) was skipped, #3 succeeded!
    assert_eq!(
        runner.attempted(),
        vec![c1.repo.url.clone(), c3.repo.url.clone()]
    );
    assert!(
        !*runner.saw_stale_repo_file.lock().unwrap(),
        "repo/ must be reset between different candidate repos"
    );

    let updated = game_repo.find_by_id("fallback-ok").await.unwrap().unwrap();
    assert_eq!(updated.status, GameStatus::Ready);
    assert!(updated.has_build);
    assert_eq!(
        updated.repo.as_ref().map(|r| r.url.as_str()),
        Some(c3.repo.url.as_str())
    );
    assert_eq!(
        updated.candidates[0].discarded_reason.as_deref(),
        Some("requires proprietary Windows SDK header")
    );
    assert!(updated.candidates[2].discarded_reason.is_none());
    assert!(
        updated
            .logs
            .iter()
            .any(|l| l.msg.contains("discarded due to BUILD_BLOCKED")
                && l.msg.contains("requires proprietary Windows SDK header")),
        "discard reason must be logged"
    );
    assert!(
        updated
            .logs
            .iter()
            .any(|l| l.msg.contains("Falling back to next viable candidate")
                && l.msg.contains("owner/cand-3-rust")),
        "fallback switch must be logged"
    );

    let arts = artifact_repo.list_by_game("fallback-ok").await.unwrap();
    assert_eq!(arts.len(), 1);
    assert_eq!(arts[0].commit_hash, "3333333");
    assert_eq!(arts[0].version, "v3.1.0");
}

#[tokio::test]
async fn build_blocked_stops_cleanly_at_fallback_cap_with_full_summary() {
    let tmp = TempDir::new().unwrap();
    let config = Arc::new(ServerConfig::for_temp_dir(tmp.path(), false).unwrap());
    let game_repo = Arc::new(FakeGameRepository::new());

    let cands: Vec<ProjectCandidate> = (1..=4)
        .map(|i| {
            make_candidate(
                &format!("owner/cand-{i}"),
                &format!("000000{i}"),
                &format!("v0.{i}.0"),
                "CMake, Ninja",
                true,
                None,
            )
        })
        .collect();

    let mut outcomes = HashMap::new();
    for (i, c) in cands.iter().enumerate() {
        outcomes.insert(
            c.repo.url.clone(),
            Err(format!("BUILD_BLOCKED: blocker #{}", i + 1)),
        );
    }
    let runner = Arc::new(PerRepoBuildRunner::new(outcomes));

    let state = AppState::from_parts(
        config,
        Arc::new(FakeUserRepository::new()),
        Arc::clone(&game_repo) as Arc<dyn GameRepository>,
        Arc::new(FakeArtifactRepository::new()),
        Arc::new(FakeSettingsRepository::new(AppSettings::default())),
        Arc::new(ConsoleRegistry::new_default()),
        Arc::new(ScriptedAiProvider { candidates: vec![] }),
        Arc::clone(&runner) as Arc<dyn BuildRunner>,
    );

    let mut game = sample_game("fallback-cap");
    game.repo = Some(cands[0].repo.clone());
    game.strategy = cands[0].strategy.clone();
    game.candidates = cands.clone();
    game_repo.upsert(&game).await.unwrap();

    state
        .scheduler
        .execute_build_job("fallback-cap".to_string())
        .await;

    assert_eq!(runner.attempted().len(), MAX_CANDIDATE_FALLBACKS);
    assert_eq!(
        runner.attempted(),
        vec![
            cands[0].repo.url.clone(),
            cands[1].repo.url.clone(),
            cands[2].repo.url.clone(),
        ]
    );

    let failed = game_repo.find_by_id("fallback-cap").await.unwrap().unwrap();
    assert_eq!(failed.status, GameStatus::Failed);
    assert!(failed.candidates[0].discarded_reason.is_some());
    assert!(failed.candidates[1].discarded_reason.is_some());
    assert!(failed.candidates[2].discarded_reason.is_some());
    assert!(
        failed.candidates[3].discarded_reason.is_none(),
        "candidate #4 must not be attempted past MAX_CANDIDATE_FALLBACKS"
    );

    let diag = failed.error_diagnosis.as_deref().unwrap_or("");
    assert!(diag.contains("blocker #1"), "{diag}");
    assert!(diag.contains("blocker #2"), "{diag}");
    assert!(diag.contains("blocker #3"), "{diag}");
    assert!(
        diag.contains("https://github.com/owner/cand-1/releases"),
        "{diag}"
    );
    assert!(diag.contains("fallback limit"), "{diag}");
}

#[tokio::test]
async fn non_build_blocked_failure_and_cancellation_do_not_switch_candidates() {
    // 1. Transient / linker error (not BUILD_BLOCKED)
    let tmp = TempDir::new().unwrap();
    let config = Arc::new(ServerConfig::for_temp_dir(tmp.path(), false).unwrap());
    let game_repo = Arc::new(FakeGameRepository::new());

    let c1 = make_candidate("owner/cand-1", "1111111", "v1.0.0", "CMake", true, None);
    let c2 = make_candidate("owner/cand-2", "2222222", "v1.0.0", "Rust", true, None);

    let mut outcomes = HashMap::new();
    outcomes.insert(
        c1.repo.url.clone(),
        Err("transient network timeout while fetching crate".to_string()),
    );
    outcomes.insert(c2.repo.url.clone(), Ok(()));
    let runner = Arc::new(PerRepoBuildRunner::new(outcomes));

    let state = AppState::from_parts(
        Arc::clone(&config),
        Arc::new(FakeUserRepository::new()),
        Arc::clone(&game_repo) as Arc<dyn GameRepository>,
        Arc::new(FakeArtifactRepository::new()),
        Arc::new(FakeSettingsRepository::new(AppSettings::default())),
        Arc::new(ConsoleRegistry::new_default()),
        Arc::new(ScriptedAiProvider { candidates: vec![] }),
        Arc::clone(&runner) as Arc<dyn BuildRunner>,
    );

    let mut game = sample_game("transient-err");
    game.repo = Some(c1.repo.clone());
    game.strategy = c1.strategy.clone();
    game.candidates = vec![c1.clone(), c2.clone()];
    game_repo.upsert(&game).await.unwrap();

    state
        .scheduler
        .execute_build_job("transient-err".to_string())
        .await;

    assert_eq!(runner.attempted(), vec![c1.repo.url.clone()]);
    let failed = game_repo.find_by_id("transient-err").await.unwrap().unwrap();
    assert_eq!(failed.status, GameStatus::Failed);
    assert_eq!(
        failed.repo.as_ref().map(|r| r.url.as_str()),
        Some(c1.repo.url.as_str())
    );
    assert!(failed.candidates[0].discarded_reason.is_none());

    // 2. Cancellation during build must NEVER switch candidates
    let gate = Arc::new(Semaphore::new(0));
    let cancel_runner = Arc::new(
        PerRepoBuildRunner::new(HashMap::from([(
            c1.repo.url.clone(),
            Err("BUILD_BLOCKED: would block if not cancelled".to_string()),
        )]))
        .with_gate(Arc::clone(&gate)),
    );
    let cancel_game_repo = Arc::new(FakeGameRepository::new());
    let cancel_state = AppState::from_parts(
        config,
        Arc::new(FakeUserRepository::new()),
        Arc::clone(&cancel_game_repo) as Arc<dyn GameRepository>,
        Arc::new(FakeArtifactRepository::new()),
        Arc::new(FakeSettingsRepository::new(AppSettings::default())),
        Arc::new(ConsoleRegistry::new_default()),
        Arc::new(ScriptedAiProvider { candidates: vec![] }),
        Arc::clone(&cancel_runner) as Arc<dyn BuildRunner>,
    );

    let mut cancel_game = sample_game("cancelled-game");
    cancel_game.repo = Some(c1.repo.clone());
    cancel_game.strategy = c1.strategy.clone();
    cancel_game.candidates = vec![c1.clone(), c2.clone()];
    cancel_game_repo.upsert(&cancel_game).await.unwrap();

    cancel_state.scheduler.start_background_loops();
    cancel_state
        .scheduler
        .enqueue_recompile("cancelled-game".to_string(), true)
        .await
        .unwrap();

    for _ in 0..200 {
        let g = cancel_game_repo
            .find_by_id("cancelled-game")
            .await
            .unwrap()
            .unwrap();
        if g.status == GameStatus::Recompiling && !cancel_runner.attempted().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    cancel_state
        .scheduler
        .cancel_build("cancelled-game")
        .await
        .unwrap();
    gate.add_permits(1);
    for _ in 0..200 {
        if cancel_state.scheduler.active_jobs_count() == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    assert_eq!(cancel_runner.attempted(), vec![c1.repo.url.clone()]);
    let cancelled = cancel_game_repo
        .find_by_id("cancelled-game")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(cancelled.status, GameStatus::Uncompiled);
    assert_eq!(
        cancelled.repo.as_ref().map(|r| r.url.as_str()),
        Some(c1.repo.url.as_str())
    );
    assert!(cancelled.candidates[0].discarded_reason.is_none());
}

#[tokio::test]
async fn api_candidate_selection_rbac_redaction_openapi_and_sqlite_migration_010() {
    let tmp = TempDir::new().unwrap();
    let config = Arc::new(ServerConfig::for_temp_dir(tmp.path(), false).unwrap());
    let pool = init_database(&config.db_path()).await.unwrap();
    let user_repo = Arc::new(UserRepositoryImpl::new(pool.clone()));
    let game_repo = Arc::new(GameRepositoryImpl::new(pool.clone()));

    let state = AppState::from_parts(
        Arc::clone(&config),
        Arc::clone(&user_repo) as Arc<dyn UserRepository>,
        Arc::clone(&game_repo) as Arc<dyn GameRepository>,
        Arc::new(ArtifactRepositoryImpl::new(pool.clone())),
        Arc::new(SettingsRepositoryImpl::new(pool)),
        Arc::new(ConsoleRegistry::new_default()),
        Arc::new(ScriptedAiProvider { candidates: vec![] }),
        Arc::new(PerRepoBuildRunner::new(HashMap::new())),
    );

    // Create Admin and regular User with empty password_hash (JWTs signed directly; no hard-coded password literals).
    let now = Utc::now().to_rfc3339();
    let admin = User {
        id: "u-admin".to_string(),
        username: "admin".to_string(),
        display_name: "Admin".to_string(),
        initials: "AD".to_string(),
        role: UserRole::Admin,
        active: true,
        ai_configured: false,
        password_hash: String::new(),
        last_login_at: None,
        created_at: now.clone(),
    };
    let regular = User {
        id: "u-user".to_string(),
        username: "player".to_string(),
        display_name: "Player".to_string(),
        initials: "PL".to_string(),
        role: UserRole::User,
        active: true,
        ai_configured: false,
        password_hash: String::new(),
        last_login_at: None,
        created_at: now,
    };
    user_repo.create(&admin).await.unwrap();
    user_repo.create(&regular).await.unwrap();

    let admin_token = sign_jwt(&admin, &config.jwt_secret, false).unwrap();
    let user_token = sign_jwt(&regular, &config.jwt_secret, false).unwrap();

    let mut c1 = make_candidate("owner/cand-1", "1111111", "v1.0.0", "CMake", true, None);
    c1.discarded_reason = Some("Blocked earlier".to_string());
    let mut c2 = make_candidate("owner/cand-2", "2222222", "v2.0.0", "Rust", true, Some("Pure Rust"));
    c2.discarded_reason = Some("Manually retriable".to_string());

    let mut game = sample_game("sql-game");
    game.status = GameStatus::Failed;
    game.error_diagnosis = Some("Previous build blocked".to_string());
    game.repo = Some(c1.repo.clone());
    game.strategy = c1.strategy.clone();
    game.candidates = vec![c1.clone(), c2.clone()];

    // Persisting and reading back through real SQLite migration 010
    game_repo.upsert(&game).await.unwrap();
    let loaded = game_repo.find_by_id("sql-game").await.unwrap().unwrap();
    assert_eq!(loaded.candidates.len(), 2);
    assert_eq!(loaded.candidates[1].repo.name, "owner/cand-2");
    assert_eq!(
        loaded.candidates[1].discarded_reason.as_deref(),
        Some("Manually retriable")
    );

    // Backward-compatible JSON deserialization when legacy JSON lacks `candidates`
    let mut legacy_val = serde_json::to_value(&loaded).unwrap();
    legacy_val.as_object_mut().unwrap().remove("candidates");
    let legacy_game: Game = serde_json::from_value(legacy_val).unwrap();
    assert!(legacy_game.candidates.is_empty());

    let app = build_router(state);
    let send = |method: Method, uri: &str, token: Option<&str>, body: Option<Value>| {
        let app = app.clone();
        let token = token.map(String::from);
        let uri = uri.to_string();
        async move {
            let mut builder = Request::builder().method(method).uri(uri);
            if let Some(t) = token {
                builder = builder.header("authorization", format!("Bearer {t}"));
            }
            let req = if let Some(b) = body {
                builder
                    .header("content-type", "application/json")
                    .body(Body::from(b.to_string()))
                    .unwrap()
            } else {
                builder.body(Body::empty()).unwrap()
            };
            let resp = app.oneshot(req).await.unwrap();
            let status = resp.status();
            let bytes = resp.into_body().collect().await.unwrap().to_bytes();
            let parsed: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            (status, parsed)
        }
    };

    // 1. OpenAPI schema includes ProjectCandidate and UpdateGameRequest.selected_candidate_url
    let (status, openapi) = send(Method::GET, "/api/v1/openapi.json", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(openapi["components"]["schemas"]["ProjectCandidate"]["properties"]["platform_verdicts"]
        .is_object());
    assert!(openapi["components"]["schemas"]["PlatformVerdict"].is_object());
    assert!(
        openapi["components"]["schemas"]["UpdateGameRequest"]["properties"]["selected_candidate_url"]
            .is_object()
    );

    // 2. Admin sees candidates; regular USER sees redacted empty candidates
    let (status, admin_game) =
        send(Method::GET, "/api/v1/games/sql-game", Some(&admin_token), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(admin_game["candidates"].as_array().unwrap().len(), 2);

    let (status, user_game) =
        send(Method::GET, "/api/v1/games/sql-game", Some(&user_token), None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(user_game["candidates"].as_array().unwrap().is_empty());
    assert!(user_game["strategy"].is_null());

    // 3. Regular USER cannot select a candidate (403)
    let (status, _) = send(
        Method::PATCH,
        "/api/v1/games/sql-game",
        Some(&user_token),
        Some(json!({ "selected_candidate_url": c2.repo.url })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // 4. Unknown or empty selected_candidate_url returns 400 Bad Request (`invalid_request`)
    for bad_url in ["", "   ", "https://github.com/does/not-exist"] {
        let (status, err) = send(
            Method::PATCH,
            "/api/v1/games/sql-game",
            Some(&admin_token),
            Some(json!({ "selected_candidate_url": bad_url })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "url='{bad_url}' body={err}");
        assert_eq!(err["code"], "invalid_request");
    }

    // 5. Admin selects candidate #2 (case-insensitive, trimmed, trailing slash tolerated)
    let (status, patched) = send(
        Method::PATCH,
        "/api/v1/games/sql-game",
        Some(&admin_token),
        Some(json!({
            "selected_candidate_url": "  HTTPS://GITHUB.COM/OWNER/CAND-2/  "
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{patched}");
    assert_eq!(patched["repo"]["name"], "owner/cand-2");
    assert_eq!(patched["strategy"]["deps"], "Rust");
    assert_eq!(patched["status"], "uncompiled");
    assert!(patched["error_diagnosis"].is_null());
    assert!(
        patched["candidates"][1]["discarded_reason"].is_null(),
        "selecting a candidate must clear its discarded_reason for manual retry"
    );
    assert!(
        patched["logs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["msg"]
                .as_str()
                .unwrap_or("")
                .contains("Selected project candidate owner/cand-2")),
        "admin candidate switch must be logged"
    );
}

#[tokio::test]
async fn a_build_stopped_for_lack_of_memory_shows_its_error_and_does_not_start_again() {
    let tmp = TempDir::new().unwrap();
    let config = Arc::new(ServerConfig::for_temp_dir(tmp.path(), false).unwrap());
    let game_repo = Arc::new(FakeGameRepository::new());
    let c1 = make_candidate("owner/cand-1", "1111111", "v1.0.0", "CMake", true, None);
    let c2 = make_candidate("owner/cand-2", "2222222", "v1.0.0", "Rust", true, None);
    let error = out_of_memory_stall(Some(12 << 30), std::time::Duration::from_secs(600));
    let outcomes = HashMap::from([(c1.repo.url.clone(), Err(error.clone()))]);
    let runner = Arc::new(PerRepoBuildRunner::new(outcomes));
    let settings = AppSettings { auto_recompile: true, ..Default::default() };
    let state = AppState::from_parts(
        Arc::clone(&config),
        Arc::new(FakeUserRepository::new()),
        Arc::clone(&game_repo) as Arc<dyn GameRepository>,
        Arc::new(FakeArtifactRepository::new()),
        Arc::new(FakeSettingsRepository::new(settings)),
        Arc::new(ConsoleRegistry::new_default()),
        Arc::new(ScriptedAiProvider { candidates: vec![] }),
        Arc::clone(&runner) as Arc<dyn BuildRunner>,
    );
    let mut game = sample_game("no-memory");
    game.repo = Some(c1.repo.clone());
    game.strategy = c1.strategy.clone();
    game.candidates = vec![c1.clone(), c2];
    game_repo.upsert(&game).await.unwrap();

    state.scheduler.execute_build_job("no-memory".to_string()).await;
    state.scheduler.run_periodic_check(0).await;

    let failed = game_repo.find_by_id("no-memory").await.unwrap().unwrap();
    assert_eq!(failed.status, GameStatus::Failed);
    // Whole, and not what the AI makes of it
    let diagnosis = failed.error_diagnosis.unwrap_or_default();
    assert!(diagnosis.contains(&error), "{diagnosis}");
    assert_eq!(runner.attempted(), [c1.repo.url]);
}
