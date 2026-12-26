use std::time::Duration;

#[derive(Debug, Clone)]
pub struct WorkerTimings {
    /// Between the end of the main process of the worker, seen as a released lock, and the moment
    /// when all its other processes are dead for sure. The kernel kills them right away.
    pub after_exit: Duration,
    /// How long a job waits for a worker that does not answer
    pub ready: Duration,
    /// For the processes of a build to stop
    pub stop: Duration,
    /// For the worker to clean the folder of a game
    pub clean: Duration,
    pub ping: Duration,
    /// Without any message, not even an answer to a ping
    pub silence: Duration,
    pub disk_check: Duration,
    /// Minimum spacing between forwarded CPU metric samples from an untrusted worker
    pub min_metrics_interval: Duration,
}

impl Default for WorkerTimings {
    fn default() -> Self {
        Self {
            after_exit: Duration::from_secs(5),
            ready: Duration::from_secs(5 * 60),
            stop: Duration::from_secs(60),
            clean: Duration::from_secs(15 * 60),
            ping: Duration::from_secs(15),
            silence: Duration::from_secs(2 * 60),
            disk_check: Duration::from_secs(10),
            min_metrics_interval: Duration::from_millis(1500),
        }
    }
}
