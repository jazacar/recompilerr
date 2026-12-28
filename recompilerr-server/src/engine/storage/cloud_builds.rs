use std::path::Path;
use std::sync::Arc;

use crate::data::model::cloud_config::CloudConfig;
use crate::data::model::cloud_provider_id::CloudProviderId;
use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;
use crate::data::repo::settings_repository::SettingsRepository;
use crate::engine::cloud::cloud_path::format_cloud_uri;
use crate::engine::cloud::cloud_storage_registry::CloudStorageRegistry;
use crate::engine::storage::cloud_deletions::CloudDeletions;
use crate::engine::storage::cloud_folder::CloudFolder;
use crate::engine::storage::webdav_files::WebdavFiles;

/// Stores the packages of the builds in the connected cloud.
pub struct CloudBuilds {
    cloud_registry: Arc<CloudStorageRegistry>,
    cloud_deletions: Arc<CloudDeletions>,
    settings_repo: Arc<dyn SettingsRepository>,
}

impl CloudBuilds {
    pub fn new(
        cloud_registry: Arc<CloudStorageRegistry>,
        cloud_deletions: Arc<CloudDeletions>,
        settings_repo: Arc<dyn SettingsRepository>,
    ) -> Self {
        Self { cloud_registry, cloud_deletions, settings_repo }
    }

    /// Uploads a package as it is, and returns its `cloud://` URI. In WebDAV it is a file to delete until
    /// `CloudDeletions::keep`, which comes after the build is in the database.
    pub async fn publish(
        &self,
        cloud: &CloudConfig,
        game_id: &str,
        build_id: &str,
        package: &Path,
        file_name: &str,
    ) -> Result<String, CodedError> {
        let provider_id = cloud.active_provider;
        if provider_id == CloudProviderId::Webdav {
            let files = WebdavFiles::new(&self.cloud_registry, &self.cloud_deletions, cloud)?;
            let build = files.new_build(game_id, build_id, file_name);
            files.upload(package, &build).await?;
            return Ok(build.uri);
        }
        let provider = self.cloud_registry.get(provider_id).ok_or_else(|| {
            CodedError::new(
                ErrorCode::CloudProviderUnavailable,
                format!("cloud provider '{provider_id}' is not available"),
            )
        })?;
        let credentials = self.cloud_registry.credentials_for(cloud)?;
        let uploaded = CloudFolder::Builds
            .publish(
                provider.as_ref(),
                &credentials,
                cloud,
                self.settings_repo.as_ref(),
                package,
                file_name,
            )
            .await?;
        Ok(format_cloud_uri(provider_id, &uploaded.file_id))
    }
}
