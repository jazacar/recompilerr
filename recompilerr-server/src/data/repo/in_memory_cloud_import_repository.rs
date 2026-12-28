use std::sync::Mutex;

use async_trait::async_trait;

use crate::data::model::cloud_import::CloudImport;
use crate::data::model::cloud_import_status::CloudImportStatus;
use crate::data::repo::cloud_import_repository::{CloudImportRepository, KEPT_IMPORTS};
use crate::data::repo::repo_error::RepoError;

/// Used by `AppState::from_parts` and tests.
#[derive(Default)]
pub struct InMemoryCloudImportRepository {
    /// The newest first
    imports: Mutex<Vec<CloudImport>>,
}

#[async_trait]
impl CloudImportRepository for InMemoryCloudImportRepository {
    async fn save(&self, import: &CloudImport) -> Result<(), RepoError> {
        let mut imports = self.imports.lock().unwrap();
        match imports.iter_mut().find(|other| other.id == import.id) {
            Some(other) => *other = import.clone(),
            None => imports.insert(0, import.clone()),
        }
        let mut position = 0;
        imports.retain(|import| {
            position += 1;
            position <= KEPT_IMPORTS || import.status == CloudImportStatus::Running
        });
        Ok(())
    }

    async fn list(&self) -> Result<Vec<CloudImport>, RepoError> {
        Ok(self.imports.lock().unwrap().clone())
    }
}
