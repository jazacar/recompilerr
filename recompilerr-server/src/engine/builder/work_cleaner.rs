//! Removes what builds leave in `<WORK_DIR>/<game>` and keeps the caches that make the next build
//! incremental. Everything here deletes files, so it follows three rules: only inside a checked
//! game folder, never through a symlink, and only while holding the game's lock (see
//! `WorkLocks`). Builds run third-party code that can write anywhere in that folder, so nothing in
//! it is trusted: neither links, nor marks, nor the configuration of its repositories.

use std::collections::HashSet;
use std::fs::{File, FileType};
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use crate::config::ServerConfig;
use crate::engine::builder::build_runner::repo_workspace_slug;
use crate::engine::console::firmware_archive::is_archive_with;
use crate::util::app_logger;

pub const REPO_DIR: &str = "repo";
pub const REPOS_DIR: &str = "repos";
pub const CACHE_DIR: &str = "cache";
pub const TMP_DIR: &str = "tmp";
/// Downloaded or decrypted copies of the ROM, and a copy of the console keys. Not in `tmp`, which a build may empty between targets.
pub const ROM_DIR: &str = "rom";

/// The folder that holds the work folder of each game.
pub struct WorkRoot {
    pub dir: PathBuf,
    /// Other data, which a work folder must never contain or be part of
    pub protected: Vec<PathBuf>,
}

impl From<&ServerConfig> for WorkRoot {
    fn from(config: &ServerConfig) -> Self {
        Self {
            dir: config.work_dir.clone(),
            protected: vec![
                config.roms_dir.clone(),
                config.builds_dir.clone(),
                config.covers_dir(),
                config.keys_dir(),
                config.firmware_dir(),
                config.logs_dir(),
                config.uploads_dir(),
                config.opencode_home_dir(),
                config.db_path(),
            ],
        }
    }
}

/// Creates the folders of a job, after removing the temporary files a previous one may have left.
/// Those are under the control of builds, so an existing `tmp` or a link is never reused.
pub fn prepare_job(config: &ServerConfig, game_id: &str) -> Result<(), String> {
    prepare_job_in(&config.into(), game_id)
}

pub fn prepare_job_in(root: &WorkRoot, game_id: &str) -> Result<(), String> {
    let new_dir = root.dir.join(game_id);
    if is_plain_name(game_id) && std::fs::symlink_metadata(&new_dir).is_err() {
        std::fs::create_dir_all(&new_dir)
            .map_err(|e| format!("failed to create {:?}: {}", new_dir, e))?;
    }
    let Some(dir) = game_folder(root, game_id)? else {
        return Err(format!("{:?} does not exist", new_dir));
    };
    for entry in read_dir(&dir)? {
        let name = entry.name.as_str();
        let replaced = matches!(name, REPO_DIR | REPOS_DIR | CACHE_DIR) && !is_dir(&entry);
        if replaced || is_temporary(name) {
            remove_path(&entry.path)?;
        }
    }
    migrate_or_remove_legacy_repo(&dir)?;
    for name in [TMP_DIR, ROM_DIR, CACHE_DIR] {
        let path = dir.join(name);
        match std::fs::create_dir(&path) {
            Err(e) if name == CACHE_DIR && e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("failed to create {:?}: {}", path, e)),
            Ok(()) => {}
        }
    }
    Ok(())
}

/// Leaves only the repository and the caches, without game data. Call it when no job of the game
/// is running.
pub fn clean_game(config: &ServerConfig, game_id: &str) -> Result<(), String> {
    clean_game_in(&config.into(), game_id)
}

pub fn clean_game_in(root: &WorkRoot, game_id: &str) -> Result<(), String> {
    let Some(dir) = game_folder(root, game_id)? else {
        return Ok(());
    };
    let mut errors = Vec::new();
    if let Err(err) = migrate_or_remove_legacy_repo(&dir) {
        errors.push(err);
    }
    for entry in read_dir(&dir)? {
        let path = &entry.path;
        let result = match entry.name.as_str() {
            REPO_DIR | REPOS_DIR | CACHE_DIR if is_dir(&entry) => remove_game_data(&dir, path),
            _ if is_dir(&entry) && !is_temporary(&entry.name) => {
                keep_only_caches(&dir, path)
            }
            _ => remove_path(path),
        };
        if let Err(err) = result {
            errors.push(err);
        }
    }
    joined(errors)
}

