use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::pending_upload::PendingUpload;
use super::build_activity::BuildActivity;
use super::build_artifact::BuildArtifact;
use super::build_progress_update::BuildProgressUpdate;
use super::build_strategy::BuildStrategy;
use super::console_id::ConsoleId;
use super::deleted_build::DeletedBuild;
use super::game_repo_info::GameRepoInfo;
use super::game_status::GameStatus;
use super::job_log::JobLog;
use super::platform_repo_assignment::PlatformRepoAssignment;
use super::platform_repo_status::PlatformRepoStatus;
use super::project_candidate::ProjectCandidate;
use super::target_os::TargetOs;
use super::target_os_flags::TargetOsFlags;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Game {
    pub id: String,
    pub console_id: ConsoleId,
    pub title: String,
    pub initials: String,
    pub title_id: String,
    pub cover_url: Option<String>,
    #[serde(skip_serializing, default)]
    #[schema(ignore)]
    pub cover_path: Option<String>,
    #[serde(skip_serializing, default)]
    #[schema(ignore)]
    pub rom_path: Option<String>,
    pub rom_file_name: Option<String>,
    pub rom_size_bytes: u64,
    /// Whether the file of a ROM in the cloud has the ZIP password. Always false for one in the local
    /// disk of the server, which can have it too
    #[serde(default)]
    pub rom_encrypted: bool,
    pub status: GameStatus,
    pub progress: u8,
    pub progress_label: Option<String>,
    pub phase_index: u8,
    pub queue_position: Option<u32>,
    /// Set while a running build has printed nothing for a long time: when its last output came.
    #[serde(default)]
    pub stalled_since: Option<String>,
    /// Only while a build is running
    #[serde(default)]
    pub build_activity: Option<BuildActivity>,
    pub has_build: bool,
    pub latest_build_size_bytes: u64,
    pub latest_build_at: Option<String>,
    pub os_ready: TargetOsFlags,
    pub repo: Option<GameRepoInfo>,
    #[serde(default)]
    pub platform_repos: Vec<PlatformRepoAssignment>,
    /// When the last search for a project ended, also if it found nothing.
    #[serde(skip_serializing, default)]
    #[schema(ignore)]
    pub last_search_at: Option<String>,
    pub update_summary: Option<String>,
    pub error_diagnosis: Option<String>,
    pub improvements: Vec<String>,
    pub strategy: Option<BuildStrategy>,
    #[serde(default)]
    pub candidates: Vec<ProjectCandidate>,
    pub builds: Vec<BuildArtifact>,
    /// Builds that are finished, but not in the cloud yet
    #[serde(default)]
    pub pending_uploads: Vec<PendingUpload>,
    /// The newest builds that an administrator deleted, at most one per platform. The automatic update
    /// leaves out that version of the project.
    #[serde(skip_serializing, default)]
    #[schema(ignore)]
    pub deleted_builds: Vec<DeletedBuild>,
    pub logs: Vec<JobLog>,
    pub created_at: String,
    pub updated_at: String,
}

impl Game {
    /// A game that was just added. The caller adds what it knows about its ROM.
    pub fn new(id: String, console_id: ConsoleId, title: String) -> Self {
        let now = Utc::now().to_rfc3339();
        Self {
            id,
            console_id,
            initials: Self::compute_initials(&title),
            title,
            title_id: String::new(),
            cover_url: None,
            cover_path: None,
            rom_path: None,
            rom_file_name: None,
            rom_size_bytes: 0,
            rom_encrypted: false,
            status: GameStatus::Uncompiled,
            progress: 0,
            progress_label: None,
            phase_index: 0,
            queue_position: None,
            stalled_since: None,
            build_activity: None,
            has_build: false,
            latest_build_size_bytes: 0,
            latest_build_at: None,
            os_ready: TargetOsFlags::empty(),
            repo: None,
            platform_repos: Vec::new(),
            last_search_at: None,
            update_summary: None,
            error_diagnosis: None,
            improvements: Vec::new(),
            strategy: None,
            candidates: Vec::new(),
            builds: Vec::new(),
            pending_uploads: Vec::new(),
            deleted_builds: Vec::new(),
            logs: Vec::new(),
            created_at: now.clone(),
            updated_at: now,
        }
    }

