use async_trait::async_trait;

use crate::data::model::cloud_package::CloudPackage;
use crate::data::repo::repo_error::RepoError;

#[async_trait]
pub trait CloudPackageRepository: Send + Sync {
    async fn add(&self, package: &CloudPackage) -> Result<(), RepoError>;

    /// Saves the attempts of a package. It never brings back one that was removed meanwhile.
    async fn save_attempt(&self, package: &CloudPackage) -> Result<(), RepoError>;

    /// Also when it does not exist.
    async fn remove(&self, id: &str) -> Result<(), RepoError>;

    /// Of every storage. The first is the one whose next attempt comes first.
    async fn list(&self) -> Result<Vec<CloudPackage>, RepoError>;
}