pub fn remove_game(config: &ServerConfig, game_id: &str) -> Result<(), String> {
    match game_folder(&config.into(), game_id)? {
        Some(dir) => remove_path(&dir),
        None => Ok(()),
    }
}

/// Resets the candidate repository and temporary build folders when switching to another
/// project candidate during the same job. Preserves `rom/` (the job's prepared ROM copy)
/// and `cache/` (reusable toolchains), and recreates an empty `tmp/` folder.
pub fn reset_for_candidate_switch(config: &ServerConfig, game_id: &str) -> Result<(), String> {
    reset_for_candidate_switch_in(&config.into(), game_id)
}

pub fn reset_for_candidate_switch_in(root: &WorkRoot, game_id: &str) -> Result<(), String> {
    let Some(dir) = game_folder(root, game_id)? else {
        return Ok(());
    };
    let mut errors = Vec::new();
    for entry in read_dir(&dir)? {
        let name = entry.name.as_str();
        let keep = matches!(name, ROM_DIR | CACHE_DIR) && is_dir(&entry);
        if !keep {
            if let Err(err) = remove_path(&entry.path) {
                errors.push(err);
            }
        }
    }
    for name in [TMP_DIR, CACHE_DIR] {
        let path = dir.join(name);
        match std::fs::create_dir(&path) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => errors.push(format!("failed to create {:?}: {}", path, e)),
            Ok(()) => {}
        }
    }
    joined(errors)
}

/// Cleans what an earlier run of the server left. Call it before accepting uploads and jobs. It
/// checks every game each time: a build could forge any mark saying that its folder is clean.
pub fn clean_on_startup(config: &ServerConfig, game_ids: &[String]) {
    let warn = |err: String| app_logger::warn("work_cleaner::clean_on_startup", &err);

    // Uploads are tracked in memory only, so none of these can be resumed.
    for entry in read_dir(&config.uploads_dir()).unwrap_or_default() {
        let name = entry.name.as_str();
        let package = name.starts_with("cloud_pkg_") && is_dir(&entry);
        let ours = (name.starts_with("up-") && name.ends_with(".part"))
            || (name.starts_with("cloud_") && name.ends_with(".zip"));
        if package || (ours && is_file(&entry)) {
            remove_path(&entry.path).unwrap_or_else(warn);
        }
    }

    // Leftover staging files from interrupted cross-device ROM moves.
    for console_entry in read_dir(&config.roms_dir).unwrap_or_default() {
        if !is_dir(&console_entry) {
            continue;
        }
        for entry in read_dir(&console_entry.path).unwrap_or_default() {
            if entry.name.ends_with(".part") && is_file(&entry) {
                remove_path(&entry.path).unwrap_or_else(warn);
            }
        }
    }

    for id in game_ids.iter().filter(|id| is_plain_name(id)) {
        let builds = config.builds_dir.join(id);
        if std::fs::symlink_metadata(&builds).is_ok_and(|m| m.is_dir()) {
            for entry in read_dir(&builds).unwrap_or_default() {
                let unfinished = entry.name.ends_with(".zip.part");
                if unfinished && is_file(&entry) {
                    remove_path(&entry.path).unwrap_or_else(warn);
                }
            }
        }
        clean_game(config, id).unwrap_or_else(warn);
    }
}

/// The game's folder, or `None` if it does not exist. Fails for any path that is not a real folder
/// directly inside the work folder, or that overlaps with other data of the server.
fn game_folder(root: &WorkRoot, game_id: &str) -> Result<Option<PathBuf>, String> {
    let refuse = |why: &str| Err(format!("not cleaning the work folder of '{}': {}", game_id, why));
    if !is_plain_name(game_id) {
        return refuse("invalid name");
    }
    let dir = root.dir.join(game_id);
    match std::fs::symlink_metadata(&dir) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return refuse(&e.to_string()),
        Ok(meta) if !meta.is_dir() => return refuse("it is not a folder"),
        Ok(_) => {}
    }
    let canonical = |p: &Path| std::fs::canonicalize(p).map_err(|e| format!("{:?}: {}", p, e));
    let parent = canonical(&root.dir)?;
    let dir = canonical(&dir)?;
    if dir.parent() != Some(parent.as_path()) {
        return refuse("it is outside the work folder");
    }
    for other in &root.protected {
        if !other.exists() {
            continue;
        }
        let other = canonical(other)?;
        if other.starts_with(&dir) || dir.starts_with(&other) {
            return refuse("it overlaps with other server data");
        }
    }
    Ok(Some(dir))
}

