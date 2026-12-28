use std::path::Path;

use crate::data::model::cloud_config::CloudConfig;
use crate::data::model::coded_error::CodedError;
use crate::data::repo::settings_repository::SettingsRepository;
use crate::engine::cloud::cloud_storage_provider::{
    CloudCredentials, CloudStorageProvider, CloudUploadedFile,
};

/// A folder of the server in the cloud provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloudFolder {
    Roms,
    Builds,
    Exports,
}

impl CloudFolder {
    pub fn name(self, cloud: &CloudConfig) -> &str {
        match self {
            Self::Roms => &cloud.roms_folder_name,
            Self::Builds => &cloud.builds_folder_name,
            Self::Exports => &cloud.exports_folder_name,
        }
    }

    fn id_mut(self, cloud: &mut CloudConfig) -> &mut Option<String> {
        match self {
            Self::Roms => &mut cloud.roms_folder_id,
            Self::Builds => &mut cloud.builds_folder_id,
            Self::Exports => &mut cloud.exports_folder_id,
        }
    }

    /// The ID of the folder, which is created and remembered the first time.
    pub async fn ensure(
        self,
        provider: &dyn CloudStorageProvider,
        creds: &CloudCredentials,
        cloud: &CloudConfig,
        settings_repo: &dyn SettingsRepository,
    ) -> Result<String, CodedError> {
        let known = self.id_mut(&mut cloud.clone()).take();
        if let Some(id) = known.filter(|id| !id.is_empty()) {
            return Ok(id);
        }
        let id = provider.ensure_folder_path(creds, self.name(cloud)).await?;
        let _ = settings_repo
            .update_settings(&mut |settings| {
                // The account or the folder may have changed meanwhile
                let is_same = settings.cloud.is_same_connection(cloud)
                    && self.name(&settings.cloud) == self.name(cloud);
                if is_same {
                    *self.id_mut(&mut settings.cloud) = Some(id.clone());
                }
                is_same
            })
            .await;
        Ok(id)
    }

    /// Uploads a local file as `file_name` in this folder.
    pub async fn publish(
        self,
        provider: &dyn CloudStorageProvider,
        creds: &CloudCredentials,
        cloud: &CloudConfig,
        settings_repo: &dyn SettingsRepository,
        local_path: &Path,
        file_name: &str,
    ) -> Result<CloudUploadedFile, CodedError> {
        let folder_id = self.ensure(provider, creds, cloud, settings_repo).await?;
        provider.upload_file_streaming(creds, local_path, file_name, &folder_id).await
    }
}
