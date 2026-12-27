//! What changes in a game when the builds of some platforms end in `BUILD_BLOCKED`. Every platform
//! falls back by itself: the ones that did not fail keep their project.

use crate::data::model::game::{normalize_repo_identity, Game};
use crate::data::model::game_repo_info::GameRepoInfo;
use crate::data::model::platform_repo_assignment::PlatformRepoAssignment;
use crate::data::model::platform_repo_status::PlatformRepoStatus;
use crate::data::model::project_candidate::ProjectCandidate;
use crate::data::model::target_os::TargetOs;

/// A platform whose build ended in `BUILD_BLOCKED`.
#[derive(Debug, Clone)]
pub struct BlockedTarget {
    pub target_os: TargetOs,
    /// The project that was built
    pub repo: Option<GameRepoInfo>,
    pub reason: String,
}

impl BlockedTarget {
    fn url(&self) -> &str {
        self.repo.as_ref().map_or("", |r| r.url.as_str())
    }
}

/// Marks the project of a blocked platform, so that this platform does not get it again.
/// `platforms` are the ones that use the projects of the game.
pub fn discard_blocked_project(game: &mut Game, blocked: &BlockedTarget, platforms: &[TargetOs]) {
    for candidate in &mut game.candidates {
        if candidate.matches_url(blocked.url()) {
            candidate.discard_for(blocked.target_os, &blocked.reason, platforms);
        }
    }
}

/// The best candidate left for a blocked platform. Never one judged infeasible for it.
pub fn next_candidate_for(game: &Game, blocked: &BlockedTarget) -> Option<ProjectCandidate> {
    game.candidates
        .iter()
        .find(|c| c.verdict_for(blocked.target_os).is_viable() && !c.matches_url(blocked.url()))
        .cloned()
}

/// Gives each platform its new project. The main project of the game only changes when none of
/// `platforms` uses it anymore.
pub fn switch_projects(
    game: &mut Game,
    switches: &[(TargetOs, ProjectCandidate)],
    platforms: &[TargetOs],
) {
    if switches.is_empty() {
        return;
    }
    // A platform without an assignment follows the main project, which may change below
    for &target_os in platforms {
        if game.assignment_for_target(target_os).is_none() {
            if let Some(repo) = game.repo.clone() {
                let mut assignment = assign(target_os, repo);
                assignment.strategy = game.strategy.clone();
                assignment.improvements = game.improvements.clone();
                game.platform_repos.push(assignment);
            }
        }
    }
    for (target_os, candidate) in switches {
        let verdict = candidate.verdict_for(*target_os);
        let mut assignment = assign(*target_os, candidate.repo.clone());
        assignment.strategy = verdict.strategy;
        assignment.selection_reason = verdict.feasibility_reason;
        match game.platform_repos.iter_mut().find(|p| p.target_os == *target_os) {
            Some(known) => *known = assignment,
            None => game.platform_repos.push(assignment),
        }
    }

    let main_url = game.repo.as_ref().map(|r| normalize_repo_identity(&r.url));
    let in_use = game
        .platform_repos
        .iter()
        .filter(|p| platforms.contains(&p.target_os) && p.repo.is_some());
    let is_main_used = in_use
        .clone()
        .any(|p| p.repo.as_ref().map(|r| normalize_repo_identity(&r.url)) == main_url);
    if is_main_used {
        return;
    }
    // The same order as in a search
    let main = [TargetOs::Windows, TargetOs::Linux, TargetOs::Steamdeck, TargetOs::Macos]
        .iter()
        .find_map(|os| in_use.clone().find(|p| p.target_os == *os))
        .cloned();
    if let Some(main) = main {
        game.repo = main.repo;
        game.strategy = main.strategy;
    }
}

fn assign(target_os: TargetOs, repo: GameRepoInfo) -> PlatformRepoAssignment {
    PlatformRepoAssignment {
        target_os,
        status: PlatformRepoStatus::Found,
        repo: Some(repo),
        strategy: None,
        selection_reason: None,
        compatibility_note: None,
        improvements: Vec::new(),
        upstream: None,
    }
}
