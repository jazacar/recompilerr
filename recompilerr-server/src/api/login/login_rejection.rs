use std::time::Duration;

/// A login refused without checking its password
#[derive(Debug, PartialEq, Eq)]
pub struct LoginRejection {
    pub retry_after: Duration,
    /// First refusal of this delay. Only this one is logged, so that a flood cannot fill the disk.
    pub first: bool,
}
