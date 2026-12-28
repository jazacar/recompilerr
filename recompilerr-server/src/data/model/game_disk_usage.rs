/// Disk use of the builds of a game, without the copies of its ROM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameDiskUsage {
    pub game_id: String,
    /// Most that its folder has used, caches included
    pub peak_bytes: u64,
    /// The same for a build that started without caches
    pub clean_peak_bytes: Option<u64>,
    /// False if no build of every platform has reached its end, so the next one can need more
    pub is_complete: bool,
    pub last_used_at: String,
}

impl GameDiskUsage {
    /// Adds what a build used. Only one that finished every platform can lower the numbers, and only
    /// half of the way: files that it deleted between two reads were not seen.
    pub fn after_build(
        previous: Option<Self>,
        game_id: &str,
        peak_bytes: u64,
        was_clean: bool,
        finished_all: bool,
        now: String,
    ) -> Self {
        let previous = previous.unwrap_or(Self {
            game_id: game_id.to_string(),
            peak_bytes: 0,
            clean_peak_bytes: None,
            is_complete: false,
            last_used_at: String::new(),
        });
        let after = |known: u64| peak_bytes.max(known - known.saturating_sub(peak_bytes) / 2);
        let peak =
            if finished_all { after(previous.peak_bytes) } else { peak_bytes.max(previous.peak_bytes) };
        let clean_peak_bytes = if finished_all && was_clean {
            Some(previous.clean_peak_bytes.map_or(peak_bytes, after))
        } else {
            previous.clean_peak_bytes
        };
        Self {
            game_id: previous.game_id,
            peak_bytes: peak,
            clean_peak_bytes,
            is_complete: previous.is_complete || finished_all,
            last_used_at: now,
        }
    }
}
