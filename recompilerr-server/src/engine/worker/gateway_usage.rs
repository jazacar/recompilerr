/// A build could send any number of requests, and this goes to the log.
const MAX_REASONS: usize = 5;

/// What happened with the model requests of a job.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GatewayUsage {
    pub answered: u32,
    /// Errors of the model service, or no answer
    pub failed: u32,
    /// Never sent to the service
    pub refused: u32,
    /// Why the first ones were refused
    pub reasons: Vec<String>,
}

impl GatewayUsage {
    pub fn refuse(&mut self, reason: String) {
        self.refused += 1;
        if self.reasons.len() < MAX_REASONS {
            self.reasons.push(reason);
        }
    }
}
