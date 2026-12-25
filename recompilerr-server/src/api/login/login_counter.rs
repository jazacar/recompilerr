use std::time::{Duration, Instant};

/// Failed logins of one address, or of one username from one address.
#[derive(Debug)]
pub struct LoginCounter {
    pub failures: u32,
    pub blocked_until: Option<Instant>,
    /// Whether the current delay is already in the log
    pub reported: bool,
    last_attempt: Instant,
}

impl LoginCounter {
    pub fn new(now: Instant) -> Self {
        Self {
            failures: 0,
            blocked_until: None,
            reported: false,
            last_attempt: now,
        }
    }

    pub fn is_expired(&self, now: Instant, reset_after: Duration) -> bool {
        let last = self.blocked_until.map_or(self.last_attempt, |b| b.max(self.last_attempt));
        now.saturating_duration_since(last) >= reset_after
    }

    /// Time left of the current delay
    pub fn wait(&self, now: Instant) -> Option<Duration> {
        self.blocked_until
            .map(|until| until.saturating_duration_since(now))
            .filter(|wait| !wait.is_zero())
    }

    pub fn block(&mut self, now: Instant, delay: Option<Duration>) {
        self.last_attempt = now;
        self.blocked_until = delay.map(|d| now + d);
        self.reported = false;
    }

    /// Takes back failures, and the delay if it is still the one that `block` set for them.
    pub fn forgive(&mut self, failures: u32, block: Option<Instant>) {
        self.failures = self.failures.saturating_sub(failures);
        if self.blocked_until == block {
            self.blocked_until = None;
        }
    }
}
