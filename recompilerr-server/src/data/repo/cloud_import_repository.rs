use async_trait::async_trait;

use crate::data::model::cloud_import::CloudImport;
use crate::data::repo::repo_error::RepoError;

/// How many imports are kept, besides the ones that are running
pub const KEPT_IMPORTS: usize = 50;

#[async_trait]
pub trait CloudImportRepository: Send + Sync {
    /// Adds an import, or replaces the one with its ID, and forgets the oldest ones.
    async fn save(&self, import: &CloudImport) -> Result<(), RepoError>;

    /// The newest first.
    async fn list(&self) -> Result<Vec<CloudImport>, RepoError>;
}
