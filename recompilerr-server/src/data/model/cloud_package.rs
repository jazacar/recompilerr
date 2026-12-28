use chrono::{DateTime, Utc};

use crate::data::model::build_artifact::BuildArtifact;

/// A finished build whose package waits on the disk of the server until it is in the cloud.
#[derive(Debug, Clone)]
pub struct CloudPackage {
    /// What the library gets once the package is stored. Its `file_path` is empty until then
    pub build: BuildArtifact,
    /// How the URI of all the files of its storage starts
    pub uri_prefix: String,
    /// Times that the upload failed
    pub attempts: u32,
    pub next_attempt_at: DateTime<Utc>,
    pub last_error: Option<String>,
}
