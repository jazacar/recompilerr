use std::sync::Arc;

use async_trait::async_trait;
use chrono::Utc;
use recompilerr_server::data::model::ai_provider_id::AiProviderId;
use recompilerr_server::data::model::ai_transport_mode::AiTransportMode;
use recompilerr_server::data::model::build_strategy::BuildStrategy;
use recompilerr_server::data::model::game::Game;
use recompilerr_server::data::model::game_repo_info::GameRepoInfo;
use recompilerr_server::data::model::job_log::JobLog;
use recompilerr_server::data::model::opencode_local_stats::OpenCodeLocalStats;
use recompilerr_server::data::model::opencode_quota_window::OpenCodeQuotaWindow;
use recompilerr_server::data::model::opencode_usage_response::OpenCodeUsageResponse;
use recompilerr_server::data::model::platform_repo_assignment::PlatformRepoAssignment;
use recompilerr_server::data::model::platform_repo_status::PlatformRepoStatus;
use recompilerr_server::data::model::project_candidate::ProjectCandidate;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::engine::ai::ai_provider::{AiConnectionTest, AiProvider, DiscoveryResult};
use tokio::sync::{mpsc, Semaphore};

#[derive(Default)]
pub struct FakeAiProvider {
    pub should_find: bool,
    pub should_fail: bool,
    /// When set, each discovery waits for one permit.
    pub gate: Option<Arc<Semaphore>>,
}

#[allow(dead_code)]
impl FakeAiProvider {
    pub fn found() -> Self {
        Self {
            should_find: true,
            ..Default::default()
        }
    }

    pub fn not_found() -> Self {
        Self::default()
    }

    pub fn failing() -> Self {
        Self {
            should_fail: true,
            ..Default::default()
        }
    }

    pub fn found_when_released(gate: Arc<Semaphore>) -> Self {
        Self {
            should_find: true,
            gate: Some(gate),
            ..Default::default()
        }
    }
}

#[async_trait]
impl AiProvider for FakeAiProvider {
    fn name(&self) -> &'static str {
        "FakeOpenCode"
    }

    async fn list_models(&self, _opencode_token: Option<&str>) -> (Vec<String>, String) {
        (
            vec![
                "opencode/big-pickle".to_string(),
                "opencode-go/deepseek-v4.1-flash".to_string(),
                "opencode-go/claude-haiku-5-5".to_string(),
            ],
            "fallback".to_string(),
        )
    }

    async fn get_usage(&self, _opencode_token: Option<&str>) -> OpenCodeUsageResponse {
        OpenCodeUsageResponse {
            quota_available: true,
            quota_source: "opencode-go".to_string(),
            quota_message: None,
            rolling_5h: Some(OpenCodeQuotaWindow {
                status: "ok".to_string(),
                used_percent: 20.0,
                remaining_percent: 80.0,
                resets_at: Some(Utc::now().to_rfc3339()),
            }),
            weekly: Some(OpenCodeQuotaWindow {
                status: "ok".to_string(),
                used_percent: 15.0,
                remaining_percent: 85.0,
                resets_at: Some(Utc::now().to_rfc3339()),
            }),
            monthly: Some(OpenCodeQuotaWindow {
                status: "ok".to_string(),
                used_percent: 8.0,
                remaining_percent: 92.0,
                resets_at: Some(Utc::now().to_rfc3339()),
            }),
            local_stats: Some(OpenCodeLocalStats {
                sessions: 4,
                prompts: 16,
                input_tokens: 120_000,
                output_tokens: 24_000,
                reasoning_tokens: 18_000,
                cache_read_tokens: 300_000,
                cost_usd: 0.45,
            }),
            fetched_at: Utc::now().to_rfc3339(),
        }
    }

    async fn test_connection(
        &self,
        opencode_token: Option<&str>,
        _opencode_model: Option<&str>,
    ) -> AiConnectionTest {
        let ok = opencode_token.map(|t| !t.trim().is_empty()).unwrap_or(false);
        AiConnectionTest {
            ok,
            latency_ms: 5,
            message: if ok {
                "Fake OpenCode connected".to_string()
            } else {
                "Missing token".to_string()
            },
            cli_detected: true,
            provider: AiProviderId::Opencode,
            transport: AiTransportMode::Cli,
        }
    }

    async fn discover_project(
        &self,
        game: &Game,
        enabled_targets: &[TargetOs],
        _opencode_token: Option<&str>,
        _opencode_model: Option<&str>,
        _github_token: Option<&str>,
        _simulate: bool,
        _progress_tx: Option<mpsc::Sender<String>>,
    ) -> Result<DiscoveryResult, String> {
        if let Some(gate) = &self.gate {
            gate.acquire().await.map_err(|e| e.to_string())?.forget();
        }
        if self.should_fail {
            return Err("fake provider is down".to_string());
        }
        if !self.should_find {
            return Ok(DiscoveryResult {
                found: false,
                repo: None,
                strategy: None,
                platform_repos: Vec::new(),
                candidates: vec![],
                improvements: vec!["No project found in fake provider".to_string()],
                update_summary: None,
                logs: vec![JobLog::now("info", "[FakeAI] 0 repos found")],
            });
        }

        let slug = Game::slugify(&game.title);
        let repo = GameRepoInfo {
            name: format!("nx-static/{}-recomp", slug),
            url: format!("https://github.com/nx-static/{}-recomp", slug),
            commit_hash: "abc1234".to_string(),
            version: "v1.0.0".to_string(),
            last_check_at: Some(Utc::now().to_rfc3339()),
            next_check_at: None,
        };
        let strategy = BuildStrategy {
            deps: "Clang, Ninja".to_string(),
            command: "echo building".to_string(),
            packaging: "Portable zip".to_string(),
        };
        let targets = if enabled_targets.is_empty() {
            vec![TargetOs::Windows]
        } else {
            enabled_targets.to_vec()
        };
        let platform_repos = targets
            .into_iter()
            .map(|target_os| PlatformRepoAssignment {
                target_os,
                status: PlatformRepoStatus::Found,
                repo: Some(repo.clone()),
                strategy: Some(strategy.clone()),
                selection_reason: Some(format!("Matched {} in fake provider", repo.name)),
                compatibility_note: None,
                improvements: vec!["60 FPS unlocked".to_string()],
                upstream: None,
            })
            .collect();
        let candidate = ProjectCandidate {
            releases_url: ProjectCandidate::default_releases_url(&repo.url),
            repo: repo.clone(),
            strategy: Some(strategy.clone()),
            feasible: true,
            feasibility_reason: Some("Builds with Clang and Ninja in Debian container.".to_string()),
            discarded_reason: None,
        };
        Ok(DiscoveryResult {
            found: true,
            repo: Some(repo),
            strategy: Some(strategy),
            platform_repos,
            candidates: vec![candidate],
            improvements: vec!["60 FPS unlocked".to_string()],
            update_summary: None,
            logs: vec![JobLog::now("ok", "[FakeAI] Project matched")],
        })
    }

    async fn diagnose_error(
        &self,
        game: &Game,
        _error_logs: &[JobLog],
        _opencode_token: Option<&str>,
        _opencode_model: Option<&str>,
    ) -> String {
        format!("Fake diagnosis for {}", game.title)
    }
}
