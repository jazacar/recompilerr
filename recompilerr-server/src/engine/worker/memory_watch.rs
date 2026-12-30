//! Decides what to do with a build after the system kills one of its processes for lack of memory.
//! The kernel chooses the process, and others can then wait for it for ever.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// The agent is also silent and idle while it waits for the answer of the model.
pub const DEFAULT_STALL_WINDOW: Duration = Duration::from_secs(600);
/// In cores, on average over `CPU_PERIOD`. An agent and tools that only wait use less.
const BUSY_CPU_CORES: f64 = 0.05;
/// Even an idle agent uses the CPU for an instant now and then, so one sample says nothing. Real work
/// uses whole cores for longer. A shorter window is also the period.
const CPU_PERIOD: Duration = Duration::from_secs(60);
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
    last_check: Instant,
    /// CPU use of the last `CPU_PERIOD`, oldest first
    samples: VecDeque<CpuSample>,
}

#[derive(Debug)]
struct CpuSample {
    end: Instant,
    cores: f64,
    /// CPU time, in seconds
    used: f64,
}

impl MemoryWatch {
    /// `oom_kills` is the counter of the container before the job starts.
    pub fn new(oom_kills: Option<u64>, window: Duration, now: Instant) -> Self {
        Self {
            baseline: oom_kills,
            window,
            kills: 0,
            warned: None,
            last_activity: now,
            last_check: now,
            samples: VecDeque::new(),
        }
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

    /// To call every few seconds, with the average CPU use since the last call. Without a known CPU
    /// use the build never counts as idle.
    pub fn check(
        &mut self,
        oom_kills: Option<u64>,
        cpu_cores: Option<f32>,
        now: Instant,
    ) -> MemoryAction {
        if self.count(oom_kills) || cpu_cores.is_none() {
            self.last_activity = now;
        }
        if let Some(worked_at) = self.last_work(cpu_cores, now) {
            self.last_activity = self.last_activity.max(worked_at);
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

    /// Adds a sample. If the average of the period is the one of a build that works, returns when it
    /// last did: not now, so that work that ended does not delay the stop.
    fn last_work(&mut self, cpu_cores: Option<f32>, now: Instant) -> Option<Instant> {
        let period = CPU_PERIOD.min(self.window);
        let elapsed = now.saturating_duration_since(self.last_check).min(period);
        self.last_check = now;
        if let Some(cores) = cpu_cores.map(f64::from) {
            self.samples.push_back(CpuSample { end: now, cores, used: cores * elapsed.as_secs_f64() });
        }
        self.samples.retain(|sample| now.saturating_duration_since(sample.end) < period);
        let used: f64 = self.samples.iter().map(|sample| sample.used).sum();
        if used < BUSY_CPU_CORES * period.as_secs_f64() {
            return None;
        }
        self.samples.iter().rev().find(|s| s.cores >= BUSY_CPU_CORES).map(|sample| sample.end)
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