    /// Adds the new log lines. The progress only applies while the game is still recompiling, so
    /// that a late update does not undo a status change.
    pub fn apply_build_progress(&mut self, update: &BuildProgressUpdate) {
        if self.status == GameStatus::Recompiling {
            self.progress = update.progress;
            self.progress_label = update.progress_label.clone();
            self.phase_index = update.phase_index;
            self.stalled_since = update.stalled_since.clone();
            if let Some(activity) = &mut self.build_activity {
                activity.indeterminate = update.indeterminate;
                if let Some(time) = &update.last_activity_at {
                    activity.last_activity_at = time.clone();
                }
            }
        }
        JobLog::append_capped(&mut self.logs, update.new_logs.iter().cloned());
        self.updated_at = Utc::now().to_rfc3339();
    }

    /// True if the periodic check has to look for this game's project again. A game without a
    /// project and without a date was last searched before the date was stored, so it is due.
    ///
    /// A failed search leaves no date in `last_search_at`. For a game that failed without a project,
    /// `updated_at` takes its place: every attempt sets it when it starts and when it fails, so it is
    /// never older than the last one. Another change of the game can only delay the next attempt.
    pub fn is_check_due(&self, cutoff: DateTime<Utc>) -> bool {
        let failed_without_project = self.is_failed_without_project();
        let without_project = failed_without_project || self.status == GameStatus::NoProjectFound;
        let last_search = if failed_without_project {
            Some(self.updated_at.as_str())
        } else {
            self.last_search_at.as_deref().filter(|_| without_project)
        };
        let last_check = self
            .repo
            .as_ref()
            .and_then(|r| r.last_check_at.as_deref())
            .or_else(|| {
                self.platform_repos
                    .iter()
                    .filter_map(|p| p.repo.as_ref().and_then(|r| r.last_check_at.as_deref()))
                    .max()
            });
        last_search
            .or(last_check)
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map_or(without_project, |date| date < cutoff)
    }

    pub fn redact_for_user(mut self) -> Self {
        self.logs = Vec::new();
        self.strategy = None;
        for assignment in &mut self.platform_repos {
            assignment.strategy = None;
        }
        self.candidates = Vec::new();
        for upload in &mut self.pending_uploads {
            upload.last_error = None;
        }
        self
    }

    pub fn assignment_for_target(&self, os: TargetOs) -> Option<&PlatformRepoAssignment> {
        self.platform_repos.iter().find(|p| p.target_os == os)
    }

    /// Upstream repository assigned to `os`.
    /// - If `os` has an explicit assignment in `platform_repos` with `repo: None` (partial
    ///   discovery), returns `None`.
    /// - If `os` is not listed in `platform_repos` yet (legacy game or newly enabled target),
    ///   falls back to `self.repo`.
    /// - When a platform assignment shares the exact same normalized repository URL as `self.repo`
    ///   but `self.repo` carries a different commit hash (for example when legacy code updates
    ///   `self.repo.commit_hash` directly), `self.repo` is returned so all targets sharing that
    ///   URL stay aligned on the updated commit.
    pub fn repo_for_target(&self, os: TargetOs) -> Option<&GameRepoInfo> {
        match self.assignment_for_target(os) {
            Some(assignment) => match assignment.repo.as_ref() {
                Some(r) => {
                    if let Some(primary) = self.repo.as_ref() {
                        if normalize_repo_identity(&primary.url) == normalize_repo_identity(&r.url)
                            && !is_same_commit(&r.commit_hash, &primary.commit_hash)
                        {
                            return Some(primary);
                        }
                    }
                    Some(r)
                }
                None => None,
            },
            None => self.repo.as_ref(),
        }
    }

