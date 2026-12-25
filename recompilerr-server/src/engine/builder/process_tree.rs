use std::time::Duration;

use tokio::process::{Child, Command};
use tokio::time::Instant;
use uuid::Uuid;

use crate::util::app_logger;

const MARKER_ENV: &str = "RECOMPILERR_PROCESS_TREE";
const TERM_GRACE: Duration = Duration::from_secs(5);
const KILL_GRACE: Duration = Duration::from_secs(5);
const POLL_INTERVAL: Duration = Duration::from_millis(100);

/// A build command with every process started from it. Build agents run their commands in new
/// sessions, so the process group alone does not find them: an inherited variable marks them all. Only Linux
/// can find them.
pub struct ProcessTree {
    root: u32,
    marker: String,
}

impl ProcessTree {
    pub fn spawn(cmd: &mut Command) -> std::io::Result<(Child, Self)> {
        let id = Uuid::new_v4().simple().to_string();
        cmd.env(MARKER_ENV, &id).kill_on_drop(true);
        #[cfg(unix)]
        cmd.process_group(0);
        let child = cmd.spawn()?;
        let tree = Self {
            root: child.id().unwrap_or_default(),
            marker: format!("{}={}", MARKER_ENV, id),
        };
        Ok((child, tree))
    }

    /// Asks every process to end, and kills the ones that are left after a few seconds.
    pub async fn stop(&self) {
        self.signal_until_gone(false, TERM_GRACE).await;
        if !self.signal_until_gone(true, KILL_GRACE).await {
            app_logger::error(
                "ProcessTree::stop",
                &format!("some processes of the build with pid={} did not stop", self.root),
            );
        }
    }

    async fn signal_until_gone(&self, kill: bool, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        let mut signalled = Vec::new();
        loop {
            let pids = self.pids();
            if pids.is_empty() {
                return true;
            }
            for &pid in &pids {
                // Once each, also for processes that start meanwhile
                if !signalled.contains(&pid) {
                    send_signal(pid, kill);
                    signalled.push(pid);
                }
            }
            if Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }
    }

    /// Live processes of the tree: marked ones, the process group, and their descendants.
    #[cfg(target_os = "linux")]
    pub(crate) fn pids(&self) -> Vec<u32> {
        let Ok(entries) = std::fs::read_dir("/proc") else {
            return Vec::new();
        };
        let processes: Vec<ProcessInfo> = entries
            .flatten()
            .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
            .filter_map(ProcessInfo::read)
            .collect();

        let mut found: Vec<u32> = processes
            .iter()
            .filter(|p| p.group == self.root || has_marker(p.pid, &self.marker))
            .map(|p| p.pid)
            .collect();
        let mut next = 0;
        while next < found.len() {
            let parent = found[next];
            for process in processes.iter().filter(|p| p.parent == parent) {
                if !found.contains(&process.pid) {
                    found.push(process.pid);
                }
            }
            next += 1;
        }
        found
    }

    /// Without `/proc`, the caller only kills the main process.
    #[cfg(not(target_os = "linux"))]
    pub(crate) fn pids(&self) -> Vec<u32> {
        let _ = &self.marker;
        Vec::new()
    }
}

#[cfg(target_os = "linux")]
struct ProcessInfo {
    pid: u32,
    parent: u32,
    group: u32,
}

#[cfg(target_os = "linux")]
impl ProcessInfo {
    /// Returns `None` for processes that already ended, zombies included.
    fn read(pid: u32) -> Option<Self> {
        let stat = std::fs::read_to_string(format!("/proc/{}/stat", pid)).ok()?;
        // "pid (name) state parent group ...", where the name can contain spaces and parentheses
        let mut fields = stat.rsplit_once(')')?.1.split_whitespace();
        if matches!(fields.next()?, "Z" | "X") {
            return None;
        }
        Some(Self {
            pid,
            parent: fields.next()?.parse().ok()?,
            group: fields.next()?.parse().ok()?,
        })
    }
}

#[cfg(target_os = "linux")]
fn has_marker(pid: u32, marker: &str) -> bool {
    std::fs::read(format!("/proc/{}/environ", pid))
        .is_ok_and(|env| env.split(|&b| b == 0).any(|var| var == marker.as_bytes()))
}

#[cfg(unix)]
fn send_signal(pid: u32, kill: bool) {
    let signal = if kill { libc::SIGKILL } else { libc::SIGTERM };
    // SAFETY: `kill` takes plain integers and has no memory effects. `pid` comes from /proc.
    unsafe {
        libc::kill(pid as libc::pid_t, signal);
    }
}

#[cfg(not(unix))]
fn send_signal(_pid: u32, _kill: bool) {}
