use async_trait::async_trait;

use crate::data::model::build_artifact::BuildArtifact;
use crate::data::model::gpu_vendor::GpuVendor;
use crate::data::model::target_os::TargetOs;
use crate::data::repo::repo_error::RepoError;

#[async_trait]
pub trait ArtifactRepository: Send + Sync {
    async fn list_by_game(&self, game_id: &str) -> Result<Vec<BuildArtifact>, RepoError>;
    async fn find_by_id(&self, id: &str) -> Result<Option<BuildArtifact>, RepoError>;
    async fn find_current_for_game_os(
        &self,
        game_id: &str,
        target_os: TargetOs,
    ) -> Result<Option<BuildArtifact>, RepoError>;
    async fn find_current_for_game_os_gpu(
        &self,
        game_id: &str,
        target_os: TargetOs,
        gpu_vendor: Option<GpuVendor>,
    ) -> Result<Option<BuildArtifact>, RepoError> {
        let _ = gpu_vendor;
        self.find_current_for_game_os(game_id, target_os).await
    }
    async fn insert_and_mark_current(
        &self,
        artifact: &BuildArtifact,
    ) -> Result<BuildArtifact, RepoError>;
    async fn insert_raw(&self, artifact: &BuildArtifact) -> Result<BuildArtifact, RepoError>;
    async fn enforce_retention(
        &self,
        game_id: &str,
        retention: &str,
    ) -> Result<Vec<BuildArtifact>, RepoError>;
    async fn delete_by_game(&self, game_id: &str) -> Result<Vec<BuildArtifact>, RepoError>;
    /// Whether a build of any game has this file.
    async fn uses_file(&self, file_path: &str) -> Result<bool, RepoError>;
}
