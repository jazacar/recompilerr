use std::sync::Mutex;

use async_trait::async_trait;

use crate::data::model::cloud_package::CloudPackage;
use crate::data::repo::cloud_package_repository::CloudPackageRepository;
use crate::data::repo::repo_error::RepoError;

/// For servers without a database.
#[derive(Default)]
pub struct InMemoryCloudPackageRepository {
    packages: Mutex<Vec<CloudPackage>>,
}

#[async_trait]
impl CloudPackageRepository for InMemoryCloudPackageRepository {
    async fn add(&self, package: &CloudPackage) -> Result<(), RepoError> {
        self.packages.lock().unwrap().push(package.clone());
        Ok(())
    }

    async fn save_attempt(&self, package: &CloudPackage) -> Result<(), RepoError> {
        let mut packages = self.packages.lock().unwrap();
        if let Some(stored) = packages.iter_mut().find(|stored| stored.build.id == package.build.id) {
            *stored = package.clone();
        }
        Ok(())
    }

    async fn remove(&self, id: &str) -> Result<(), RepoError> {
        self.packages.lock().unwrap().retain(|package| package.build.id != id);
        Ok(())
    }

    async fn list(&self) -> Result<Vec<CloudPackage>, RepoError> {
        let mut packages = self.packages.lock().unwrap().clone();
        packages.sort_by_key(|package| package.next_attempt_at);
        Ok(packages)
    }
}
