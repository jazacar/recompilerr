//! CPU usage sampling helpers for isolated worker containers (cgroup v2/v1), local build
//! process trees (`/proc/<pid>/stat` on Linux) and containers of the Docker runner
//! (`docker stats`). All parsers and math helpers are pure and platform-independent so they can be
//! unit-tested cleanly on any OS.

#[cfg(target_os = "linux")]
use std::path::Path;

/// Parsed CPU tick counters and process relationships from `/proc/<pid>/stat`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcStatCpu {
    pub ppid: u32,
    pub pgrp: u32,
    pub utime: u64,
    pub stime: u64,
    pub cutime: u64,
    pub cstime: u64,
}

impl ProcStatCpu {
    /// Total CPU ticks for this process and any waited-for children it already reaped.
    pub fn total_ticks(self) -> u64 {
        self.utime
            .saturating_add(self.stime)
            .saturating_add(self.cutime)
            .saturating_add(self.cstime)
    }

    /// CPU ticks spent by this process alone (`utime + stime`).
    pub fn self_ticks(self) -> u64 {
        self.utime.saturating_add(self.stime)
    }
}

/// Extracts `usage_usec` (total CPU time in microseconds) from cgroup v2 `cpu.stat` content.
pub fn parse_cgroup_v2_cpu_stat(content: &str) -> Option<u64> {
    for line in content.lines() {
        let mut parts = line.split_whitespace();
        if parts.next() == Some("usage_usec") {
            return parts.next()?.parse::<u64>().ok();
        }
    }
    None
}

/// Extracts CPU time in microseconds from cgroup v1 `cpuacct.usage` content (nanoseconds).
pub fn parse_cgroup_v1_cpuacct_usage_usec(content: &str) -> Option<u64> {
    let nsec = content.trim().parse::<u64>().ok()?;
    Some(nsec / 1_000)
}

/// Extracts the cores in use from the `{{.CPUPerc}}` of `docker stats`, where 100% is one core.
/// Returns `None` if it has no value, which Docker shows as `--`.
pub fn parse_docker_stats_cpu_cores(content: &str) -> Option<f32> {
    let percent = content.trim().strip_suffix('%')?.parse::<f32>().ok()?;
    (percent.is_finite() && percent >= 0.0).then_some(percent / 100.0)
}

/// Extracts the relative cgroup v2 path from `/proc/self/cgroup` (e.g. `0::/docker/abc` -> `"docker/abc"`).
pub fn parse_proc_self_cgroup_v2_rel_path(content: &str) -> Option<&str> {
    for line in content.lines() {
        if let Some(raw_path) = line.strip_prefix("0::") {
            let trimmed = raw_path.trim().trim_start_matches('/');
            if trimmed.split('/').any(|seg| seg == "..") {
                return None;
            }
            return Some(trimmed);
        }
    }
    None
}

/// Parses CPU tick counters and process group / parent from `/proc/<pid>/stat` content.
/// Returns `None` for malformed lines or dead/zombie processes (`Z` / `X`).
pub fn parse_proc_stat_cpu(content: &str) -> Option<ProcStatCpu> {
    // Format: "pid (comm) state ppid pgrp ... utime stime cutime cstime ..."
    // `comm` may contain spaces and parentheses, so split after the final ')'.
    let rest = content.rsplit_once(')')?.1;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    if fields.len() < 15 {
        return None;
    }
    if matches!(fields[0], "Z" | "X") {
        return None;
    }
    Some(ProcStatCpu {
        ppid: fields[1].parse().ok()?,
        pgrp: fields[2].parse().ok()?,
        utime: fields[11].parse().ok()?,
        stime: fields[12].parse().ok()?,
        cutime: fields[13].parse().ok()?,
        cstime: fields[14].parse().ok()?,
    })
}

/// Converts Linux scheduler clock ticks into microseconds without overflowing.
pub fn ticks_to_usec(ticks: u64, ticks_per_sec: u64) -> u64 {
    if ticks_per_sec == 0 {
        return 0;
    }
    ((ticks as u128).saturating_mul(1_000_000) / (ticks_per_sec as u128)).min(u64::MAX as u128)
        as u64
}

/// Computes the average number of CPU cores actively used across an elapsed wall-clock interval.
/// Returns `0.0` for non-positive/non-finite intervals or counter regressions.
pub fn compute_cpu_cores_used(prev_usec: u64, curr_usec: u64, elapsed_secs: f64) -> f32 {
    if !elapsed_secs.is_finite() || elapsed_secs <= 0.0 || curr_usec < prev_usec {
        return 0.0;
    }
    let delta_usec = curr_usec - prev_usec;
    let cores = (delta_usec as f64) / (elapsed_secs * 1_000_000.0);
    if cores.is_finite() && cores >= 0.0 {
        cores as f32
    } else {
        0.0
    }
}

/// Converts a floating-point core count into integer milli-cores (1 core = 1000).
pub fn cores_to_milli_cores(cores: f32) -> u32 {
    if !cores.is_finite() || cores <= 0.0 {
        return 0;
    }
    let scaled = (cores as f64 * 1000.0).round();
    if scaled >= u32::MAX as f64 {
        u32::MAX
    } else {
        scaled as u32
    }
}