    /// Build strategy assigned to `os`. Without one, falls back to `self.strategy`, unless that is
    /// for another project.
    pub fn strategy_for_target(&self, os: TargetOs) -> Option<&BuildStrategy> {
        match self.assignment_for_target(os) {
            Some(assignment) => assignment.strategy.as_ref().or_else(|| {
                let is_other_project = match (&assignment.repo, &self.repo) {
                    (Some(own), Some(main)) => {
                        normalize_repo_identity(&own.url) != normalize_repo_identity(&main.url)
                    }
                    _ => false,
                };
                self.strategy.as_ref().filter(|_| !is_other_project)
            }),
            None => self.strategy.as_ref(),
        }
    }

    /// The platforms that lost their project in a build and were not searched since.
    pub fn platforms_pending_search(&self) -> Vec<TargetOs> {
        let pending = self.platform_repos.iter().filter(|p| p.search_pending && p.repo.is_none());
        pending.map(|p| p.target_os).collect()
    }

    pub fn has_any_project(&self) -> bool {
        self.repo.is_some() || self.platform_repos.iter().any(|p| p.repo.is_some())
    }

    /// True if the game failed before it had a project to build, for example because the AI did not
    /// answer. False if it failed while building a known project.
    pub fn is_failed_without_project(&self) -> bool {
        self.status == GameStatus::Failed && !self.has_build && !self.has_any_project()
    }

    /// True if the game failed without a project and no search has ended since, also while a job or a
    /// search works on it. Those keep the diagnosis of such a game, and only of such a game.
    pub fn has_failure_to_keep(&self) -> bool {
        (self.status == GameStatus::Failed || self.status.is_working())
            && self.error_diagnosis.is_some()
            && !self.has_build
            && !self.has_any_project()
    }

    /// True if the last search that ended found no project. It only uses stored data, so it also
    /// works for a job that a restart interrupted. False for a game that was never searched.
    fn is_known_without_project(&self) -> bool {
        self.last_search_at.is_some() && !self.has_any_project()
    }

    /// The current build of a platform (or of any, with `None`), or the newest one if none is
    /// marked as current.
    fn latest_build(&self, os: Option<TargetOs>) -> Option<&BuildArtifact> {
        self.builds
            .iter()
            .filter(|b| os.is_none_or(|os| b.target_os == os))
            .max_by(|a, b| (a.is_current, &a.created_at).cmp(&(b.is_current, &b.created_at)))
    }

    fn is_older_than_project(&self, build: &BuildArtifact) -> bool {
        let Some(repo) = self.repo_for_target(build.target_os) else {
            return false;
        };
        if let Some(build_repo_url) = build.repo_url.as_deref().filter(|u| !u.trim().is_empty()) {
            if normalize_repo_identity(build_repo_url) != normalize_repo_identity(&repo.url) {
                return true;
            }
        }
        !is_same_commit(&build.commit_hash, &repo.commit_hash)
    }

    /// True if the project has a newer commit or superior repo than the build of any enabled
    /// platform. The builds of disabled platforms, which nothing updates, only count if there are
    /// no others.
    pub fn is_build_outdated(&self, enabled: &TargetOsFlags) -> bool {
        self.has_build && !self.outdated_builds(enabled).is_empty()
    }

    fn outdated_builds(&self, enabled: &TargetOsFlags) -> Vec<&BuildArtifact> {
        let mut builds: Vec<&BuildArtifact> = enabled
            .enabled_targets()
            .into_iter()
            .filter_map(|os| self.latest_build(Some(os)))
            .collect();
        if builds.is_empty() {
            builds.extend(self.latest_build(None));
        }
        builds.retain(|b| self.is_older_than_project(b));
        builds
    }

    /// `is_build_outdated` for the automatic update, which has nothing to do if an administrator deleted
    /// the builds of the version that is missing.
    pub fn needs_automatic_update(&self, enabled: &TargetOsFlags) -> bool {
        self.has_build
            && self.outdated_builds(enabled).iter().any(|b| !self.is_newest_deleted(b.target_os))
            && !self.targets_to_update_automatically(enabled).is_empty()
    }

    /// `targets_to_update` without the platforms whose newest build was deleted by an administrator.
    pub fn targets_to_update_automatically(&self, enabled: &TargetOsFlags) -> Vec<TargetOs> {
        let mut targets = self.targets_to_update(enabled);
        targets.retain(|os| !self.is_newest_deleted(*os));
        targets
    }

