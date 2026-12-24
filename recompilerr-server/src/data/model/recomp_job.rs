/// A build job that is waiting or running, as stored to survive a restart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecompJob {
    pub game_id: String,
    /// Runs during quiet hours too.
    pub force: bool,
    /// Times it was started. It is deleted when it ends, so after a restart these are interruptions.
    pub starts: u32,
}
