use crate::data::model::cloud_provider_id::CloudProviderId;

const CLOUD_SCHEME: &str = "cloud://";

pub fn format_cloud_uri(provider: CloudProviderId, file_id: &str) -> String {
    format!("{}{}/{}", CLOUD_SCHEME, provider.as_str(), file_id.trim())
}

pub fn is_cloud_uri(path: &str) -> bool {
    path.trim().starts_with(CLOUD_SCHEME)
}

pub fn parse_cloud_uri(uri: &str) -> Option<(CloudProviderId, String)> {
    let rest = uri.trim().strip_prefix(CLOUD_SCHEME)?;
    let (provider_raw, file_id) = rest.split_once('/')?;
    let provider = CloudProviderId::from_storage_value(provider_raw)?;
    let fid = file_id.trim();
    if fid.is_empty() {
        return None;
    }
    Some((provider, fid.to_string()))
}
