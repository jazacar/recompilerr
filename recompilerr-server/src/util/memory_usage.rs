//! Memory limit and out-of-memory kills of the container, from cgroup v2. Without it, or outside
//! Linux, nothing is known. The parsers are pure.

use crate::util::cpu_usage::read_cgroup_v2;

/// Extracts from `memory.events` how many processes the system killed for lack of memory.
pub fn parse_memory_events_oom_kill(content: &str) -> Option<u64> {
    content.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        (parts.next() == Some("oom_kill")).then(|| parts.next()?.parse().ok())?
    })
}

/// Extracts the bytes of `memory.max`. Returns `None` if it is `max`, which is no limit.
pub fn parse_memory_max(content: &str) -> Option<u64> {
    content.trim().parse().ok()
}

/// Extracts the RAM of the host in bytes from `/proc/meminfo`.
pub fn parse_meminfo_total(content: &str) -> Option<u64> {
    let value = content.lines().find_map(|line| line.strip_prefix("MemTotal:"))?;
    let kib: u64 = value.trim().strip_suffix("kB")?.trim().parse().ok()?;
    kib.checked_mul(1024)
}

/// The memory that the processes of the container can really use together: its limit can be higher
/// than the RAM of the host.
pub fn effective_memory_limit(max: Option<u64>, host_total: Option<u64>) -> Option<u64> {
    max.into_iter().chain(host_total).min().filter(|bytes| *bytes > 0)
}

/// How many processes of this container the system has killed for lack of memory since it started.
pub fn read_oom_kills() -> Option<u64> {
    read_cgroup_v2("memory.events", parse_memory_events_oom_kill)
}

/// In bytes.
pub fn read_memory_limit() -> Option<u64> {
    read_oom_kills()?; // without cgroup v2 there may be another limit, which is not known
    let host_total = std::fs::read_to_string("/proc/meminfo").ok();
    effective_memory_limit(
        read_cgroup_v2("memory.max", parse_memory_max),
        host_total.as_deref().and_then(parse_meminfo_total),
    )
}
