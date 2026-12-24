//! Removes what builds leave in `<WORK_DIR>/<game>` and keeps the caches that make the next build
//! incremental. Everything here deletes files, so it follows three rules: only inside a checked
//! game folder, never through a symlink, and only while holding the game's lock (see
//! `RecompScheduler::work_lock`).

use std::collections::HashSet;
use std::fs::{DirEntry, File};
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use crate::config::ServerConfig;
use crate::util::app_logger;

const REPO_DIR: &str = "repo";
pub const CACHE_DIR: &str = "cache";
pub const TMP_DIR: &str = "tmp";
/// Present while nothing needs cleaning, so a restart does not scan every repository again.
const CLEAN_MARKER: &str = ".clean";

/// Creates the folders of a job. Anything a previous job left in `tmp` is removed first.
pub fn prepare_job(config: &ServerConfig, game_id: &str) -> Result<(), String> {
    let new_dir = config.work_dir.join(game_id);
    if is_plain_name(game_id) && std::fs::symlink_metadata(&new_dir).is_err() {
        std::fs::create_dir_all(&new_dir)
            .map_err(|e| format!("failed to create {:?}: {}", new_dir, e))?;
    }
    let Some(dir) = game_folder(config, game_id)? else {
        return Ok(());
    };
    remove_path(&dir.join(CLEAN_MARKER))?;
    remove_path(&dir.join(TMP_DIR))?;
    for name in [TMP_DIR, CACHE_DIR] {
        let path = dir.join(name);
        std::fs::create_dir_all(&path).map_err(|e| format!("failed to create {:?}: {}", path, e))?;
    }
    Ok(())
}

/// Leaves only the repository and the caches, without game data. Call it when no job of the game
/// is running.
pub fn clean_game(config: &ServerConfig, game_id: &str) -> Result<(), String> {
    let Some(dir) = game_folder(config, game_id)? else {
        return Ok(());
    };
    let mut errors = Vec::new();
    for entry in read_dir(&dir)? {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let result = match name.as_ref() {
            CLEAN_MARKER => Ok(()),
            // A symlink here was set up by the administrator: do not follow it or remove it.
            REPO_DIR | CACHE_DIR if is_symlink(&entry) => Ok(()),
            REPO_DIR | CACHE_DIR if is_dir(&entry) => remove_game_data(&path, None),
            _ if is_dir(&entry) && !is_temporary(&name) => keep_only_caches(&path).map(|_| ()),
            _ => remove_path(&path),
        };
        if let Err(err) = result {
            errors.push(err);
        }
    }
    if errors.is_empty() {
        let marker = dir.join(CLEAN_MARKER);
        File::create(&marker).map_err(|e| format!("failed to create {:?}: {}", marker, e))?;
        Ok(())
    } else {
        Err(errors.join(" | "))
    }
}

pub fn remove_game(config: &ServerConfig, game_id: &str) -> Result<(), String> {
    match game_folder(config, game_id)? {
        Some(dir) => remove_path(&dir),
        None => Ok(()),
    }
}

/// Cleans what an earlier run of the server left. Call it before accepting uploads and jobs.
pub fn clean_on_startup(config: &ServerConfig, game_ids: &[String]) {
    let warn = |err: String| app_logger::warn("work_cleaner::clean_on_startup", &err);

    // Uploads are tracked in memory only, so none of these can be resumed.
    for entry in read_dir(&config.uploads_dir()).unwrap_or_default() {
        let name = entry.file_name().to_string_lossy().to_string();
        let ours = (name.starts_with("up-") && name.ends_with(".part"))
            || (name.starts_with("cloud_") && name.ends_with(".zip"));
        if ours && is_file(&entry) {
            remove_path(&entry.path()).unwrap_or_else(warn);
        }
    }

    for id in game_ids.iter().filter(|id| is_plain_name(id)) {
        let builds = config.builds_dir.join(id);
        if std::fs::symlink_metadata(&builds).is_ok_and(|m| m.is_dir()) {
            for entry in read_dir(&builds).unwrap_or_default() {
                let unfinished = entry.file_name().to_string_lossy().ends_with(".zip.part");
                if unfinished && is_file(&entry) {
                    remove_path(&entry.path()).unwrap_or_else(warn);
                }
            }
        }
        if !config.work_dir.join(id).join(CLEAN_MARKER).exists() {
            clean_game(config, id).unwrap_or_else(warn);
        }
    }
}

/// The game's folder, or `None` if it does not exist. Fails for any path that is not a real folder
/// directly inside the work folder, or that overlaps with other data of the server.
fn game_folder(config: &ServerConfig, game_id: &str) -> Result<Option<PathBuf>, String> {
    let refuse = |why: &str| Err(format!("not cleaning the work folder of '{}': {}", game_id, why));
    if !is_plain_name(game_id) {
        return refuse("invalid name");
    }
    let dir = config.work_dir.join(game_id);
    match std::fs::symlink_metadata(&dir) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return refuse(&e.to_string()),
        Ok(meta) if !meta.is_dir() => return refuse("it is not a folder"),
        Ok(_) => {}
    }
    let canonical = |p: &Path| std::fs::canonicalize(p).map_err(|e| format!("{:?}: {}", p, e));
    let root = canonical(&config.work_dir)?;
    let dir = canonical(&dir)?;
    if dir.parent() != Some(root.as_path()) {
        return refuse("it is outside the work folder");
    }
    for other in [
        config.roms_dir.clone(),
        config.builds_dir.clone(),
        config.covers_dir(),
        config.keys_dir(),
        config.logs_dir(),
        config.uploads_dir(),
        config.opencode_home_dir(),
        config.db_path(),
    ] {
        if !other.exists() {
            continue;
        }
        let other = canonical(&other)?;
        if other.starts_with(&dir) || dir.starts_with(&other) {
            return refuse("it overlaps with other server data");
        }
    }
    Ok(Some(dir))
}

