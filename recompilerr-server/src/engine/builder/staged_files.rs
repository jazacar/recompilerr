//! Reads the output folder of a build. The build controls everything in it, and what is read here
//! ends in the package, so nothing may come from outside that folder.

use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

use crate::engine::builder::work_cleaner::remove_path;

const PORTABLE_SAVES_DIR_NAME: &str = "recompilerr-saves";
/// Folders linked inside each other can multiply their files without limit.
const MAX_LINKED_ENTRIES: usize = 100_000;

#[derive(Debug)]
pub struct StagedFile {
    /// Path in the package, with `/`.
    pub name: String,
    /// Real path, without links.
    path: PathBuf,
}

#[derive(Debug, Default)]
pub struct StagedFiles {
    pub files: Vec<StagedFile>,
    /// What was left out and why. None of it had any content to package.
    pub skipped: Vec<String>,
}

struct Folder {
    name: String,
    path: PathBuf,
    /// Folders that contain the links followed to get here.
    via: Rc<Vec<PathBuf>>,
}

enum Linked {
    Inside(PathBuf),
    Missing,
}

/// Creates the folder empty, whatever a previous build left in its place.
pub fn create_staged_dir(staged_dir: &Path) -> Result<(), String> {
    remove_path(staged_dir)?;
    if let Some(job_dir) = staged_dir.parent() {
        std::fs::create_dir_all(job_dir)
            .map_err(|e| format!("failed to create job dir {:?}: {}", job_dir, e))?;
    }
    std::fs::create_dir(staged_dir)
        .map_err(|e| format!("failed to create staged dir {:?}: {}", staged_dir, e))
}

/// Lists the files to package. A link counts as the file or folder it leads to, because many
/// unpackers cannot create links. One that leads outside fails the build: leaving it out would
/// deliver a package that does not work. A missing folder has no files.
pub fn list_staged_files(staged_dir: &Path) -> Result<StagedFiles, String> {
    match std::fs::symlink_metadata(staged_dir) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Err(format!("the output folder {:?} is not a folder", staged_dir)),
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(StagedFiles::default()),
        Err(e) => return Err(format!("failed to read staged dir {:?}: {}", staged_dir, e)),
    }
    let root = std::fs::canonicalize(staged_dir)
        .map_err(|e| format!("failed to read staged dir {:?}: {}", staged_dir, e))?;

    let mut out = StagedFiles::default();
    let mut linked_entries = 0usize;
    let mut pending = VecDeque::from([Folder {
        name: String::new(),
        path: root.clone(),
        via: Rc::new(Vec::new()),
    }]);
    while let Some(folder) = pending.pop_front() {
        let read_error = |e| format!("failed to read staged dir {:?}: {}", folder.name, e);
        for entry in std::fs::read_dir(&folder.path).map_err(read_error)? {
            let entry = entry.map_err(read_error)?;
            let file_name = entry.file_name().to_string_lossy().replace('\\', "/");
            if is_saves(&file_name) {
                // Never package user save files inside the portable archive so extracting
                // a newer build over an existing game folder never overwrites saves.
                continue;
            }
            let name = if folder.name.is_empty() {
                file_name
            } else {
                format!("{}/{}", folder.name, file_name)
            };
            if name.starts_with('/') || name.split('/').any(|part| part == "..") {
                return Err(format!("{:?} is not a valid name for a file of the package", name));
            }

            let mut path = entry.path();
            let mut kind = entry.file_type().map_err(read_error)?;
            let mut via = Rc::clone(&folder.via);
            if kind.is_symlink() {
                path = match resolve_link(&root, &folder.path, &path)? {
                    Linked::Inside(target) => target,
                    Linked::Missing => {
                        out.skipped
                            .push(format!("{:?}: link to a file that does not exist", name));
                        continue;
                    }
                };
                let inner = path.strip_prefix(&root).unwrap_or(&path);
                if inner.iter().any(|part| is_saves(&part.to_string_lossy())) {
                    out.skipped.push(format!("{:?}: link to saved games", name));
                    continue;
                }
                kind = std::fs::symlink_metadata(&path).map_err(read_error)?.file_type();
                if kind.is_dir() {
                    let loops = folder.path.starts_with(&path)
                        || folder.via.iter().any(|dir| dir.starts_with(&path));
                    if loops {
                        out.skipped
                            .push(format!("{:?}: link to a folder that contains it", name));
                        continue;
                    }
                    let mut dirs = folder.via.to_vec();
                    dirs.push(folder.path.clone());
                    via = Rc::new(dirs);
                }
            }
            if !folder.via.is_empty() {
                linked_entries += 1;
                if linked_entries > MAX_LINKED_ENTRIES {
                    return Err(format!(
                        "the output folder has more than {} files repeated through links to folders",
                        MAX_LINKED_ENTRIES
                    ));
                }
            }

            if kind.is_dir() {
                pending.push_back(Folder { name, path, via });
            } else if kind.is_file() {
                out.files.push(StagedFile { name, path });
            } else {
                out.skipped
                    .push(format!("{:?}: not a regular file or folder", name));
            }
        }
    }
    Ok(out)
}

/// One line for the log or an error, with the first entries that were left out.
pub fn describe_skipped(skipped: &[String]) -> Option<String> {
    const SHOWN: usize = 10;
    if skipped.is_empty() {
        return None;
    }
    let mut list = skipped[..skipped.len().min(SHOWN)].join("; ");
    if skipped.len() > SHOWN {
        list.push_str(&format!("; and {} more", skipped.len() - SHOWN));
    }
    Some(format!("Left out of the package: {}.", list))
}

fn is_saves(name: &str) -> bool {
    name.eq_ignore_ascii_case(PORTABLE_SAVES_DIR_NAME)
}

fn resolve_link(root: &Path, dir: &Path, link: &Path) -> Result<Linked, String> {
    let target = std::fs::read_link(link)
        .map_err(|e| format!("failed to read staged link {:?}: {}", link, e))?;
    let inside = match std::fs::canonicalize(link) {
        Ok(real) if real.starts_with(root) => return Ok(Linked::Inside(real)),
        Ok(_) => false,
        // It leads nowhere here, but in the container of the build it may lead to a real file
        Err(_) => without_dots(&dir.join(&target)).starts_with(root),
    };
    if inside {
        return Ok(Linked::Missing);
    }
    Err(format!(
        "The output folder has a link that leads outside of it: {:?} -> {:?}. Links must be relative and lead to files of the output folder; copy the file instead.",
        link.strip_prefix(root).unwrap_or(link),
        target
    ))
}

fn without_dots(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

impl StagedFile {
    /// Processes of the build may still be alive, so the file is checked again once open.
    pub fn open(&self) -> Result<File, String> {
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            // Opening a pipe would wait for a writer
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        let error = |e| format!("failed to open staged file {:?}: {}", self.name, e);
        let file = options.open(&self.path).map_err(error)?;
        let is_file = file.metadata().map_err(error)?.is_file();
        if !is_file || real_path(&file, &self.path).map_err(error)? != self.path {
            return Err(format!("staged file {:?} changed while it was read", self.name));
        }
        Ok(file)
    }
}

#[cfg(target_os = "linux")]
fn real_path(file: &File, _path: &Path) -> std::io::Result<PathBuf> {
    use std::os::fd::AsRawFd;
    std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

#[cfg(not(target_os = "linux"))]
fn real_path(_file: &File, path: &Path) -> std::io::Result<PathBuf> {
    std::fs::canonicalize(path)
}