/// Reads a file of the cgroup v2 of this process, such as `cpu.stat`. A container usually sees its own
/// cgroup as the root one, so that is the second place to look.
#[cfg(target_os = "linux")]
pub fn read_cgroup_v2<T>(file: &str, parse: impl Fn(&str) -> Option<T>) -> Option<T> {
    let root = Path::new("/sys/fs/cgroup");
    let own = std::fs::read_to_string("/proc/self/cgroup")
        .ok()
        .and_then(|content| parse_proc_self_cgroup_v2_rel_path(&content).map(|rel| root.join(rel)));
    own.into_iter()
        .chain([root.to_path_buf()])
        .find_map(|dir| parse(&std::fs::read_to_string(dir.join(file)).ok()?))
}

#[cfg(not(target_os = "linux"))]
pub fn read_cgroup_v2<T>(_file: &str, _parse: impl Fn(&str) -> Option<T>) -> Option<T> {
    None
}

/// Reads cumulative CPU usage in microseconds from the current container's cgroup (v2 or v1).
#[cfg(target_os = "linux")]
pub fn read_cgroup_cpu_usage_usec() -> Option<u64> {
    if let Some(usec) = read_cgroup_v2("cpu.stat", parse_cgroup_v2_cpu_stat) {
        return Some(usec);
    }
    for path in [
        "/sys/fs/cgroup/cpuacct/cpuacct.usage",
        "/sys/fs/cgroup/cpu,cpuacct/cpuacct.usage",
    ] {
        if let Ok(content) = std::fs::read_to_string(path) {
            if let Some(usec) = parse_cgroup_v1_cpuacct_usage_usec(&content) {
                return Some(usec);
            }
        }
    }
    None
}

#[cfg(not(target_os = "linux"))]
pub fn read_cgroup_cpu_usage_usec() -> Option<u64> {
    None
}

/// Reads cumulative CPU time in microseconds for a worker container (cgroup primary, `/proc` fallback).
#[cfg(target_os = "linux")]
pub fn read_container_cpu_usage_usec() -> Option<u64> {
    if let Some(usec) = read_cgroup_cpu_usage_usec() {
        return Some(usec);
    }
    let entries = std::fs::read_dir("/proc").ok()?;
    let mut total_ticks = 0u64;
    let mut read_any = false;
    for pid in entries
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
    {
        let Ok(content) = std::fs::read_to_string(format!("/proc/{}/stat", pid)) else {
            continue;
        };
        let Some(stat) = parse_proc_stat_cpu(&content) else {
            continue;
        };
        if pid == 1 {
            // PID 1 is the container supervisor: include only reaped child ticks.
            total_ticks = total_ticks
                .saturating_add(stat.cutime)
                .saturating_add(stat.cstime);
        } else {
            total_ticks = total_ticks.saturating_add(stat.total_ticks());
            read_any = true;
        }
    }
    read_any.then(|| ticks_to_usec(total_ticks, clock_ticks_per_sec()))
}

#[cfg(not(target_os = "linux"))]
pub fn read_container_cpu_usage_usec() -> Option<u64> {
    None
}

/// Reads cumulative CPU time in microseconds across a known set of live process IDs.
#[cfg(target_os = "linux")]
pub fn read_pids_cpu_usage_usec(pids: &[u32]) -> Option<u64> {
    if pids.is_empty() {
        return None;
    }
    let mut total_ticks = 0u64;
    let mut read_any = false;
    for &pid in pids {
        let Ok(content) = std::fs::read_to_string(format!("/proc/{}/stat", pid)) else {
            continue;
        };
        if let Some(stat) = parse_proc_stat_cpu(&content) {
            total_ticks = total_ticks.saturating_add(stat.total_ticks());
            read_any = true;
        }
    }
    read_any.then(|| ticks_to_usec(total_ticks, clock_ticks_per_sec()))
}

#[cfg(not(target_os = "linux"))]
pub fn read_pids_cpu_usage_usec(_pids: &[u32]) -> Option<u64> {
    None
}

/// Reads cumulative CPU time in microseconds for a process group and its live descendants.
#[cfg(target_os = "linux")]
pub fn read_process_group_cpu_usage_usec(pgrp: u32) -> Option<u64> {
    if pgrp == 0 {
        return None;
    }
    let entries = std::fs::read_dir("/proc").ok()?;
    let processes: Vec<(u32, ProcStatCpu)> = entries
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        .filter_map(|pid| {
            let content = std::fs::read_to_string(format!("/proc/{}/stat", pid)).ok()?;
            Some((pid, parse_proc_stat_cpu(&content)?))
        })
        .collect();

    let mut found: Vec<u32> = processes
        .iter()
        .filter(|(_, stat)| stat.pgrp == pgrp)
        .map(|(pid, _)| *pid)
        .collect();
    let mut idx = 0;
    while idx < found.len() {
        let parent = found[idx];
        for (pid, stat) in &processes {
            if stat.ppid == parent && !found.contains(pid) {
                found.push(*pid);
            }
        }
        idx += 1;
    }
    if found.is_empty() {
        return None;
    }
    let total_ticks: u64 = processes
        .iter()
        .filter(|(pid, _)| found.contains(pid))
        .fold(0u64, |acc, (_, stat)| acc.saturating_add(stat.total_ticks()));
    Some(ticks_to_usec(total_ticks, clock_ticks_per_sec()))
}

#[cfg(not(target_os = "linux"))]
pub fn read_process_group_cpu_usage_usec(_pgrp: u32) -> Option<u64> {
    None
}

#[cfg(target_os = "linux")]
fn clock_ticks_per_sec() -> u64 {
    // SAFETY: `sysconf(_SC_CLK_TCK)` is a read-only POSIX query with no memory side effects.
    let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    if hz > 0 { hz as u64 } else { 100 }
}
