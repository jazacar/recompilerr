use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::build_strategy::BuildStrategy;
use super::game::is_same_commit;
use super::game_repo_info::GameRepoInfo;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProjectCandidate {
    pub repo: GameRepoInfo,
    pub strategy: Option<BuildStrategy>,
    /// Whether this project can be built in this Debian Linux server container.
    pub feasible: bool,
    /// Why this project is viable or blocked in this container.
    pub feasibility_reason: Option<String>,
    /// Source of the current feasibility verdict: `"ai"` or `"deterministic"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feasibility_source: Option<String>,
    /// Link to releases or build instructions (especially useful when not viable in this container).
    pub releases_url: Option<String>,
    /// Recorded if a build attempt ended in `BUILD_BLOCKED` so it is not retried in the same fallback chain.
    pub discarded_reason: Option<String>,
}

impl ProjectCandidate {
    pub const FEASIBILITY_SOURCE_AI: &'static str = "ai";
    pub const FEASIBILITY_SOURCE_DETERMINISTIC: &'static str = "deterministic";

    /// True when the candidate can be built in this container and has not been discarded.
    pub fn is_viable(&self) -> bool {
        self.feasible && self.discarded_reason.is_none()
    }

    /// Preserves a prior infeasibility verdict when the incoming evaluation is a deterministic
    /// fallback claiming feasibility, and preserves `discarded_reason` on matching commits.
    pub fn carry_forward_from(&mut self, previous: &ProjectCandidate) {
        if !self.matches_url(&previous.repo.url) {
            return;
        }
        let incoming_is_deterministic =
            self.feasibility_source.as_deref() == Some(Self::FEASIBILITY_SOURCE_DETERMINISTIC);
        if incoming_is_deterministic && self.feasible && !previous.feasible {
            self.feasible = false;
            self.feasibility_reason = previous.feasibility_reason.clone();
            self.feasibility_source = previous.feasibility_source.clone();
        }
        if self.discarded_reason.is_none()
            && previous.discarded_reason.is_some()
            && is_same_commit(&previous.repo.commit_hash, &self.repo.commit_hash)
        {
            self.discarded_reason = previous.discarded_reason.clone();
        }
    }

    /// Case-insensitive URL comparison, ignoring whitespace, trailing slashes, and `.git`.
    pub fn matches_url(&self, candidate_url: &str) -> bool {
        let a = Self::normalize_url(&self.repo.url);
        let b = Self::normalize_url(candidate_url);
        !a.is_empty() && a == b
    }

    pub fn normalize_url(url: &str) -> String {
        url.trim()
            .trim_end_matches('/')
            .trim_end_matches(".git")
            .trim_end_matches('/')
            .to_ascii_lowercase()
    }

    pub fn default_releases_url(repo_url: &str) -> Option<String> {
        let trimmed = repo_url
            .trim()
            .trim_end_matches('/')
            .trim_end_matches(".git")
            .trim_end_matches('/');
        if trimmed.is_empty() {
            return None;
        }
        if trimmed.to_ascii_lowercase().ends_with("/releases") {
            Some(trimmed.to_string())
        } else {
            Some(format!("{}/releases", trimmed))
        }
    }
}