fn is_plain_name(name: &str) -> bool {
    let mut parts = Path::new(name).components();
    matches!(parts.next(), Some(Component::Normal(part)) if part == name)
        && parts.next().is_none()
        && !name.starts_with('.')
}

fn is_temporary(name: &str) -> bool {
    name == TMP_DIR || name == "cloud_pkg_tmp" || name.starts_with("staged-")
}

/// For folders the server does not know: older versions let the agent create its own, with
/// extracted game data next to compiled objects. Folders that hold a build cache stay where they
/// are, because CMake caches contain absolute paths. Returns whether anything was kept.
fn keep_only_caches(dir: &Path) -> Result<bool, String> {
    if is_build_cache(dir)? {
        remove_game_data(dir, None)?;
        return Ok(true);
    }
    let mut kept = false;
    for entry in read_dir(dir)? {
        if is_dir(&entry) {
            kept |= keep_only_caches(&entry.path())?;
        } else {
            remove_path(&entry.path())?;
        }
    }
    if !kept {
        remove_path(dir)?;
    }
    Ok(kept)
}

fn is_build_cache(dir: &Path) -> Result<bool, String> {
    Ok(read_dir(dir)?.iter().any(|entry| {
        matches!(
            entry.file_name().to_string_lossy().as_ref(),
            ".git" | "CMakeCache.txt" | "build.ninja" | "CACHEDIR.TAG" | ".rustc_info.json"
        ) || (is_file(entry) && is_object(&entry.path()))
    }))
}

struct TrackedFiles {
    files: HashSet<PathBuf>,
    folders: HashSet<PathBuf>,
}

/// Deletes the game data found in a folder that is kept, except files tracked by git.
/// `tracked` belongs to the closest repository above `dir`.
fn remove_game_data(dir: &Path, tracked: Option<&TrackedFiles>) -> Result<(), String> {
    let own = if std::fs::symlink_metadata(dir.join(".git")).is_ok() {
        Some(tracked_files(dir)?)
    } else {
        None
    };
    let tracked = own.as_ref().or(tracked);

    let mut errors = Vec::new();
    for entry in read_dir(dir)? {
        let path = entry.path();
        let result = if is_dir(&entry) {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if name == ".git" {
                Ok(())
            } else if matches!(name.as_str(), "romfs" | "exefs")
                && !tracked.is_some_and(|t| t.folders.contains(&path))
                && !has_build_files(&path)
            {
                remove_path(&path)
            } else {
                remove_game_data(&path, tracked)
            }
        } else if is_file(&entry)
            && !tracked.is_some_and(|t| t.files.contains(&path))
            && is_game_file(&path)
        {
            remove_path(&path)
        } else {
            Ok(())
        };
        if let Err(err) = result {
            errors.push(err);
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join(" | "))
    }
}

/// Whether a folder contains objects or a repository at any depth. Unreadable counts as yes.
fn has_build_files(dir: &Path) -> bool {
    let Ok(entries) = read_dir(dir) else {
        return true;
    };
    entries.iter().any(|entry| {
        entry.file_name() == ".git"
            || (is_file(entry) && is_object(&entry.path()))
            || (is_dir(entry) && has_build_files(&entry.path()))
    })
}

fn tracked_files(repo: &Path) -> Result<TrackedFiles, String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        // The repository is third-party: do not run its fsmonitor, nor reject another owner.
        .args(["-c", "core.fsmonitor=false", "-c", "safe.directory=*"])
        .args(["ls-files", "-z"])
        .output()
        .map_err(|e| format!("failed to run git in {:?}: {}", repo, e))?;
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

/// Console dumps, their decrypted executables and copies of the console keys.
fn is_game_file(path: &Path) -> bool {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if matches!(name.as_str(), "prod.keys" | "title.keys") {
        return true;
    }
    match extension(path).as_str() {
        "nsp" | "nsz" | "xci" | "xcz" | "nca" | "ncz" | "nso" | "npdm" | "tik" => true,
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
    // XCI: a signature comes first
    file.seek(SeekFrom::Start(0x100))?;
    file.read_exact(&mut magic)?;
    Ok(&magic == b"HEAD")
}

fn read_dir(dir: &Path) -> Result<Vec<DirEntry>, String> {
    std::fs::read_dir(dir)
        .and_then(|entries| entries.collect())
        .map_err(|e| format!("failed to read {:?}: {}", dir, e))
}

fn is_dir(entry: &DirEntry) -> bool {
    entry.file_type().is_ok_and(|t| t.is_dir())
}

fn is_file(entry: &DirEntry) -> bool {
    entry.file_type().is_ok_and(|t| t.is_file())
}

fn is_symlink(entry: &DirEntry) -> bool {
    entry.file_type().is_ok_and(|t| t.is_symlink())
}

/// Removes a file, a folder, or a symlink without touching its target.
fn remove_path(path: &Path) -> Result<(), String> {
    let result = match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(path),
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
