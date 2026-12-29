//! Decides what to do with a build after the system kills one of its processes for lack of memory.
//! The kernel chooses the process, and others can then wait for it for ever.

use std::time::{Duration, Instant};

/// The agent is also silent and idle while it waits for the answer of the model.
pub const DEFAULT_STALL_WINDOW: Duration = Duration::from_secs(600);
/// In cores. An agent and tools that only wait use less.
const IDLE_CPU_CORES: f32 = 0.05;
/// Later kills are counted in one warning.
const WARNING_INTERVAL: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryAction {
    Nothing,
    /// With the processes killed since the job started
    Warn(u64),
    Stop,
}

#[derive(Debug)]
pub struct MemoryWatch {
    /// The counter can come from an earlier job. Without it nothing is watched.
    baseline: Option<u64>,
    window: Duration,
    kills: u64,
    warned: Option<(u64, Instant)>,
    last_activity: Instant,
}

impl MemoryWatch {
    /// `oom_kills` is the counter of the container before the job starts.
    pub fn new(oom_kills: Option<u64>, window: Duration, now: Instant) -> Self {
        Self { baseline: oom_kills, window, kills: 0, warned: None, last_activity: now }
    }

    /// The value of `RECOMPILERR_OOM_STALL_SECS`.
    pub fn parse_window(secs: Option<&str>) -> Duration {
        secs.and_then(|text| text.trim().parse().ok())
            .filter(|secs| *secs > 0)
            .map_or(DEFAULT_STALL_WINDOW, Duration::from_secs)
    }

    pub fn window(&self) -> Duration {
        self.window
    }

    pub fn has_kills(&self) -> bool {
        self.kills > 0
    }

    /// The job said something.
    pub fn saw_event(&mut self, now: Instant) {
        self.last_activity = now;
    }

    /// To call every few seconds. Without a known CPU use the build never counts as idle.
    pub fn check(
        &mut self,
        oom_kills: Option<u64>,
        cpu_cores: Option<f32>,
        now: Instant,
    ) -> MemoryAction {
        if self.count(oom_kills) || cpu_cores.is_none_or(|cores| cores >= IDLE_CPU_CORES) {
            self.last_activity = now;
        }
        if !self.has_kills() {
            return MemoryAction::Nothing;
        }
        if now.saturating_duration_since(self.last_activity) >= self.window {
            return MemoryAction::Stop;
        }
        let is_due = self.warned.is_none_or(|(kills, at)| {
            kills < self.kills && now.saturating_duration_since(at) >= WARNING_INTERVAL
        });
        if !is_due {
            return MemoryAction::Nothing;
        }
        self.warned = Some((self.kills, now));
        MemoryAction::Warn(self.kills)
    }

    /// The last look, once the job has ended. Returns the kills if no warning said that there were any.
    pub fn finish(&mut self, oom_kills: Option<u64>) -> Option<u64> {
        self.count(oom_kills);
        (self.has_kills() && self.warned.is_none()).then_some(self.kills)
    }

    /// Returns true if there are new kills.
    fn count(&mut self, oom_kills: Option<u64>) -> bool {
        let (Some(baseline), Some(now)) = (self.baseline, oom_kills) else {
            return false;
        };
        let kills = now.saturating_sub(baseline);
        let is_new = kills > self.kills;
        self.kills = self.kills.max(kills);
        is_new
    }
}