pub fn is_plain_name(name: &str) -> bool {
    let mut parts = Path::new(name).components();
    matches!(parts.next(), Some(Component::Normal(part)) if part == name)
        && parts.next().is_none()
        && !name.starts_with('.')
}

fn is_temporary(name: &str) -> bool {
    // The last three were used by older versions
    name == TMP_DIR
        || name == ROM_DIR
        || name.starts_with("staged-")
        || matches!(name, "cloud_pkg_tmp" | "rom_cloud_tmp.zip" | "rom_build_plain.zip")
}

/// For folders the server does not know: older versions let the agent create its own, with
/// extracted game data next to compiled objects. Folders that hold a build cache stay where they
/// are, because CMake caches contain absolute paths.
fn keep_only_caches(game_dir: &Path, dir: &Path) -> Result<(), String> {
    let mut errors = Vec::new();
    let mut visited = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let entries = match read_dir(&dir) {
            Ok(entries) => entries,
            Err(err) => {
                errors.push(err);
                continue;
            }
        };
        if is_build_cache(&entries) {
            errors.extend(remove_game_data(game_dir, &dir).err());
            continue;
        }
        for entry in entries {
            if is_dir(&entry) {
                pending.push(entry.path);
            } else {
                errors.extend(remove_path(&entry.path).err());
            }
        }
        visited.push(dir);
    }
    // Parents were visited before their children. The ones that hold a cache are not empty.
    for dir in visited.iter().rev() {
        match std::fs::remove_dir(dir) {
            Err(e) if e.kind() != ErrorKind::DirectoryNotEmpty => {
                errors.push(format!("failed to remove {:?}: {}", dir, e));
            }
            _ => {}
        }
    }
    joined(errors)
}

fn is_build_cache(entries: &[Entry]) -> bool {
    entries.iter().any(|entry| {
        matches!(
            entry.name.as_str(),
            ".git" | "CMakeCache.txt" | "build.ninja" | "CACHEDIR.TAG" | ".rustc_info.json"
        ) || (is_file(entry) && is_object(&entry.path))
    })
}

struct TrackedFiles {
    files: HashSet<PathBuf>,
    folders: HashSet<PathBuf>,
}

/// Deletes the game data found in a folder that is kept, except files tracked by git.
fn remove_game_data(game_dir: &Path, dir: &Path) -> Result<(), String> {
    let mut errors = Vec::new();
    // Each folder goes with the files tracked by the closest repository above it
    let mut pending: Vec<(PathBuf, Option<Arc<TrackedFiles>>)> = vec![(dir.to_path_buf(), None)];
    while let Some((dir, mut tracked)) = pending.pop() {
        if std::fs::symlink_metadata(dir.join(".git")).is_ok() {
            match tracked_files(game_dir, &dir) {
                Ok(own) => tracked = Some(Arc::new(own)),
                Err(err) => {
                    errors.push(err);
                    continue;
                }
            }
        }
        let entries = match read_dir(&dir) {
            Ok(entries) => entries,
            Err(err) => {
                errors.push(err);
                continue;
            }
        };
        for entry in entries {
            let tracks = |paths: fn(&TrackedFiles) -> &HashSet<PathBuf>| {
                tracked
                    .as_ref()
                    .is_some_and(|t| paths(t).contains(&entry.path))
            };
            if is_dir(&entry) {
                let name = entry.name.to_ascii_lowercase();
                if name == ".git" {
                    continue;
                }
                if matches!(name.as_str(), "romfs" | "exefs")
                    && !tracks(|t| &t.folders)
                    && !has_build_files(&entry.path)
                {
                    errors.extend(remove_path(&entry.path).err());
                } else {
                    pending.push((entry.path, tracked.clone()));
                }
            } else if is_file(&entry) && !tracks(|t| &t.files) && is_game_file(&entry.path) {
                errors.extend(remove_path(&entry.path).err());
            }
        }
    }
    joined(errors)
}

