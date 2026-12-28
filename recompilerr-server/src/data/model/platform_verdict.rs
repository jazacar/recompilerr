use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::build_strategy::BuildStrategy;
use super::project_candidate::ProjectCandidate;
use super::target_os::TargetOs;

/// Whether a project candidate can be built for one platform.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PlatformVerdict {
    pub target_os: TargetOs,
    pub feasible: bool,
    #[serde(default)]
    pub feasibility_reason: Option<String>,
    /// `"ai"`, `"deterministic"`, `"build"` if the build agent found that the project is for another
    /// game or console, or `"not_matched"` when the search evaluated this platform and
    /// did not list the project for it.
    #[serde(default)]
    pub feasibility_source: Option<String>,
    #[serde(default)]
    pub strategy: Option<BuildStrategy>,
    /// Set if a build for this platform ended in `BUILD_BLOCKED`.
    #[serde(default)]
    pub discarded_reason: Option<String>,
}

impl PlatformVerdict {
    pub fn not_matched(target_os: TargetOs) -> Self {
        Self {
            target_os,
            feasible: false,
            feasibility_reason: Some(format!(
                "Not matched as a compatible project for {}.",
                target_os.display_name()
            )),
            feasibility_source: Some(ProjectCandidate::FEASIBILITY_SOURCE_NOT_MATCHED.to_string()),
            strategy: None,
            discarded_reason: None,
        }
    }

    pub fn is_viable(&self) -> bool {
        self.feasible && self.discarded_reason.is_none()
    }

    pub fn is_not_matched(&self) -> bool {
        self.feasibility_source.as_deref() == Some(ProjectCandidate::FEASIBILITY_SOURCE_NOT_MATCHED)
    }

    /// True if a build found that the project is for another game or console.
    pub fn is_refused(&self) -> bool {
        !self.feasible
            && self.feasibility_source.as_deref() == Some(ProjectCandidate::FEASIBILITY_SOURCE_BUILD)
    }

    /// See `ProjectCandidate::carry_forward_from`. A project that was only not listed was never
    /// judged, so that does not count as an infeasibility verdict.
    pub(super) fn carry_forward_from(&mut self, previous: &PlatformVerdict, same_commit: bool) {
        let is_deterministic = self.feasibility_source.as_deref()
            == Some(ProjectCandidate::FEASIBILITY_SOURCE_DETERMINISTIC);
        // A build saw the whole project, so not even the AI overrules it from its description
        if previous.is_refused()
            || (is_deterministic
                && self.feasible
                && !previous.feasible
                && !previous.is_not_matched())
        {
            self.feasible = false;
            self.feasibility_reason = previous.feasibility_reason.clone();
            self.feasibility_source = previous.feasibility_source.clone();
        }
        if self.discarded_reason.is_none() && same_commit {
            self.discarded_reason = previous.discarded_reason.clone();
        }
    }
}
