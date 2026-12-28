//! The folder shared with the worker, `<WORKER_DIR>`. Only the server can change these folders, and
//! with their permissions it decides what the worker can reach:
//!
//! - `control/`: the lock and the socket. Open only while the worker connects.
//! - `input/<job>/`: ROM, keys and firmware of the running job. The worker can only read it.
//! - `games/<game>/`: closed, except for the game that is being built. Inside it, `<game>/` belongs
//!   to the worker and has the same content as a work folder of the local runner.

use std::fs::{File, Permissions};
use std::io::ErrorKind;
use std::os::unix::fs::{chown, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use tokio::net::UnixListener;

use crate::engine::builder::work_cleaner::{is_plain_name, remove_path, REPO_DIR};

/// User and group of the worker in `docker-compose.yml`, with the same number
pub const WORKER_USER: u32 = 10001;

const CLOSED: u32 = 0o700;
/// For the group, which is the one of the worker
const OPEN: u32 = 0o750;
/// The game has files of a job that were not cleaned.
const UNCLEAN_MARK: &str = "unclean";

#[derive(Debug, Clone)]
pub struct WorkerLayout {
    root: PathBuf,
    user: u32,
    group: u32,
}

impl WorkerLayout {
    pub fn new(root: &Path) -> Self {
        Self::with_worker(root, WORKER_USER, WORKER_USER)
    }

    /// For tests, which cannot change the owner of a file.
    pub fn with_worker(root: &Path, user: u32, group: u32) -> Self {
        Self { root: root.to_path_buf(), user, group }
    }

    pub fn user(&self) -> u32 {
        self.user
    }

    pub fn group(&self) -> u32 {
        self.group
    }

    pub fn control_dir(&self) -> PathBuf {
        self.root.join("control")
    }

    pub fn lock_path(&self) -> PathBuf {
        self.control_dir().join("lock")
    }

    pub fn socket_path(&self) -> PathBuf {
        self.control_dir().join("server.sock")
    }

    /// The worker must never be able to read it.
    pub fn closed_dir(&self) -> PathBuf {
        self.root.join("closed")
    }

    fn input_dir(&self) -> PathBuf {
        self.root.join("input")
    }

    fn games_dir(&self) -> PathBuf {
        self.root.join("games")
    }

    /// The work folder for the job of a game, which contains the folder of that game.
    pub fn game_root(&self, game_id: &str) -> PathBuf {
        self.games_dir().join(game_id)
    }

    /// Creates the folders and checks that the disk enforces owners, permissions and locks: some
    /// network disks accept the changes and ignore them.
    pub fn prepare(&self) -> Result<(), String> {
        // SAFETY: geteuid has no arguments and cannot fail
        let user = unsafe { libc::geteuid() };
        if user != 0 && user != self.user {
            return Err(format!(
                "the server must run as root to separate the builds of each game, and it runs as user {}",
                user
            ));
        }
        std::fs::create_dir_all(&self.root).map_err(|e| self.error(&self.root, e))?;
        self.set(&self.root, None, 0o755)?;
        for (dir, mode) in [
            (self.control_dir(), CLOSED),
            (self.closed_dir(), CLOSED),
            (self.input_dir(), 0o755),
            (self.games_dir(), 0o755),
        ] {
            create_dir(&dir)?;
            self.set(&dir, None, mode)?;
        }
        std::fs::write(self.closed_dir().join("test"), "closed")
            .map_err(|e| self.error(&self.closed_dir(), e))?;

        let probe = self.games_dir().join(".probe");
        remove_path(&probe)?;
        create_dir(&probe)?;
        self.set(&probe, Some(self.user), CLOSED)?;
        remove_path(&probe)?;

        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.lock_path())
            .map_err(|e| self.error(&self.lock_path(), e))?;
        self.set(&self.lock_path(), None, 0o660)?;
        if lock.try_lock().is_ok() && self.is_worker_dead() {
            return Err(format!("the disk of {:?} does not support file locks", self.root));
        }
        Ok(())
    }

    fn error(&self, path: &Path, err: impl std::fmt::Display) -> String {
        format!("cannot prepare {:?} for the build worker: {}", path, err)
    }

    /// Sets owner and permissions and reads them again. The group is always the one of the worker.
    fn set(&self, path: &Path, owner: Option<u32>, mode: u32) -> Result<(), String> {
        let meta = std::fs::symlink_metadata(path).map_err(|e| self.error(path, e))?;
        if meta.is_symlink() {
            return Err(self.error(path, "it is a link"));
        }
        // SAFETY: geteuid has no arguments and cannot fail
        let owner = owner.unwrap_or(unsafe { libc::geteuid() });
        chown(path, Some(owner), Some(self.group)).map_err(|e| self.error(path, e))?;
        std::fs::set_permissions(path, Permissions::from_mode(mode))
            .map_err(|e| self.error(path, e))?;
        let meta = std::fs::symlink_metadata(path).map_err(|e| self.error(path, e))?;
        if (meta.uid(), meta.gid(), meta.mode() & 0o7777) != (owner, self.group, mode) {
            return Err(self.error(path, "this disk ignores owners and permissions"));
        }
        Ok(())
    }

    /// The main process of the worker holds the lock while it lives, and the kernel releases it
    /// when that process ends, however it ends.
    pub fn is_worker_dead(&self) -> bool {
        File::open(self.lock_path()).is_ok_and(|lock| lock.try_lock_shared().is_ok())
    }

    /// Lets the worker connect. Only while no build can be alive, because a build could pretend to
    /// be the worker.
    pub fn open_door(&self) -> Result<UnixListener, String> {
        let socket = self.socket_path();
        remove_path(&socket)?;
        let listener = UnixListener::bind(&socket).map_err(|e| self.error(&socket, e))?;
        self.set(&socket, None, 0o660)?;
        self.set(&self.control_dir(), None, OPEN)?;
        Ok(listener)
    }

    pub fn close_door(&self) -> Result<(), String> {
        self.set(&self.control_dir(), None, CLOSED)?;
        remove_path(&self.socket_path())
    }

    /// Opens the folder of a game, after closing all others.
    pub fn open_game(&self, game_id: &str) -> Result<(), String> {
        if !is_plain_name(game_id) {
            return Err(format!("{:?} is not a valid name for a work folder", game_id));
        }
        self.close_games()?;
        let root = self.game_root(game_id);
        create_dir(&root)?;
        let own = root.join(game_id);
        create_dir(&own)?;
        self.set(&own, Some(self.user), CLOSED)?;
        let mark = root.join(UNCLEAN_MARK);
        std::fs::write(&mark, "").map_err(|e| self.error(&mark, e))?;
        self.set(&root, None, OPEN)
    }

    pub fn close_games(&self) -> Result<(), String> {
        for game_id in self.games()? {
            self.set(&self.game_root(&game_id), None, CLOSED)?;
        }
        Ok(())
    }

    fn games(&self) -> Result<Vec<String>, String> {
        let entries =
            std::fs::read_dir(self.games_dir()).map_err(|e| self.error(&self.games_dir(), e))?;
        Ok(entries.flatten().filter_map(|entry| entry.file_name().into_string().ok()).collect())
    }

    pub fn unclean_games(&self) -> Vec<String> {
        let mut games = self.games().unwrap_or_default();
        games.retain(|id| self.is_unclean(id));
        games
    }

    pub fn is_unclean(&self, game_id: &str) -> bool {
        self.game_root(game_id).join(UNCLEAN_MARK).exists()
    }

    pub fn mark_clean(&self, game_id: &str) -> Result<(), String> {
        remove_path(&self.game_root(game_id).join(UNCLEAN_MARK))
    }

    /// Marks any game folder that still has a legacy `repo` entry as unclean so the next worker
    /// migrates or removes it automatically on server startup. Checks via `symlink_metadata` only
    /// and never follows symlinks.
    pub fn mark_legacy_repos_unclean(&self) -> Result<(), String> {
        for game_id in self.games()? {
            if !is_plain_name(&game_id) {
                continue;
            }
            let root = self.game_root(&game_id);
            if !std::fs::symlink_metadata(&root).is_ok_and(|m| m.is_dir()) {
                continue;
            }
            let own = root.join(&game_id);
            if !std::fs::symlink_metadata(&own).is_ok_and(|m| m.is_dir()) {
                continue;
            }
            if std::fs::symlink_metadata(own.join(REPO_DIR)).is_ok() {
                let mark = root.join(UNCLEAN_MARK);
                std::fs::write(&mark, "").map_err(|e| self.error(&mark, e))?;
            }
        }
        Ok(())
    }

    /// Only while the folder is closed or no build is running.
    pub fn remove_game(&self, game_id: &str) -> Result<(), String> {
        if !is_plain_name(game_id) || !self.game_root(game_id).exists() {
            return Ok(());
        }
        self.set(&self.game_root(game_id), None, CLOSED)?;
        remove_path(&self.game_root(game_id))
    }

    pub fn create_input(&self) -> Result<PathBuf, String> {
        self.remove_inputs()?;
        let dir = self.input_dir().join(uuid::Uuid::new_v4().simple().to_string());
        create_dir(&dir)?;
        self.set(&dir, None, OPEN)?;
        Ok(dir)
    }

    /// Lets the worker read a file or folder that the server has just created in the input.
    pub fn share_input(&self, path: &Path) -> Result<(), String> {
        self.set(path, None, if path.is_dir() { OPEN } else { 0o640 })
    }

    /// There is one job at a time, so all of them are old.
    pub fn remove_inputs(&self) -> Result<(), String> {
        let entries =
            std::fs::read_dir(self.input_dir()).map_err(|e| self.error(&self.input_dir(), e))?;
        for entry in entries.flatten() {
            remove_path(&entry.path())?;
        }
        Ok(())
    }
}

fn create_dir(dir: &Path) -> Result<(), String> {
    match std::fs::create_dir(dir) {
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            let is_dir = std::fs::symlink_metadata(dir).is_ok_and(|meta| meta.is_dir());
            if is_dir { Ok(()) } else { Err(format!("{:?} is not a folder", dir)) }
        }
        Err(e) => Err(format!("cannot create {:?}: {}", dir, e)),
        Ok(()) => Ok(()),
    }
}
