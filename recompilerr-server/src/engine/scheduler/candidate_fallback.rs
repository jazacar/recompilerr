//! What changes in a game when the build agent refuses the project of some platforms, because it
//! cannot be built (`BUILD_BLOCKED`) or is for another game or console (`INCOMPATIBLE`). Every platform
//! falls back by itself: the ones that did not fail keep their project.

use crate::data::model::game::{normalize_repo_identity, Game};
use crate::data::model::game_repo_info::GameRepoInfo;
use crate::data::model::platform_repo_assignment::PlatformRepoAssignment;
use crate::data::model::platform_repo_status::PlatformRepoStatus;
use crate::data::model::project_candidate::ProjectCandidate;
use crate::data::model::target_os::TargetOs;
use crate::engine::builder::build_refusal::BuildRefusal;

/// A platform whose project was refused.
#[derive(Debug, Clone)]
pub struct BlockedTarget {
    pub target_os: TargetOs,
    /// The project that was built
    pub repo: Option<GameRepoInfo>,
    pub reason: String,
    /// The project is for another game or console
    pub is_wrong_project: bool,
}

impl BlockedTarget {
    /// `None` if what the user uploaded is the problem: another project could need the same.
    pub fn new(
        target_os: TargetOs,
        repo: Option<GameRepoInfo>,
        refusal: &BuildRefusal,
    ) -> Option<Self> {
        let is_wrong_project = match refusal {
            BuildRefusal::Blocked(_) | BuildRefusal::DoesNotStart(_) => false,
            BuildRefusal::WrongProject(_) => true,
            BuildRefusal::WrongDump(_) | BuildRefusal::MissingSystemData(_) => return None,
        };
        Some(Self { target_os, repo, reason: refusal.reason().to_string(), is_wrong_project })
    }

    fn url(&self) -> &str {
        self.repo.as_ref().map_or("", |r| r.url.as_str())
    }
}

/// Everything that a refusal changes in the game. Returns the next candidate of the platform, if there
/// is one. `can_switch` is false if this job does not try more projects: then only a wrong one is
/// replaced, and a blocked one stays.
pub fn replace_refused_project(
    game: &mut Game,
    blocked: &BlockedTarget,
    platforms: &[TargetOs],
    can_switch: bool,
) -> Option<ProjectCandidate> {
    discard_blocked_project(game, blocked, platforms);
    let next = next_candidate_for(game, blocked);
    match &next {
        Some(next) if can_switch || blocked.is_wrong_project => {
            switch_project(game, blocked.target_os, next, platforms);
        }
        None if blocked.is_wrong_project => remove_wrong_project(game, blocked, platforms),
        _ => {}
    }
    next
}

/// Marks the project of a blocked platform, so that this platform does not get it again.
/// `platforms` are the ones that use the projects of the game.
fn discard_blocked_project(game: &mut Game, blocked: &BlockedTarget, platforms: &[TargetOs]) {
    let is_known = game.candidates.iter().any(|c| c.matches_url(blocked.url()));
    if blocked.is_wrong_project && !is_known {
        // Older games do not have it as a candidate. Without it, a search could choose it again.
        game.candidates.extend(blocked.repo.clone().map(candidate_from));
    }
    for candidate in &mut game.candidates {
        if !candidate.matches_url(blocked.url()) {
            continue;
        }
        if blocked.is_wrong_project {
            candidate.refuse_for(blocked.target_os, &blocked.reason, platforms);
        } else {
            candidate.discard_for(blocked.target_os, &blocked.reason, platforms);
        }
    }
}

/// Leaves a platform without the wrong project that it had, so that no other build uses it. Only if
/// there is no other candidate: the next build searches for one. If that
/// was the last project of the game, searches look for one again.
fn remove_wrong_project(game: &mut Game, blocked: &BlockedTarget, platforms: &[TargetOs]) {
    assign_main_project(game, platforms);
    let mut empty = PlatformRepoAssignment::without_project(blocked.target_os);
    empty.selection_reason = Some(blocked.reason.clone());
    empty.search_pending = true;
    set_assignment(game, empty);
    update_main_project(game, platforms);
}

/// The best candidate left for a blocked platform. Never one judged infeasible for it.
fn next_candidate_for(game: &Game, blocked: &BlockedTarget) -> Option<ProjectCandidate> {
    game.candidates
        .iter()
        .find(|c| c.verdict_for(blocked.target_os).is_viable() && !c.matches_url(blocked.url()))
        .cloned()
}

/// Gives a platform its new project. The main project of the game only changes when none of
/// `platforms` uses it anymore.
fn switch_project(
    game: &mut Game,
    target_os: TargetOs,
    candidate: &ProjectCandidate,
    platforms: &[TargetOs],
) {
    assign_main_project(game, platforms);
    let verdict = candidate.verdict_for(target_os);
    let mut assignment = assign(target_os, candidate.repo.clone());
    assignment.strategy = verdict.strategy;
    assignment.selection_reason = verdict.feasibility_reason;
    set_assignment(game, assignment);
    update_main_project(game, platforms);
}

/// A platform without an assignment follows the main project, which may change.
fn assign_main_project(game: &mut Game, platforms: &[TargetOs]) {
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
}

fn set_assignment(game: &mut Game, assignment: PlatformRepoAssignment) {
    match game.platform_repos.iter_mut().find(|p| p.target_os == assignment.target_os) {
        Some(known) => *known = assignment,
        None => game.platform_repos.push(assignment),
    }
}

/// Changes the main project if none of `platforms` uses it anymore.
fn update_main_project(game: &mut Game, platforms: &[TargetOs]) {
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
    (game.repo, game.strategy) = main.map_or((None, None), |main| (main.repo, main.strategy));
}

fn candidate_from(repo: GameRepoInfo) -> ProjectCandidate {
    ProjectCandidate {
        releases_url: ProjectCandidate::default_releases_url(&repo.url),
        repo,
        strategy: None,
        feasible: true,
        feasibility_reason: None,
        feasibility_source: None,
        discarded_reason: None,
        platform_verdicts: Vec::new(),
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
        search_pending: false,
    }
}
