use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::build_strategy::BuildStrategy;
use super::game::is_same_commit;
use super::game_repo_info::GameRepoInfo;
use super::platform_verdict::PlatformVerdict;
use super::target_os::TargetOs;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProjectCandidate {
    pub repo: GameRepoInfo,
    pub strategy: Option<BuildStrategy>,
    /// Whether this project can be built in this Debian Linux server container, for at least one
    /// platform.
    pub feasible: bool,
    /// Why this project is viable or blocked in this container.
    pub feasibility_reason: Option<String>,
    /// Source of the current feasibility verdict: `"ai"`, `"deterministic"`, or `"build"` if the
    /// build agent found that the project is for another game or console.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feasibility_source: Option<String>,
    /// Link to releases or build instructions (especially useful when not viable in this container).
    pub releases_url: Option<String>,
    /// Recorded if a build attempt ended in `BUILD_BLOCKED` so it is not retried in the same fallback chain.
    /// With `platform_verdicts`, only once no platform is left that could still use the project.
    pub discarded_reason: Option<String>,
    /// Verdict for each platform that was evaluated. The fields above summarize them. Empty in
    /// candidates saved by older versions, whose fields above apply to every platform.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub platform_verdicts: Vec<PlatformVerdict>,
}

impl ProjectCandidate {
    pub const FEASIBILITY_SOURCE_AI: &'static str = "ai";
    pub const FEASIBILITY_SOURCE_DETERMINISTIC: &'static str = "deterministic";
    pub const FEASIBILITY_SOURCE_BUILD: &'static str = "build";
    pub const FEASIBILITY_SOURCE_NOT_MATCHED: &'static str = "not_matched";

    /// True when the candidate can be built in this container and has not been discarded.
    pub fn is_viable(&self) -> bool {
        self.feasible && self.discarded_reason.is_none()
    }

    /// The verdict for a platform. One that was never evaluated (for example, enabled after the
    /// search) gets the general verdict, but not what the builds of other platforms discarded. One
    /// without a strategy gets the general one of this project.
    pub fn verdict_for(&self, target_os: TargetOs) -> PlatformVerdict {
        self.platform_verdicts
            .iter()
            .find(|v| v.target_os == target_os)
            .cloned()
            .map(|mut verdict| {
                verdict.strategy = verdict.strategy.or_else(|| self.strategy.clone());
                verdict
            })
            .unwrap_or_else(|| PlatformVerdict {
                target_os,
                feasible: self.feasible,
                feasibility_reason: self.feasibility_reason.clone(),
                feasibility_source: self.feasibility_source.clone(),
                strategy: self.strategy.clone(),
                discarded_reason: self
                    .discarded_reason
                    .clone()
                    .filter(|_| self.platform_verdicts.is_empty()),
            })
    }

    /// Makes the verdict of this candidate apply only to `target_os`.
    pub fn evaluated_for(mut self, target_os: TargetOs) -> Self {
        self.platform_verdicts = vec![self.verdict_for(target_os)];
        self
    }

    /// Adds the verdicts of the same project for other platforms.
    pub fn merge_verdicts_from(&mut self, other: &ProjectCandidate) {
        let mut verdicts = std::mem::take(&mut self.platform_verdicts);
        for verdict in &other.platform_verdicts {
            match verdicts.iter_mut().find(|v| v.target_os == verdict.target_os) {
                Some(known) if verdict.feasible && !known.feasible => *known = verdict.clone(),
                Some(_) => {}
                None => verdicts.push(verdict.clone()),
            }
        }
        if other.feasible && !self.feasible {
            *self = other.clone();
        }
        self.platform_verdicts = verdicts;
        self.summarize_verdicts();
    }

    /// Records that these platforms were evaluated without listing this project for them.
    pub fn mark_unlisted_platforms(&mut self, evaluated: &[TargetOs]) {
        for &target_os in evaluated {
            if !self.platform_verdicts.iter().any(|v| v.target_os == target_os) {
                self.platform_verdicts.push(PlatformVerdict::not_matched(target_os));
            }
        }
    }

    /// Records that a build for `target_os` ended in `BUILD_BLOCKED`.
    pub fn discard_for(&mut self, target_os: TargetOs, reason: &str, platforms: &[TargetOs]) {
        let mut verdict = self.verdict_for(target_os);
        verdict.discarded_reason = Some(reason.to_string());
        self.set_verdict(verdict, platforms);
    }

    /// Records that a build for `target_os` found that this is a project for another game or console.
    /// Unlike a discard, this also holds for its later commits.
    pub fn refuse_for(&mut self, target_os: TargetOs, reason: &str, platforms: &[TargetOs]) {
        let mut verdict = self.verdict_for(target_os);
        verdict.feasible = false;
        verdict.feasibility_reason = Some(reason.to_string());
        verdict.feasibility_source = Some(Self::FEASIBILITY_SOURCE_BUILD.to_string());
        verdict.discarded_reason = Some(reason.to_string());
        self.set_verdict(verdict, platforms);
    }

