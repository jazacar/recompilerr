/// The only file that a link opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadTarget {
    Build { game_id: String, artifact_id: String },
    BuildLog { game_id: String, log_id: String },
}