    fn is_newest_deleted(&self, os: TargetOs) -> bool {
        self.repo_for_target(os).is_some_and(|repo| {
            self.deleted_builds.iter().any(|deleted| {
                deleted.target_os == os
                    && normalize_repo_identity(&deleted.repo_url) == normalize_repo_identity(&repo.url)
                    && is_same_commit(&deleted.commit_hash, &repo.commit_hash)
            })
        })
    }

    /// Corrects what the game says about its builds, once `deleted` is no longer in `builds`. The status
    /// stays as it is.
    pub fn forget_build(&mut self, deleted: &BuildArtifact) {
        let os = deleted.target_os;
        if let Some(repo) = self.repo_for_target(os).filter(|_| !self.is_older_than_project(deleted)) {
            let newest = DeletedBuild {
                target_os: os,
                repo_url: repo.url.clone(),
                commit_hash: repo.commit_hash.clone(),
            };
            self.deleted_builds.retain(|known| known.target_os != os);
            self.deleted_builds.push(newest);
        }
        let current = self.latest_build(Some(os));
        let (is_ready, is_outdated) =
            (current.is_some(), current.is_some_and(|build| self.is_older_than_project(build)));
        self.os_ready.set_os(os, is_ready);
        if let Some(assignment) =
            self.platform_repos.iter_mut().find(|p| p.target_os == os && p.repo.is_some())
        {
            assignment.status =
                if is_outdated { PlatformRepoStatus::UpdateAvailable } else { PlatformRepoStatus::Found };
        }
        let latest = self.latest_build(None).map(|build| (build.size_bytes, build.created_at.clone()));
        self.has_build = latest.is_some();
        (self.latest_build_size_bytes, self.latest_build_at) =
            latest.map_or((0, None), |(size_bytes, date)| (size_bytes, Some(date)));
    }

    /// Whether the newest commit is already built for a platform, and only its upload is left.
    fn has_newest_waiting(&self, os: TargetOs) -> bool {
        let commit = self.repo_for_target(os).map(|repo| &repo.commit_hash);
        self.pending_uploads
            .iter()
            .any(|p| p.target_os == os && commit.is_some_and(|commit| is_same_commit(&p.commit_hash, commit)))
    }

    /// Enabled platforms that have an assigned project without a build of its latest commit, not even
    /// one that waits for its upload.
    pub fn targets_to_update(&self, enabled: &TargetOsFlags) -> Vec<TargetOs> {
        let mut targets = enabled.enabled_targets();
        targets.retain(|os| {
            if self.assignment_for_target(*os).is_some_and(|a| a.repo.is_none()) {
                return false;
            }
            !self.has_newest_waiting(*os)
                && self.latest_build(Some(*os)).is_none_or(|b| self.is_older_than_project(b))
        });
        targets
    }

    /// Sets the stable status that matches the game's data, for when no job is behind it. A game
    /// without builds or a project stays in `no_project_found`, or the periodic check would stop
    /// looking for one. A game without builds that already is in `no_project_found` also stays in it,
    /// even with a known project: older versions left games like that. One that had failed without a
    /// project is `failed` again, with its diagnosis.
    pub fn settle_status(&mut self, enabled: &TargetOsFlags) {
        self.progress_label = None;
        self.queue_position = None;
        self.stalled_since = None;
        self.build_activity = None;
        if self.has_build {
            self.status = if self.is_build_outdated(enabled) {
                GameStatus::UpdateAvailable
            } else {
                GameStatus::Ready
            };
            self.progress = 100;
            self.phase_index = 5;
        } else if self.has_failure_to_keep() {
            self.status = GameStatus::Failed;
            self.progress = 0;
            self.progress_label = Some("Build failed".to_string());
            self.phase_index = 1;
        } else if self.status == GameStatus::NoProjectFound || self.is_known_without_project() {
            self.status = GameStatus::NoProjectFound;
            self.progress = 0;
            self.phase_index = 1;
        } else {
            self.status = GameStatus::Uncompiled;
            self.progress = 0;
            self.phase_index = if self.has_any_project() { 2 } else { 0 };
        }
    }

