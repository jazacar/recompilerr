/// Source of available CPU cores, so that tests can simulate host, VM or container core changes.
pub trait CpuCountProvider: Send + Sync {
    fn available_cpus(&self) -> u32;
}