fn joined(errors: Vec<String>) -> Result<(), String> {
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join(" | "))
    }
}

/// Whether a folder contains objects or a repository at any depth. Unreadable counts as yes.
fn has_build_files(dir: &Path) -> bool {
    let mut pending = vec![dir.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = read_dir(&dir) else {
            return true;
        };
        for entry in entries {
            if entry.name == ".git" || (is_file(&entry) && is_object(&entry.path)) {
                return true;
            }
            if is_dir(&entry) {
                pending.push(entry.path);
            }
        }
    }
    false
}

/// Lists the index of `repo` with an empty repository of our own as git's folder. The build could
/// write the configuration of the original, and git runs commands found there.
fn tracked_files(game_dir: &Path, repo: &Path) -> Result<TrackedFiles, String> {
    let index = index_path(game_dir, repo)?;
    let git_dir = EmptyGitDir::new()?;
    let out = Command::new("git")
        .env_clear()
        .envs(std::env::var_os("PATH").map(|path| ("PATH", path)))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_INDEX_FILE", &index)
        .env("GIT_DIR", &git_dir.0)
        .current_dir(&git_dir.0)
        .args(["ls-files", "-z"])
        .output()
        .map_err(|e| format!("failed to run git for {:?}: {}", repo, e))?;
    if !out.status.success() {
        return Err(format!(
            "git could not list {:?}: {}",
            repo,
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let mut tracked = TrackedFiles {
        files: HashSet::new(),
        folders: HashSet::new(),
    };
    for raw in out.stdout.split(|b| *b == 0).filter(|raw| !raw.is_empty()) {
        let file = repo.join(path_from_bytes(raw));
        for folder in file.ancestors().skip(1).take_while(|f| *f != repo) {
            if !tracked.folders.insert(folder.to_path_buf()) {
                break;
            }
        }
        tracked.files.insert(file);
    }
    Ok(tracked)
}

/// Migrates a legacy `<game>/repo` checkout into `<game>/repos/<owner--repo>` when its origin
/// URL can be read safely without running `git` or following symlinks, or deletes it when
/// `repos/` already holds that target (or is already non-empty and `repo/` has no origin URL).
/// If `repo/` has no origin URL and `repos/` is absent or empty, leaves `repo/` in place for
/// backwards compatibility with `repo_url: None` builds.
fn migrate_or_remove_legacy_repo(game_dir: &Path) -> Result<(), String> {
    let repo = game_dir.join(REPO_DIR);
    if !std::fs::symlink_metadata(&repo).is_ok_and(|m| m.is_dir()) {
        return Ok(());
    }
    let repos_dir = game_dir.join(REPOS_DIR);
    let repos_non_empty = is_non_empty_real_dir(&repos_dir);
    if let Some(url) = read_safe_git_origin_url(game_dir, &repo) {
        ensure_real_dir(&repos_dir)?;
        let target = repos_dir.join(repo_workspace_slug(&url));
        if std::fs::symlink_metadata(&target).is_ok() {
            remove_path(&repo)?;
        } else {
            std::fs::rename(&repo, &target).map_err(|e| {
                format!("failed to move legacy repo {:?} to {:?}: {}", repo, target, e)
            })?;
            remove_stale_cmake_caches(&target)?;
        }
    } else if repos_non_empty {
        remove_path(&repo)?;
    }
    Ok(())
}

fn is_non_empty_real_dir(dir: &Path) -> bool {
    if !std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir()) {
        return false;
    }
    std::fs::read_dir(dir)
        .ok()
        .and_then(|mut entries| entries.next())
        .is_some()
}

fn ensure_real_dir(dir: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(dir) {
        Ok(meta) if meta.is_dir() => Ok(()),
        Ok(_) => {
            remove_path(dir)?;
            std::fs::create_dir(dir).map_err(|e| format!("failed to create {:?}: {}", dir, e))
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {
            std::fs::create_dir(dir).map_err(|e| format!("failed to create {:?}: {}", dir, e))
        }
        Err(e) => Err(format!("failed to inspect {:?}: {}", dir, e)),
    }
}

/// Removes `CMakeCache.txt` entries inside a relocated repository so CMake does not fail on stale
/// absolute paths pointing at the old `repo/` directory. Walks real directories iteratively and
/// never follows symlinks.
pub(crate) fn remove_stale_cmake_caches(dir: &Path) -> Result<(), String> {
    if !std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir()) {
        return Ok(());
    }
    let mut errors = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(current) = pending.pop() {
        let entries = match read_dir(&current) {
            Ok(entries) => entries,
            Err(err) => {
                errors.push(err);
                continue;
            }
        };
        for entry in entries {
            if is_dir(&entry) {
                if entry.name != ".git" {
                    pending.push(entry.path);
                }
            } else if entry.name == "CMakeCache.txt" {
                errors.extend(remove_path(&entry.path).err());
            }
        }
    }
    joined(errors)
}

/// Reads `[remote "origin"]` `url` from a repository's `.git/config` in pure Rust without running
/// `git`, following symlinks, honoring `[include]`/`[includeIf]`, or leaving `game_dir`.
pub fn read_safe_git_origin_url(game_dir: &Path, repo_dir: &Path) -> Option<String> {
    const MAX_GIT_CONFIG_BYTES: u64 = 64 * 1024;
    if !std::fs::symlink_metadata(repo_dir).ok()?.is_dir() {
        return None;
    }
    let canonical_game_dir = std::fs::canonicalize(game_dir).ok()?;
    let canonical_repo_dir = std::fs::canonicalize(repo_dir).ok()?;
    if !canonical_repo_dir.starts_with(&canonical_game_dir) {
        return None;
    }
    let git_dir = resolve_git_dir(&canonical_game_dir, &canonical_repo_dir).ok()?;
    let config_path = git_dir.join("config");
    let config_meta = std::fs::symlink_metadata(&config_path).ok()?;
    if !config_meta.is_file() || config_meta.len() > MAX_GIT_CONFIG_BYTES {
        return None;
    }
    let canonical_config = std::fs::canonicalize(&config_path).ok()?;
    if !canonical_config.starts_with(&canonical_game_dir) {
        return None;
    }
    let bytes = read_bounded_regular_file(&config_path, MAX_GIT_CONFIG_BYTES).ok()?;
    let text = std::str::from_utf8(&bytes).ok()?;
    parse_git_origin_url(text)
}

/// Pure-Rust parser for `[remote "origin"]` `url` in a git config file. Handles `#`/`;` comments,
/// case-insensitive section and key names, optional double quotes, and ignores `[include]` and
/// `[includeIf]`.
pub fn parse_git_origin_url(config: &str) -> Option<String> {
    let mut in_origin_remote = false;
    for raw_line in config.lines() {
        let line = raw_line.trim_start();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') {
            in_origin_remote = matches!(
                parse_git_section_header(line),
                Some((section, Some(subsection)))
                    if section.eq_ignore_ascii_case("remote") && subsection == "origin"
            );
            continue;
        }
        if !in_origin_remote {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if !key.trim().eq_ignore_ascii_case("url") {
            continue;
        }
        if let Some(url) = parse_git_config_value(value) {
            return Some(url);
        }
    }
    None
}

fn parse_git_section_header(line: &str) -> Option<(String, Option<String>)> {
    let rest = line.strip_prefix('[')?;
    let name_end = rest
        .find(|c: char| c.is_ascii_whitespace() || c == ']')
        .unwrap_or(rest.len());
    let section = &rest[..name_end];
    if section.is_empty()
        || !section
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
    {
        return None;
    }
    let mut tail = rest[name_end..].trim_start();
    let subsection = if let Some(after_open) = tail.strip_prefix('"') {
        let mut sub = String::new();
        let mut chars = after_open.char_indices();
        let mut closed_at = None;
        while let Some((idx, ch)) = chars.next() {
            match ch {
                '\\' => {
                    let (_, escaped) = chars.next()?;
                    sub.push(escaped);
                }
                '"' => {
                    closed_at = Some(idx + ch.len_utf8());
                    break;
                }
                _ => sub.push(ch),
            }
        }
        tail = after_open[closed_at?..].trim_start();
        Some(sub)
    } else {
        None
    };
    let after_bracket = tail.strip_prefix(']')?.trim_start();
    if !after_bracket.is_empty()
        && !after_bracket.starts_with('#')
        && !after_bracket.starts_with(';')
    {
        return None;
    }
    Some((section.to_string(), subsection))
}

fn parse_git_config_value(raw: &str) -> Option<String> {
    let mut out = String::new();
    let mut in_quotes = false;
    let mut escaped = false;
    for ch in raw.trim_start().chars() {
        if escaped {
            match ch {
                '\\' | '"' => out.push(ch),
                'n' | 't' | 'b' => return None,
                other => out.push(other),
            }
            escaped = false;
            continue;
        }
        if ch == '\\' && in_quotes {
            escaped = true;
        } else if ch == '"' {
            in_quotes = !in_quotes;
        } else if !in_quotes && (ch == '#' || ch == ';') {
            break;
        } else {
            out.push(ch);
        }
    }
    if in_quotes || escaped {
        return None;
    }
    let value = out.trim().to_string();
    if value.is_empty() || value.chars().any(|c| c.is_control()) {
        return None;
    }
    Some(value)
}

fn read_bounded_regular_file(path: &Path, max_bytes: u64) -> Result<Vec<u8>, String> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path).map_err(|e| format!("{:?}: {}", path, e))?;
    let meta = file.metadata().map_err(|e| format!("{:?}: {}", path, e))?;
    if !meta.is_file() || meta.len() > max_bytes {
        return Err(format!("{:?} is not a small regular file", path));
    }
    let mut buf = Vec::new();
    file.take(max_bytes + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("{:?}: {}", path, e))?;
    if buf.len() as u64 > max_bytes {
        return Err(format!("{:?} exceeds {} bytes", path, max_bytes));
    }
    Ok(buf)
}

