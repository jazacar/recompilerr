use crate::util::cpu_count::CpuCountProvider;

/// Detects the CPU cores available to this process (respects `sched_getaffinity` and Linux cgroup
/// v1/v2 CPU quotas through `std::thread::available_parallelism`).
pub fn detect_available_cpus() -> u32 {
    std::thread::available_parallelism()
        .map(|n| n.get() as u32)
        .unwrap_or(4)
        .max(1)
}

pub struct SystemCpuCount;

impl CpuCountProvider for SystemCpuCount {
    fn available_cpus(&self) -> u32 {
        detect_available_cpus()
    }
}
