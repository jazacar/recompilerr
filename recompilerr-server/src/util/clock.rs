use std::time::Instant;

/// Source of the current time, so that tests can move it forward without waiting.
pub trait Clock: Send + Sync {
    fn now(&self) -> Instant;
}