/// Resolves the `.git` directory of `repo`, ensuring it stays inside `game_dir`. In a submodule
/// `.git` is a small regular file whose `gitdir:` target must resolve inside the same game folder.
fn resolve_git_dir(game_dir: &Path, repo: &Path) -> Result<PathBuf, String> {
    const MAX_GIT_FILE_BYTES: u64 = 4096;
    let refuse = |why: &str| Err(format!("not reading the git data of {:?}: {}", repo, why));
    let dot_git = repo.join(".git");
    let meta = std::fs::symlink_metadata(&dot_git).map_err(|e| format!("{:?}: {}", dot_git, e))?;
    let git_dir = if meta.is_dir() {
        dot_git
    } else if meta.is_file() && meta.len() <= MAX_GIT_FILE_BYTES {
        let text = read_bounded_regular_file(&dot_git, MAX_GIT_FILE_BYTES)?;
        let Some(target) = text.trim_ascii().strip_prefix(b"gitdir: ") else {
            return refuse("invalid .git file");
        };
        repo.join(path_from_bytes(target))
    } else {
        return refuse(".git is not a folder or a small file");
    };
    let git_dir = std::fs::canonicalize(&git_dir).map_err(|e| format!("{:?}: {}", git_dir, e))?;
    if !git_dir.starts_with(game_dir) {
        return refuse("it is outside the game folder");
    }
    Ok(git_dir)
}