    /// Replaces the verdict for one platform. A candidate without per-platform verdicts gets one
    /// for each of `platforms` first, so that the others keep it.
    pub fn set_verdict(&mut self, verdict: PlatformVerdict, platforms: &[TargetOs]) {
        if self.platform_verdicts.is_empty() {
            self.platform_verdicts = platforms.iter().map(|os| self.verdict_for(*os)).collect();
        }
        match self.platform_verdicts.iter_mut().find(|v| v.target_os == verdict.target_os) {
            Some(known) => *known = verdict,
            None => self.platform_verdicts.push(verdict),
        }
        self.summarize_verdicts();
    }

    /// Lets every platform try this project again.
    pub fn clear_discards(&mut self) {
        self.discarded_reason = None;
        for verdict in &mut self.platform_verdicts {
            verdict.discarded_reason = None;
            if verdict.is_refused() {
                verdict.feasible = true;
                verdict.feasibility_reason = None;
                verdict.feasibility_source = None;
            }
        }
        self.summarize_verdicts();
    }

    /// True if a build refused this project and no other platform was judged able to use it.
    pub fn is_only_refused(&self) -> bool {
        self.platform_verdicts.iter().any(|v| v.is_refused())
            && self.platform_verdicts.iter().all(|v| v.is_refused() || v.is_not_matched())
    }

    /// What is left of this project once a search does not list it: the platforms that refused it.
    /// `None` if there are none.
    pub fn only_refusals(&self) -> Option<ProjectCandidate> {
        if !self.platform_verdicts.iter().any(|v| v.is_refused()) {
            return None;
        }
        let mut left = self.clone();
        for verdict in left.platform_verdicts.iter_mut().filter(|v| !v.is_refused()) {
            *verdict = PlatformVerdict::not_matched(verdict.target_os);
        }
        left.summarize_verdicts();
        Some(left)
    }

    /// Keeps the refusals of the platforms that this search did not evaluate, for example because
    /// they are disabled now.
    pub fn keep_refusals_of_other_platforms(&mut self, earlier: &ProjectCandidate) {
        if self.platform_verdicts.is_empty() {
            return;
        }
        for refused in earlier.platform_verdicts.iter().filter(|v| v.is_refused()) {
            if !self.platform_verdicts.iter().any(|v| v.target_os == refused.target_os) {
                self.platform_verdicts.push(refused.clone());
            }
        }
        self.summarize_verdicts();
    }

    fn summarize_verdicts(&mut self) {
        let verdicts = &self.platform_verdicts;
        let Some(best) = verdicts
            .iter()
            .find(|v| v.is_viable())
            .or_else(|| verdicts.iter().find(|v| v.feasible))
            .or_else(|| verdicts.iter().find(|v| !v.is_not_matched()))
            .or_else(|| verdicts.first())
        else {
            return;
        };
        let mut discards: Vec<&str> = Vec::new();
        if !best.is_viable() {
            for reason in verdicts.iter().filter_map(|v| v.discarded_reason.as_deref()) {
                if !discards.contains(&reason) {
                    discards.push(reason);
                }
            }
        }
        let discarded_reason = (!discards.is_empty()).then(|| discards.join("; "));
        let best = best.clone();
        self.feasible = best.feasible;
        self.feasibility_reason = best.feasibility_reason;
        self.feasibility_source = best.feasibility_source;
        self.strategy = best.strategy.or(self.strategy.take());
        self.discarded_reason = discarded_reason;
    }

    /// Preserves a prior infeasibility verdict when the incoming evaluation is a deterministic
    /// fallback claiming feasibility, and preserves `discarded_reason` on matching commits. Each
    /// platform only inherits its own verdict.
    pub fn carry_forward_from(&mut self, previous: &ProjectCandidate) {
        if !self.matches_url(&previous.repo.url) {
            return;
        }
        let same_commit = is_same_commit(&previous.repo.commit_hash, &self.repo.commit_hash);
        if !self.platform_verdicts.is_empty() {
            for verdict in &mut self.platform_verdicts {
                verdict.carry_forward_from(&previous.verdict_for(verdict.target_os), same_commit);
            }
            self.summarize_verdicts();
            return;
        }
        let incoming_is_deterministic =
            self.feasibility_source.as_deref() == Some(Self::FEASIBILITY_SOURCE_DETERMINISTIC);
        if incoming_is_deterministic && self.feasible && !previous.feasible {
            self.feasible = false;
            self.feasibility_reason = previous.feasibility_reason.clone();
            self.feasibility_source = previous.feasibility_source.clone();
        }
        if self.discarded_reason.is_none() && same_commit {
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
