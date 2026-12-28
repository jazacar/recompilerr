use std::sync::{Arc, Mutex};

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
use recompilerr_server::engine::ai::ai_provider::{
    AiConnectionTest, AiProvider, DiagnosisResult, DiscoveryResult,
};
use recompilerr_server::engine::ai::upstream_enrichment::build_simulated_upstream_metadata;
use tokio::sync::{mpsc, Semaphore};

#[derive(Default)]
pub struct FakeAiProvider {
    pub should_find: bool,
    pub should_fail: bool,
    /// The searches could not look everywhere.
    pub is_inconclusive: bool,
    /// When set, the searches find nothing for the other platforms.
    pub finds_only_for: Option<TargetOs>,
    /// The platforms of each search.
    pub searches: Mutex<Vec<Vec<TargetOs>>>,
    /// When set, each discovery waits for one permit.
    pub gate: Option<Arc<Semaphore>>,
    /// Records `(opencode_model, opencode_fallback_model)` passed to `discover_project`.
    pub last_discovery_models: Mutex<Option<(Option<String>, Option<String>)>>,
    /// Extra logs appended to `DiscoveryResult.logs` (e.g. simulated fallback warning).
    pub extra_discovery_logs: Mutex<Vec<JobLog>>,
    /// Records `(opencode_model, opencode_fallback_model)` passed to `diagnose_error`.
    pub last_diagnosis_models: Mutex<Option<(Option<String>, Option<String>)>>,
    /// Extra logs returned from `diagnose_error`.
    pub extra_diagnosis_logs: Mutex<Vec<JobLog>>,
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
        opencode_model: Option<&str>,
        opencode_fallback_model: Option<&str>,
        _github_token: Option<&str>,
        _simulate: bool,
        _progress_tx: Option<mpsc::Sender<String>>,
    ) -> Result<DiscoveryResult, String> {
        *self.last_discovery_models.lock().unwrap() = Some((
            opencode_model.map(String::from),
            opencode_fallback_model.map(String::from),
        ));
        self.searches.lock().unwrap().push(enabled_targets.to_vec());
        if let Some(gate) = &self.gate {
            gate.acquire().await.map_err(|e| e.to_string())?.forget();
        }
        if self.should_fail {
            return Err("fake provider is down".to_string());
        }
        let mut logs = self.extra_discovery_logs.lock().unwrap().clone();
        if !self.should_find {
            logs.push(JobLog::now("info", "[FakeAI] 0 repos found"));
            return Ok(DiscoveryResult {
                inconclusive: self.is_inconclusive,
                found: false,
                repo: None,
                strategy: None,
                platform_repos: Vec::new(),
                candidates: vec![],
                improvements: vec!["No project found in fake provider".to_string()],
                update_summary: None,
                logs,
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
        let mut platform_repos: Vec<_> = targets
            .iter()
            .map(|&target_os| PlatformRepoAssignment {
                target_os,
                status: PlatformRepoStatus::Found,
                repo: Some(repo.clone()),
                strategy: Some(strategy.clone()),
                selection_reason: Some(format!("Matched {} in fake provider", repo.name)),
                compatibility_note: None,
                improvements: vec!["60 FPS unlocked".to_string()],
                // Or the server would ask GitHub for it
                upstream: Some(build_simulated_upstream_metadata(&repo.name, &repo.url, &game.title)),
                search_pending: false,
            })
            .collect();
        let mut candidate = ProjectCandidate {
            platform_verdicts: Vec::new(),
            releases_url: ProjectCandidate::default_releases_url(&repo.url),
            repo: repo.clone(),
            strategy: Some(strategy.clone()),
            feasible: true,
            feasibility_reason: Some("Builds with Clang and Ninja in Debian container.".to_string()),
            feasibility_source: None,
            discarded_reason: None,
        };
        if let Some(only) = self.finds_only_for {
            for assignment in platform_repos.iter_mut().filter(|p| p.target_os != only) {
                *assignment = PlatformRepoAssignment::without_project(assignment.target_os);
            }
            candidate = candidate.evaluated_for(only);
            candidate.mark_unlisted_platforms(&targets);
        }
        logs.push(JobLog::now("ok", "[FakeAI] Project matched"));
        Ok(DiscoveryResult {
            inconclusive: self.is_inconclusive,
            found: true,
            repo: Some(repo),
            strategy: Some(strategy),
            platform_repos,
            candidates: vec![candidate],
            improvements: vec!["60 FPS unlocked".to_string()],
            update_summary: None,
            logs,
        })
    }

    async fn diagnose_error(
        &self,
        game: &Game,
        _error_logs: &[JobLog],
        _opencode_token: Option<&str>,
        opencode_model: Option<&str>,
        opencode_fallback_model: Option<&str>,
    ) -> DiagnosisResult {
        *self.last_diagnosis_models.lock().unwrap() = Some((
            opencode_model.map(String::from),
            opencode_fallback_model.map(String::from),
        ));
        DiagnosisResult {
            message: format!("Fake diagnosis for {}", game.title),
            logs: self.extra_diagnosis_logs.lock().unwrap().clone(),
        }
    }
}