    /// Moves the game to another console. Its builds, its ROM and its title ID stay as they are.
    pub fn change_console(&mut self, console_id: ConsoleId, enabled: &TargetOsFlags) {
        self.console_id = console_id;
        self.forget_projects();
        // Also takes it out of `no_project_found` and `failed`, which were about the other console
        self.status = GameStatus::Uncompiled;
        self.settle_status(enabled);
    }

    /// Clears everything that searches and builds found out about projects, also the ones that they
    /// refused, as if the game was never searched. Anything new that depends on that goes here.
    fn forget_projects(&mut self) {
        self.repo = None;
        self.strategy = None;
        self.platform_repos.clear();
        self.candidates.clear();
        self.improvements.clear();
        self.update_summary = None;
        self.error_diagnosis = None;
        self.last_search_at = None;
        self.deleted_builds.clear();
    }

    pub fn compute_initials(title: &str) -> String {
        let words: Vec<&str> = title
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty() && !matches!(w.to_lowercase().as_str(), "the" | "of" | "super"))
            .collect();
        if words.len() >= 2 {
            let a = words[0].chars().next().unwrap_or('G');
            let b = words[1].chars().next().unwrap_or('M');
            format!("{}{}", a, b).to_uppercase()
        } else if let Some(first) = words.first() {
            let mut chars = first.chars();
            let a = chars.next().unwrap_or('G');
            let b = chars.next().unwrap_or('M');
            format!("{}{}", a, b).to_uppercase()
        } else {
            "GM".to_string()
        }
    }

    pub fn slugify(title: &str) -> String {
        let mut slug = String::new();
        let mut last_dash = false;
        for ch in title.chars() {
            if ch.is_ascii_alphanumeric() {
                slug.push(ch.to_ascii_lowercase());
                last_dash = false;
            } else if !last_dash && !slug.is_empty() {
                slug.push('-');
                last_dash = true;
            }
        }
        let trimmed = slug.trim_matches('-').to_string();
        if trimmed.is_empty() {
            "game".to_string()
        } else {
            trimmed
        }
    }
}

/// Providers return short or full hashes for the same commit. An empty `new` is unknown, not new.
pub fn is_same_commit(old: &str, new: &str) -> bool {
    const MIN_SHORT_HASH: usize = 7;
    old == new
        || new.is_empty()
        || (old.len().min(new.len()) >= MIN_SHORT_HASH
            && (old.starts_with(new) || new.starts_with(old)))
}

/// True when `s` looks like a Git commit SHA (7 to 40 ASCII hexadecimal characters).
/// Rejects placeholders such as `"main"`, `"unknown"`, and ISO dates such as `"2026-12-23"`.
pub fn is_real_commit_hash(s: &str) -> bool {
    let trimmed = s.trim();
    (7..=40).contains(&trimmed.len()) && trimmed.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Returns the trimmed commit hash if it is a real Git SHA, otherwise an empty string.
pub fn sanitize_commit_hash(s: &str) -> String {
    let trimmed = s.trim();
    if is_real_commit_hash(trimmed) {
        trimmed.to_string()
    } else {
        String::new()
    }
}

/// True when a repository version is absent or just a default branch name (`main`/`master`).
pub fn is_placeholder_version(version: &str) -> bool {
    let trimmed = version.trim();
    trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("main")
        || trimmed.eq_ignore_ascii_case("master")
}

/// Formats a repository version and commit hash without leaving a trailing `"@ "` when the commit
/// hash is empty.
pub fn format_version_and_commit(version: &str, commit_hash: &str) -> String {
    let v = version.trim();
    let c = commit_hash.trim();
    match (v.is_empty(), c.is_empty()) {
        (false, false) => format!("{} @ {}", v, c),
        (false, true) => v.to_string(),
        (true, false) => c.to_string(),
        (true, true) => "unknown".to_string(),
    }
}

pub fn normalize_repo_identity(url: &str) -> String {
    url.trim()
        .trim_end_matches('/')
        .trim_end_matches(".git")
        .to_ascii_lowercase()
}
