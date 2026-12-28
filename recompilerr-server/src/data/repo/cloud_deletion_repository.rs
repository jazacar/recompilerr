use async_trait::async_trait;
use chrono::{DateTime, Utc};

use crate::data::model::cloud_deletion::CloudDeletion;
use crate::data::repo::repo_error::RepoError;

#[async_trait]
pub trait CloudDeletionRepository: Send + Sync {
    /// Adds a deletion, or replaces the one of the same file.
    async fn save(&self, deletion: &CloudDeletion) -> Result<(), RepoError>;

    /// The deletion that has waited longest among those whose URI starts with `uri_prefix` and whose time
    /// has come. In the same step, it is put off until `busy_until`, so that nobody else takes it.
    async fn take_due(
        &self,
        uri_prefix: &str,
        now: DateTime<Utc>,
        busy_until: DateTime<Utc>,
    ) -> Result<Option<CloudDeletion>, RepoError>;

    /// Makes every deletion due.
    async fn make_all_due(&self, now: DateTime<Utc>) -> Result<(), RepoError>;

    async fn remove(&self, uri: &str) -> Result<(), RepoError>;

    async fn list(&self) -> Result<Vec<CloudDeletion>, RepoError>;
}
