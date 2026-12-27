use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use utoipa::ToSchema;

use crate::data::model::ai_provider_id::AiProviderId;
use crate::data::model::ai_transport_mode::AiTransportMode;
use crate::data::model::build_strategy::BuildStrategy;
use crate::data::model::game::Game;
use crate::data::model::game_repo_info::GameRepoInfo;
use crate::data::model::job_log::JobLog;
use crate::data::model::opencode_usage_response::OpenCodeUsageResponse;
use crate::data::model::platform_repo_assignment::PlatformRepoAssignment;
use crate::data::model::project_candidate::ProjectCandidate;
use crate::data::model::target_os::TargetOs;
use crate::engine::ai::ai_runtime_config::AiRuntimeConfig;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AiConnectionTest {
    pub ok: bool,
    pub latency_ms: u64,
    pub message: String,
    pub cli_detected: bool,
    #[serde(default)]
    pub provider: AiProviderId,
    #[serde(default)]
    pub transport: AiTransportMode,
}

#[derive(Debug, Clone)]
pub struct DiscoveryResult {
    pub found: bool,
    /// A source or the AI evaluation failed, so projects may exist that this search could not see.
    /// What it did find counts, but it is no verdict about the projects of an earlier search.
    pub inconclusive: bool,
    pub repo: Option<GameRepoInfo>,
    pub strategy: Option<BuildStrategy>,
    pub platform_repos: Vec<PlatformRepoAssignment>,
    pub candidates: Vec<ProjectCandidate>,
    pub improvements: Vec<String>,
    pub update_summary: Option<String>,
    pub logs: Vec<JobLog>,
}

impl DiscoveryResult {
    /// True when genuine matching candidate(s) were found, but none can be built in this container.
    pub fn has_only_infeasible_candidates(&self) -> bool {
        !self.candidates.is_empty() && self.candidates.iter().all(|c| !c.feasible)
    }

    /// True when at least one discovered candidate can be built in this container.
    pub fn has_viable_candidate(&self) -> bool {
        if self.candidates.is_empty() {
            self.found
                && (self.repo.is_some()
                    || self.platform_repos.iter().any(|p| p.repo.is_some()))
        } else {
            self.candidates.iter().any(|c| c.feasible)
        }
    }
}

#[derive(Debug, Clone)]
pub struct DiagnosisResult {
    pub message: String,
    pub logs: Vec<JobLog>,
}

#[async_trait]
pub trait AiProvider: Send + Sync {
    fn name(&self) -> &'static str;

    async fn list_models(&self, opencode_token: Option<&str>) -> (Vec<String>, String);

    async fn get_usage(&self, opencode_token: Option<&str>) -> OpenCodeUsageResponse;

    async fn test_connection(
        &self,
        opencode_token: Option<&str>,
        opencode_model: Option<&str>,
    ) -> AiConnectionTest;

    #[allow(clippy::too_many_arguments)]
    async fn discover_project(
        &self,
        game: &Game,
        enabled_targets: &[TargetOs],
        opencode_token: Option<&str>,
        opencode_model: Option<&str>,
        opencode_fallback_model: Option<&str>,
        github_token: Option<&str>,
        simulate: bool,
        progress_tx: Option<mpsc::Sender<String>>,
    ) -> Result<DiscoveryResult, String>;

    async fn diagnose_error(
        &self,
        game: &Game,
        error_logs: &[JobLog],
        opencode_token: Option<&str>,
        opencode_model: Option<&str>,
        opencode_fallback_model: Option<&str>,
    ) -> DiagnosisResult;

    #[allow(clippy::too_many_arguments)]
    async fn discover_project_with_config(
        &self,
        game: &Game,
        enabled_targets: &[TargetOs],
        cfg: &AiRuntimeConfig,
        github_token: Option<&str>,
        simulate: bool,
        progress_tx: Option<mpsc::Sender<String>>,
    ) -> Result<DiscoveryResult, String> {
        self.discover_project(
            game,
            enabled_targets,
            cfg.api_key.as_deref(),
            Some(&cfg.model),
            Some(&cfg.opencode_fallback_model),
            github_token,
            simulate,
            progress_tx,
        )
        .await
    }

    async fn diagnose_error_with_config(
        &self,
        game: &Game,
        error_logs: &[JobLog],
        cfg: &AiRuntimeConfig,
    ) -> DiagnosisResult {
        self.diagnose_error(
            game,
            error_logs,
            cfg.api_key.as_deref(),
            Some(&cfg.model),
            Some(&cfg.opencode_fallback_model),
        )
        .await
    }
}