/// The index of a repository. In a submodule `.git` is a file that says where its data is, which
/// must be in the same game folder.
fn index_path(game_dir: &Path, repo: &Path) -> Result<PathBuf, String> {
    let refuse = |why: &str| Err(format!("not reading the git index of {:?}: {}", repo, why));
    let git_dir = resolve_git_dir(game_dir, repo)?;
    let index = git_dir.join("index");
    match std::fs::symlink_metadata(&index) {
        Ok(meta) if !meta.is_file() => refuse("the index is not a file"),
        // A repository without an index tracks nothing
        Err(e) if e.kind() != ErrorKind::NotFound => refuse(&e.to_string()),
        _ => Ok(index),
    }
}

struct EmptyGitDir(PathBuf);

impl EmptyGitDir {
    fn new() -> Result<Self, String> {
        let name = format!("recompilerr-git-{}", uuid::Uuid::new_v4().simple());
        let dir = Self(std::env::temp_dir().join(name));
        std::fs::create_dir(&dir.0)
            .and_then(|_| std::fs::create_dir(dir.0.join("objects")))
            .and_then(|_| std::fs::create_dir(dir.0.join("refs")))
            .and_then(|_| std::fs::write(dir.0.join("HEAD"), "ref: refs/heads/none\n"))
            .map_err(|e| format!("failed to create {:?}: {}", dir.0, e))?;
        Ok(dir)
    }
}

