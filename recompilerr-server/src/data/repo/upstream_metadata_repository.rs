use async_trait::async_trait;

use crate::data::model::upstream_project_metadata::UpstreamProjectMetadata;
use crate::data::repo::repo_error::RepoError;

#[async_trait]
pub trait UpstreamMetadataRepository: Send + Sync {
    async fn get(&self, normalized_repo_url: &str) -> Result<Option<UpstreamProjectMetadata>, RepoError>;
    async fn upsert(
        &self,
        normalized_repo_url: &str,
        metadata: &UpstreamProjectMetadata,
    ) -> Result<(), RepoError>;
}
