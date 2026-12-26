use std::sync::atomic::{AtomicU32, Ordering};

use recompilerr_server::util::cpu_count::CpuCountProvider;

/// CPU count provider whose reported core count can be adjusted dynamically by tests.
pub struct FakeCpuCount {
    cores: AtomicU32,
}

impl FakeCpuCount {
    pub fn new(cores: u32) -> Self {
        Self {
            cores: AtomicU32::new(cores),
        }
    }

    pub fn set(&self, cores: u32) {
        self.cores.store(cores, Ordering::SeqCst);
    }
}

impl CpuCountProvider for FakeCpuCount {
    fn available_cpus(&self) -> u32 {
        self.cores.load(Ordering::SeqCst)
    }
}