impl Drop for EmptyGitDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(unix)]
fn path_from_bytes(raw: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    PathBuf::from(std::ffi::OsStr::from_bytes(raw))
}

#[cfg(not(unix))]
fn path_from_bytes(raw: &[u8]) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(raw).to_string())
}

fn extension(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

fn is_object(path: &Path) -> bool {
    matches!(extension(path).as_str(), "o" | "obj" | "rlib" | "rmeta")
}

/// Console dumps, their decrypted executables, and copies of the console keys and firmware.
fn is_game_file(path: &Path) -> bool {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if matches!(name.as_str(), "prod.keys" | "title.keys" | "switch2.keys")
        || name.ends_with(".keys")
    {
        return true;
    }
    // Some dumps of a firmware have a folder for each system file
    if path.parent().is_some_and(|folder| extension(folder) == "nca") {
        return true;
    }
    match extension(path).as_str() {
        "nsp" | "nsz" | "nsp2" | "xci" | "xcz" | "xci2" | "nca" | "ncz" | "nso" | "nro"
        | "npdm" | "tik" | "nax" => true,
        "o" | "obj" | "d" | "c" | "cc" | "cpp" | "h" | "hpp" | "rs" | "py" => false,
        _ => has_game_header(path).unwrap_or(false),
    }
}

fn has_game_header(path: &Path) -> std::io::Result<bool> {
    let mut file = File::open(path)?;
    let mut magic = [0u8; 4];
    file.read_exact(&mut magic)?;
    if matches!(&magic, b"PFS0" | b"NSO0") {
        return Ok(true);
    }
    if &magic == b"PK\x03\x04" {
        let is_nca = |name: &str| name.to_ascii_lowercase().ends_with(".nca");
        return Ok(is_archive_with(path, |name| name.split('/').any(is_nca)));
    }
    // XCI: a signature comes first
    file.seek(SeekFrom::Start(0x100))?;
    file.read_exact(&mut magic)?;
    Ok(&magic == b"HEAD")
}

/// `DirEntry` keeps its folder open, which would use one descriptor per level of a deep tree.
struct Entry {
    path: PathBuf,
    name: String,
    kind: Option<FileType>,
}

fn read_dir(dir: &Path) -> Result<Vec<Entry>, String> {
    std::fs::read_dir(dir)
        .and_then(|entries| {
            entries
                .map(|entry| {
                    entry.map(|e| Entry {
                        path: e.path(),
                        name: e.file_name().to_string_lossy().to_string(),
                        kind: e.file_type().ok(),
                    })
                })
                .collect()
        })
        .map_err(|e| format!("failed to read {:?}: {}", dir, e))
}

/// Links are neither folders nor files here.
fn is_dir(entry: &Entry) -> bool {
    entry.kind.is_some_and(|k| k.is_dir())
}

fn is_file(entry: &Entry) -> bool {
    entry.kind.is_some_and(|k| k.is_file())
}

/// Removes a file, a folder, or a symlink without touching its target.
pub fn remove_path(path: &Path) -> Result<(), String> {
    let result = match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => remove_tree(path),
        Ok(_) => std::fs::remove_file(path),
        Err(e) => Err(e),
    };
    match result {
        Err(e) if e.kind() != ErrorKind::NotFound => {
            Err(format!("failed to remove {:?}: {}", path, e))
        }
        _ => Ok(()),
    }
}

/// `std::fs::remove_dir_all` is recursive, and a build can nest folders deep enough to overflow the
/// stack, which would stop the whole server. `rm` handles any depth and does not follow links.
#[cfg(unix)]
fn remove_tree(path: &Path) -> std::io::Result<()> {
    let out = Command::new("rm").arg("-rf").arg("--").arg(path).output()?;
    if out.status.success() {
        return Ok(());
    }
    Err(std::io::Error::other(
        String::from_utf8_lossy(&out.stderr)
            .lines()
            .next()
            .unwrap_or("rm failed")
            .to_string(),
    ))
}

#[cfg(not(unix))]
fn remove_tree(path: &Path) -> std::io::Result<()> {
    std::fs::remove_dir_all(path)
}
