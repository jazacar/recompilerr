use std::time::Duration;

/// How many failed logins are allowed, and how long to wait after that.
#[derive(Debug, Clone)]
pub struct LoginLimits {
    /// Failures of one username from one address before the first delay. `0` disables this limit.
    pub max_failures: u32,
    /// Failures from one address, for any username, before the first delay. `0` disables this limit.
    pub max_failures_per_address: u32,
    /// First delay. It doubles with every further failure.
    pub base_delay: Duration,
    pub max_delay: Duration,
    /// Failures are forgotten after this time without attempts, counted from the end of the delay.
    pub reset_after: Duration,
    /// Addresses with their own counters. The rest share a fixed number of counters.
    pub max_addresses: usize,
}

impl LoginLimits {
    /// Delay that follows the failure number `failures`, if any.
    pub fn delay(&self, max_failures: u32, failures: u32) -> Option<Duration> {
        if max_failures == 0 || failures < max_failures {
            return None;
        }
        let doublings = (failures - max_failures).min(31);
        Some(self.base_delay.saturating_mul(1 << doublings).min(self.max_delay))
    }
}

impl Default for LoginLimits {
    fn default() -> Self {
        Self {
            max_failures: 5,
            max_failures_per_address: 20,
            base_delay: Duration::from_secs(5),
            max_delay: Duration::from_secs(15 * 60),
            reset_after: Duration::from_secs(60 * 60),
            max_addresses: 10_000,
        }
    }
}
