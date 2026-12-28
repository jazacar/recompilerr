use std::io::SeekFrom;
use std::ops::Range;
use std::sync::Arc;

use bytes::Bytes;
use futures::stream::BoxStream;
use futures::StreamExt;
use sha2::{Digest, Sha256};
use tokio::fs::File;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::io::ReaderStream;

use crate::api::error::ApiError;
use crate::api::handlers::cloud_handler::cloud_provider_unavailable;
use crate::data::model::build_artifact::BuildArtifact;
use crate::data::model::error_code::ErrorCode;
use crate::di::app_state::AppState;
use crate::engine::cloud::cloud_path::parse_cloud_uri;
use crate::engine::cloud::cloud_storage_provider::{
    CloudCredentials, CloudFilePart, CloudFileVersion, CloudStorageProvider,
};

/// The package of a build, wherever it is, ready to be sent.
pub struct BuildSource {
    place: Place,
    /// `None` if it can only be sent whole
    pub version: Option<BuildVersion>,
}

/// Which content the package has now.
pub struct BuildVersion {
    pub size: u64,
    /// Strong: another content has another one
    pub etag: String,
}

enum Place {
    Local(File),
    Cloud {
        provider: Arc<dyn CloudStorageProvider>,
        credentials: CloudCredentials,
        file_id: String,
        version: Option<CloudFileVersion>,
    },
}

pub struct BuildContent {
    pub stream: BoxStream<'static, std::io::Result<Bytes>>,
    pub size: Option<u64>,
    /// False if the storage only sends the whole file, although a part was asked for
    pub is_part: bool,
}

impl BuildSource {
    pub async fn open(state: &AppState, build: &BuildArtifact) -> Result<Self, ApiError> {
        if let Some((provider_id, file_id)) = parse_cloud_uri(&build.file_path) {
            let settings = state.settings_repo.get_settings().await?;
            let provider = state.cloud_registry.get(provider_id).ok_or_else(cloud_provider_unavailable)?;
            let credentials = state.cloud_registry.credentials_for(&settings.cloud)?;
            let cloud_version = provider.file_version(&credentials, &file_id).await?;
            let version = cloud_version.as_ref().map(|version| BuildVersion {
                size: version.size_bytes,
                etag: etag_of(build, version.size_bytes, &version.tag),
            });
            let place = Place::Cloud { provider, credentials, file_id, version: cloud_version };
            return Ok(Self { place, version });
        }

        let file = File::open(&build.file_path).await.map_err(|_| {
            ApiError::new(
                ErrorCode::BuildFileMissing,
                format!("artifact file '{}' missing from storage", build.file_name),
            )
        })?;
        // Of the open file: another one can take its place now
        let metadata = file
            .metadata()
            .await
            .map_err(|e| ApiError::internal(format!("failed to read artifact metadata: {}", e)))?;
        let version = local_tag(&metadata).map(|tag| BuildVersion {
            size: metadata.len(),
            etag: etag_of(build, metadata.len(), &tag),
        });
        Ok(Self { place: Place::Local(file), version })
    }

    pub async fn read(self, part: Option<Range<u64>>) -> Result<BuildContent, ApiError> {
        match self.place {
            Place::Local(mut file) => {
                let failed = |e| ApiError::internal(format!("failed to read artifact: {}", e));
                let is_part = part.is_some();
                let size = file.metadata().await.map_err(failed)?.len();
                let part = part.unwrap_or(0..size);
                file.seek(SeekFrom::Start(part.start)).await.map_err(failed)?;
                let size = part.end - part.start;
                let stream = ReaderStream::new(file.take(size)).boxed();
                Ok(BuildContent { stream, size: Some(size), is_part })
            }
            Place::Cloud { provider, credentials, file_id, version } => {
                let part = part.zip(version).map(|(bytes, version)| CloudFilePart { bytes, version });
                let download = provider.open_download_stream(&credentials, &file_id, part.as_ref()).await?;
                Ok(BuildContent {
                    stream: download.stream.boxed(),
                    size: download.content_length,
                    is_part: download.is_part,
                })
            }
        }
    }
}

/// `None` on a system without dates of files.
fn local_tag(metadata: &std::fs::Metadata) -> Option<String> {
    let modified = metadata.modified().ok()?;
    #[cfg(unix)]
    let inode = std::os::unix::fs::MetadataExt::ino(metadata);
    #[cfg(not(unix))]
    let inode = 0;
    Some(format!("{modified:?} {inode}"))
}

fn etag_of(build: &BuildArtifact, size: u64, tag: &str) -> String {
    let text = [build.id.as_str(), &build.file_path, &size.to_string(), tag].join("\n");
    format!("\"{}\"", &hex::encode(Sha256::digest(text))[..32])
}
