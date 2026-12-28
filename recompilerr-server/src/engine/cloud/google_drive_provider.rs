use std::path::Path;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures::StreamExt;
use reqwest::header::{CONTENT_RANGE, RANGE};
use reqwest::{Client, Response, StatusCode};
use serde::Deserialize;
use tokio::fs::File;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::RwLock;

use crate::data::model::cloud_file_entry::CloudFileEntry;
use crate::data::model::cloud_provider_id::CloudProviderId;
use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::trash_use::TrashUse;
use crate::engine::cloud::cloud_oauth_provider::{
    BrokerOAuthTokens, BrokerPickerConfig, CloudOAuthProvider, OAuthTokens,
};
use crate::engine::cloud::cloud_storage_provider::{
    CloudAccountInfo, CloudCredentials, CloudDownloadStream, CloudFilePart, CloudFileVersion,
    CloudStorageProvider, CloudUploadedFile,
};
use crate::engine::cloud::google_drive_credentials::{GoogleDriveCredentials, GoogleOAuthClient};
use crate::util::app_logger;
use crate::util::secret::Secret;
use crate::util::secret_redactor::SecretRedactor;
use crate::util::upload_connection::{with_send_limit, STALLED_UPLOAD_LIMIT};

const GOOGLE_AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const GOOGLE_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const DRIVE_API_BASE: &str = "https://www.googleapis.com/drive/v3";
const DRIVE_UPLOAD_BASE: &str = "https://www.googleapis.com/upload/drive/v3";
const DRIVE_SCOPE: &str = "https://www.googleapis.com/auth/drive";
/// Non-restricted Drive scope requested by the stateless one-click OAuth broker.
pub const DRIVE_FILE_SCOPE: &str = "https://www.googleapis.com/auth/drive.file";
const FOLDER_MIME: &str = "application/vnd.google-apps.folder";
// Google Drive resumable upload chunks must be multiples of 256 KiB (8 MiB = 32 * 256 KiB)
const UPLOAD_CHUNK_BYTES: usize = 8 * 1024 * 1024;

struct CachedAccessToken {
    creds: GoogleDriveCredentials,
    access_token: Secret,
    expires_at: Instant,
}

pub struct GoogleDriveProvider {
    http: Client,
    cached_token: RwLock<Option<CachedAccessToken>>,
    google_auth_url: String,
    google_token_url: String,
    drive_api_base: String,
    drive_upload_base: String,
}

impl GoogleDriveProvider {
    pub fn new() -> Self {
        Self::with_endpoints(
            GOOGLE_AUTH_URL,
            GOOGLE_TOKEN_URL,
            DRIVE_API_BASE,
            DRIVE_UPLOAD_BASE,
        )
    }

    pub fn with_endpoints(
        google_auth_url: impl Into<String>,
        google_token_url: impl Into<String>,
        drive_api_base: impl Into<String>,
        drive_upload_base: impl Into<String>,
    ) -> Self {
        let http = Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .user_agent("Recompilerr/1.0 (+https://github.com/recompilerr)");
        let http = with_send_limit(http, Some(STALLED_UPLOAD_LIMIT))
            .build()
            .unwrap_or_else(|_| Client::new());
        Self {
            http,
            cached_token: RwLock::new(None),
            google_auth_url: google_auth_url.into().trim_end_matches('/').to_string(),
            google_token_url: google_token_url.into().trim_end_matches('/').to_string(),
            drive_api_base: drive_api_base.into().trim_end_matches('/').to_string(),
            drive_upload_base: drive_upload_base.into().trim_end_matches('/').to_string(),
        }
    }

    async fn get_access_token(&self, creds: &CloudCredentials) -> Result<String, String> {
        let (token, _) = self.get_access_token_with_ttl(creds).await?;
        Ok(token.expose().to_string())
    }

    async fn get_access_token_with_ttl(
        &self,
        creds: &CloudCredentials,
    ) -> Result<(Secret, u64), String> {
        let creds = google_credentials(creds)?;
        {
            let guard = self.cached_token.read().await;
            if let Some(cached) = guard.as_ref() {
                if cached.creds.is_same_authorization(creds) {
                    let now = Instant::now();
                    if now + Duration::from_secs(60) < cached.expires_at {
                        let remaining = cached
                            .expires_at
                            .saturating_duration_since(now)
                            .as_secs()
                            .max(60);
                        return Ok((cached.access_token.clone(), remaining));
                    }
                }
            }
        }

        let (parsed, ttl) = match &creds.client {
            GoogleOAuthClient::Broker { broker_url } => {
                let resp = self
                    .http
                    .post(format!("{}/google/refresh", broker_url))
                    .json(&serde_json::json!({
                        "refresh_token": creds.refresh_token.expose(),
                    }))
                    .send()
                    .await
                    .map_err(|e| format!("failed to connect to Google OAuth broker: {}", e))?;

                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                if !status.is_success() {
                    return Err(format!(
                        "Google OAuth broker rejected the token refresh (HTTP {}): {}",
                        status.as_u16(),
                        rejection_text(&body, &[creds.refresh_token.expose()])
                    ));
                }

                let parsed: TokenResponse = serde_json::from_str(&body)
                    .map_err(|e| format!("invalid token refresh response from broker: {}", e))?;
                let ttl = parsed.expires_in.unwrap_or(3600).max(120);
                (parsed, ttl)
            }
            GoogleOAuthClient::Custom { client_id, client_secret } => {
                let resp = self
                    .http
                    .post(&self.google_token_url)
                    .form(&[
                        ("client_id", client_id.as_str()),
                        ("client_secret", client_secret.expose()),
                        ("refresh_token", creds.refresh_token.expose()),
                        ("grant_type", "refresh_token"),
                    ])
                    .send()
                    .await
                    .map_err(|e| format!("failed to connect to Google OAuth2: {}", e))?;

                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                if !status.is_success() {
                    return Err(format!(
                        "Google OAuth2 rejected the token refresh (HTTP {}): {}",
                        status.as_u16(),
                        rejection_text(
                            &body,
                            &[creds.refresh_token.expose(), client_secret.expose()]
                        )
                    ));
                }

                let parsed: TokenResponse = serde_json::from_str(&body)
                    .map_err(|e| format!("invalid OAuth2 response from Google: {}", e))?;
                let ttl = parsed.expires_in.unwrap_or(3600).max(120);
                (parsed, ttl)
            }
        };

        let access_token = Secret::new(parsed.access_token);
        let mut guard = self.cached_token.write().await;
        *guard = Some(CachedAccessToken {
            creds: creds.clone(),
            access_token: access_token.clone(),
            expires_at: Instant::now() + Duration::from_secs(ttl),
        });
        Ok((access_token, ttl))
    }

    /// The content of a file, or a part of it if Drive accepts to send only that.
    async fn open_media(
        &self,
        creds: &CloudCredentials,
        file_id: &str,
        part: Option<&CloudFilePart>,
    ) -> Result<Response, CodedError> {
        let token = self.get_access_token(creds).await.map_err(drive_error)?;
        let mut request = self
            .http
            .get(format!("{}/files/{}", self.drive_api_base, file_id.trim()))
            .bearer_auth(&token)
            .query(&[("alt", "media"), ("supportsAllDrives", "true")]);
        if let Some(CloudFilePart { bytes, .. }) = part {
            request = request.header(RANGE, format!("bytes={}-{}", bytes.start, bytes.end - 1));
        }
        let resp = request
            .send()
            .await
            .map_err(|e| drive_error(format!("failed to open Drive stream {}: {}", file_id, e)))?;

        if !resp.status().is_success() {
            let st = resp.status().as_u16();
            let err_body = resp.text().await.unwrap_or_default();
            return Err(drive_error(format!(
                "Google Drive returned HTTP {} while downloading {}: {}",
                st,
                file_id,
                truncate_err(&err_body)
            )));
        }
        Ok(resp)
    }

    async fn find_or_create_folder(
        &self,
        token: &str,
        name: &str,
        parent_id: Option<&str>,
    ) -> Result<String, String> {
        let escaped_name = name.replace('\'', "\\'");
        let parent_clause = match parent_id {
            Some(pid) => format!(" and '{}' in parents", pid.replace('\'', "\\'")),
            None => " and 'root' in parents".to_string(),
        };
        let q = format!(
            "mimeType = '{}' and name = '{}' and trashed = false{}",
            FOLDER_MIME, escaped_name, parent_clause
        );

        let resp = self
            .http
            .get(format!("{}/files", self.drive_api_base))
            .bearer_auth(token)
            .query(&[
                ("q", q.as_str()),
                ("fields", "files(id,name)"),
                ("pageSize", "1"),
                ("supportsAllDrives", "true"),
                ("includeItemsFromAllDrives", "true"),
            ])
            .send()
            .await
            .map_err(|e| format!("failed to look up folder '{}' in Drive: {}", name, e))?;

        if resp.status().is_success() {
            if let Ok(list) = resp.json::<DriveFileListResponse>().await {
                if let Some(existing) = list.files.into_iter().next() {
                    return Ok(existing.id);
                }
            }
        }

        let mut meta = serde_json::json!({
            "name": name,
            "mimeType": FOLDER_MIME,
        });
        if let Some(pid) = parent_id {
            meta["parents"] = serde_json::json!([pid]);
        }

        let create_resp = self
            .http
            .post(format!("{}/files", self.drive_api_base))
            .bearer_auth(token)
            .query(&[("fields", "id"), ("supportsAllDrives", "true")])
            .json(&meta)
            .send()
            .await
            .map_err(|e| format!("failed to create folder '{}' in Drive: {}", name, e))?;

        let status = create_resp.status();
        let body = create_resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(format!(
                "Google Drive could not create folder '{}' (HTTP {}): {}",
                name,
                status.as_u16(),
                truncate_err(&body)
            ));
        }

        let created: DriveIdOnly = serde_json::from_str(&body)
            .map_err(|e| format!("invalid response while creating Drive folder: {}", e))?;
        Ok(created.id)
    }
}

impl Default for GoogleDriveProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl CloudOAuthProvider for GoogleDriveProvider {
    fn build_oauth_url(
        &self,
        client_id: &str,
        redirect_uri: &str,
        state: &str,
    ) -> Result<String, String> {
        let cid = client_id.trim();
        let ruri = redirect_uri.trim();
        if cid.is_empty() {
            return Err("Enter the Google Cloud OAuth Client ID first.".to_string());
        }
        if ruri.is_empty() {
            return Err("Invalid Redirect URI.".to_string());
        }

        let url = reqwest::Url::parse_with_params(
            &self.google_auth_url,
            &[
                ("client_id", cid),
                ("redirect_uri", ruri),
                ("response_type", "code"),
                ("scope", DRIVE_SCOPE),
                ("access_type", "offline"),
                ("prompt", "consent"),
                ("state", state),
            ],
        )
        .map_err(|e| format!("failed to build OAuth2 URL: {}", e))?;

        Ok(url.to_string())
    }

    async fn exchange_auth_code(
        &self,
        client_id: &str,
        client_secret: &str,
        code: &str,
        redirect_uri: &str,
    ) -> Result<OAuthTokens, String> {
        let clean_code = extract_oauth_code_from_input(code);
        if clean_code.is_empty() {
            return Err("The Google authorization code is empty.".to_string());
        }

        let resp = self
            .http
            .post(&self.google_token_url)
            .form(&[
                ("client_id", client_id.trim()),
                ("client_secret", client_secret.trim()),
                ("code", clean_code.as_str()),
                ("redirect_uri", redirect_uri.trim()),
                ("grant_type", "authorization_code"),
            ])
            .send()
            .await
            .map_err(|e| format!("failed to exchange OAuth2 code with Google: {}", e))?;

        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(format!(
                "Google OAuth2 rejected the code (HTTP {}): {}",
                status.as_u16(),
                rejection_text(&body, &[client_secret, &clean_code])
            ));
        }

        let parsed: TokenResponse = serde_json::from_str(&body)
            .map_err(|e| format!("invalid token response: {}", e))?;

        Ok(OAuthTokens {
            access_token: Secret::new(parsed.access_token),
            refresh_token: parsed.refresh_token.map(Secret::new),
            expires_in_secs: parsed.expires_in.unwrap_or(3600),
        })
    }

    fn build_broker_oauth_url(
        &self,
        broker_url: &str,
        state: &str,
        return_url: Option<&str>,
        handoff_mode: &str,
    ) -> Result<String, String> {
        let base = broker_url.trim().trim_end_matches('/');
        if base.is_empty() {
            return Err("Google Drive OAuth broker URL is not configured.".to_string());
        }
        let mut params: Vec<(&str, &str)> = vec![("state", state), ("mode", handoff_mode)];
        if let Some(ru) = return_url.map(str::trim).filter(|s| !s.is_empty()) {
            params.push(("return_url", ru));
        }
        let url = reqwest::Url::parse_with_params(&format!("{}/google/start", base), &params)
            .map_err(|e| format!("failed to build broker OAuth URL: {}", e))?;
        Ok(url.to_string())
    }

    async fn redeem_broker_handoff(
        &self,
        broker_url: &str,
        handoff_token: &str,
    ) -> Result<BrokerOAuthTokens, String> {
        let clean_token = extract_broker_handoff_token(handoff_token);
        if clean_token.is_empty() {
            return Err("The Google Drive connection code is empty.".to_string());
        }
        let base = broker_url.trim().trim_end_matches('/');
        let resp = self
            .http
            .post(format!("{}/google/redeem", base))
            .json(&serde_json::json!({ "handoff_token": clean_token }))
            .send()
            .await
            .map_err(|e| format!("failed to reach Google OAuth broker: {}", e))?;

        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(format!(
                "Google OAuth broker rejected the connection code (HTTP {}): {}",
                status.as_u16(),
                rejection_text(&body, &[&clean_token])
            ));
        }

        let parsed: BrokerRedeemResponse = serde_json::from_str(&body)
            .map_err(|e| format!("invalid broker redeem response: {}", e))?;
        if parsed.refresh_token.trim().is_empty() || parsed.access_token.trim().is_empty() {
            return Err("broker redeem response was missing OAuth tokens".to_string());
        }

        Ok(BrokerOAuthTokens {
            access_token: Secret::new(parsed.access_token),
            refresh_token: Secret::new(parsed.refresh_token),
            expires_in_secs: parsed.expires_in.unwrap_or(3600),
            state: parsed.state,
        })
    }

    async fn get_picker_access_token(&self, creds: &CloudCredentials) -> Result<OAuthTokens, String> {
        let (access_token, expires_in_secs) = self.get_access_token_with_ttl(creds).await?;
        Ok(OAuthTokens {
            access_token,
            refresh_token: None,
            expires_in_secs,
        })
    }

    async fn fetch_broker_picker_config(
        &self,
        broker_url: &str,
    ) -> Result<BrokerPickerConfig, String> {
        let base = broker_url.trim().trim_end_matches('/');
        let resp = self
            .http
            .get(format!("{}/google/picker-config", base))
            .send()
            .await
            .map_err(|e| format!("failed to fetch Google Picker config from broker: {}", e))?;

        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(format!(
                "Google OAuth broker returned HTTP {} for picker config: {}",
                status.as_u16(),
                truncate_err(&body)
            ));
        }

        let parsed: BrokerPickerConfigResponse = serde_json::from_str(&body)
            .map_err(|e| format!("invalid broker picker config response: {}", e))?;
        Ok(BrokerPickerConfig {
            client_id: parsed.client_id.filter(|s| !s.trim().is_empty()),
            app_id: parsed.app_id.filter(|s| !s.trim().is_empty()),
            api_key: parsed.api_key.filter(|s| !s.trim().is_empty()),
        })
    }
}

#[async_trait]
impl CloudStorageProvider for GoogleDriveProvider {
    fn id(&self) -> CloudProviderId {
        CloudProviderId::GoogleDrive
    }

    fn name(&self) -> &'static str {
        "Google Drive"
    }

    fn short_name(&self) -> &'static str {
        "Drive"
    }

    fn enabled(&self) -> bool {
        true
    }

    fn future(&self) -> bool {
        false
    }

    fn oauth(&self) -> Option<&dyn CloudOAuthProvider> {
        Some(self)
    }

    async fn test_connection(&self, creds: &CloudCredentials) -> Result<CloudAccountInfo, CodedError> {
        let token = self.get_access_token(creds).await.map_err(drive_error)?;
        let resp = self
            .http
            .get(format!("{}/about", self.drive_api_base))
            .bearer_auth(&token)
            .query(&[("fields", "user(emailAddress,displayName),storageQuota(limit,usage)")])
            .send()
            .await
            .map_err(|e| drive_error(format!("failed to query Google Drive account: {}", e)))?;

        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(drive_error(format!(
                "Google Drive returned HTTP {}: {}",
                status.as_u16(),
                truncate_err(&body)
            )));
        }

        let about: DriveAboutResponse = serde_json::from_str(&body)
            .map_err(|e| drive_error(format!("invalid response from Google Drive /about: {}", e)))?;

        Ok(CloudAccountInfo {
            email: about
                .user
                .as_ref()
                .and_then(|u| u.email_address.clone())
                .unwrap_or_else(|| "google-drive-connected".to_string()),
            display_name: about.user.and_then(|u| u.display_name),
            storage_used_bytes: about
                .storage_quota
                .as_ref()
                .and_then(|q| q.usage.as_deref())
                .and_then(|s| s.parse::<u64>().ok()),
            storage_limit_bytes: about
                .storage_quota
                .as_ref()
                .and_then(|q| q.limit.as_deref())
                .and_then(|s| s.parse::<u64>().ok()),
        })
    }

    async fn list_files(
        &self,
        creds: &CloudCredentials,
        folder_id: Option<&str>,
        query: Option<&str>,
    ) -> Result<Vec<CloudFileEntry>, CodedError> {
        let token = self.get_access_token(creds).await.map_err(drive_error)?;
        let search = query.map(str::trim).filter(|s| !s.is_empty());

        let q = if let Some(term) = search {
            let escaped = term.replace('\'', "\\'");
            format!(
                "trashed = false and name contains '{}' and (mimeType = '{}' or name contains '.zip')",
                escaped, FOLDER_MIME
            )
        } else {
            let parent = folder_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("root")
                .replace('\'', "\\'");
            format!(
                "'{}' in parents and trashed = false and (mimeType = '{}' or name contains '.zip')",
                parent, FOLDER_MIME
            )
        };

        let resp = self
            .http
            .get(format!("{}/files", self.drive_api_base))
            .bearer_auth(&token)
            .query(&[
                ("q", q.as_str()),
                (
                    "fields",
                    "files(id,name,mimeType,size,modifiedTime)",
                ),
                ("orderBy", "folder,name"),
                ("pageSize", "100"),
                ("supportsAllDrives", "true"),
                ("includeItemsFromAllDrives", "true"),
            ])
            .send()
            .await
            .map_err(|e| drive_error(format!("failed to list Google Drive files: {}", e)))?;

        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(drive_error(format!(
                "Google Drive refused to list files (HTTP {}): {}",
                status.as_u16(),
                truncate_err(&body)
            )));
        }

        let parsed: DriveFileListResponse = serde_json::from_str(&body)
            .map_err(|e| drive_error(format!("invalid Drive listing response: {}", e)))?;

        let entries = parsed
            .files
            .into_iter()
            .map(|f| {
                let mime = f.mime_type.unwrap_or_default();
                let is_folder = mime == FOLDER_MIME;
                let size_bytes = f
                    .size
                    .as_deref()
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0);
                CloudFileEntry {
                    id: f.id,
                    name: f.name,
                    is_folder,
                    size_bytes,
                    mime_type: mime,
                    modified_at: f.modified_time,
                }
            })
            .collect();

        Ok(entries)
    }

    async fn ensure_folder_path(
        &self,
        creds: &CloudCredentials,
        folder_path: &str,
    ) -> Result<String, CodedError> {
        let token = self.get_access_token(creds).await.map_err(drive_error)?;
        let segments: Vec<&str> = folder_path
            .split('/')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();

        if segments.is_empty() {
            return Ok("root".to_string());
        }

        let mut current_parent: Option<String> = None;
        for seg in segments {
            let folder_id = self
                .find_or_create_folder(&token, seg, current_parent.as_deref())
                .await
                .map_err(drive_error)?;
            current_parent = Some(folder_id);
        }

        Ok(current_parent.unwrap_or_else(|| "root".to_string()))
    }

    async fn upload_file_streaming(
        &self,
        creds: &CloudCredentials,
        local_path: &Path,
        file_name: &str,
        folder_id: &str,
    ) -> Result<CloudUploadedFile, CodedError> {
        let token = self.get_access_token(creds).await.map_err(drive_error)?;
        let meta_fs = tokio::fs::metadata(local_path)
            .await
            .map_err(|e| drive_error(format!("could not read size of {:?}: {}", local_path, e)))?;
        let total_size = meta_fs.len();
        if total_size == 0 {
            return Err(drive_error("cannot upload an empty file to Google Drive"));
        }

        // 1. Initiate Resumable Upload session
        let metadata = serde_json::json!({
            "name": file_name,
            "parents": [folder_id],
        });

        let init_resp = self
            .http
            .post(format!("{}/files", self.drive_upload_base))
            .bearer_auth(&token)
            .query(&[
                ("uploadType", "resumable"),
                ("fields", "id,name,size,webViewLink"),
                ("supportsAllDrives", "true"),
            ])
            .header("X-Upload-Content-Type", "application/zip")
            .header("X-Upload-Content-Length", total_size.to_string())
            .json(&metadata)
            .send()
            .await
            .map_err(|e| drive_error(format!("failed to start resumable Drive upload: {}", e)))?;

        if !init_resp.status().is_success() {
            let st = init_resp.status().as_u16();
            let err_body = init_resp.text().await.unwrap_or_default();
            return Err(drive_error(format!(
                "Google Drive refused to start the upload (HTTP {}): {}",
                st,
                truncate_err(&err_body)
            )));
        }

        let upload_uri = init_resp
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
            .map(String::from)
            .ok_or_else(|| {
                drive_error("Google Drive did not return a Location header for the resumable upload")
            })?;

        // 2. Stream file in 8 MiB chunks (constant RAM even for 20+ GB Switch ROMs)
        let mut file = File::open(local_path)
            .await
            .map_err(|e| drive_error(format!("failed to open {:?} for Drive upload: {}", local_path, e)))?;

        let mut offset: u64 = 0;
        let mut buf = vec![0u8; UPLOAD_CHUNK_BYTES];
        let mut final_body = String::new();

        while offset < total_size {
            let mut filled = 0usize;
            while filled < buf.len() && offset + (filled as u64) < total_size {
                let n = file
                    .read(&mut buf[filled..])
                    .await
                    .map_err(|e| drive_error(format!("failed to read local chunk: {}", e)))?;
                if n == 0 {
                    break;
                }
                filled += n;
            }
            if filled == 0 {
                break;
            }

            let end = offset + (filled as u64) - 1;
            let content_range = format!("bytes {}-{}/{}", offset, end, total_size);
            let chunk_bytes = buf[..filled].to_vec();

            let put_resp = self
                .http
                .put(&upload_uri)
                .header("Content-Type", "application/zip")
                .header("Content-Length", filled.to_string())
                .header("Content-Range", &content_range)
                .body(chunk_bytes)
                .send()
                .await
                .map_err(|e| {
                    // Whoever has the address of the upload session can write to it
                    let e = e.without_url();
                    drive_error(format!("failed to upload chunk {} to Drive: {}", content_range, e))
                })?;

            let st = put_resp.status().as_u16();
            if st == 308 {
                offset = end + 1;
                continue;
            }
            if st == 200 || st == 201 {
                final_body = put_resp.text().await.unwrap_or_default();
                break;
            }
            let err_body = put_resp.text().await.unwrap_or_default();
            return Err(drive_error(format!(
                "Google Drive failed on chunk {} (HTTP {}): {}",
                content_range,
                st,
                truncate_err(&err_body)
            )));
        }

        let uploaded: DriveFileMeta = serde_json::from_str(&final_body)
            .map_err(|e| drive_error(format!("invalid final Drive upload response: {}", e)))?;

        app_logger::info(
            "GoogleDriveProvider::upload_file_streaming",
            &format!(
                "uploaded {} ({} bytes) -> drive file_id={}",
                uploaded.name, total_size, uploaded.id
            ),
        );

        Ok(CloudUploadedFile {
            file_id: uploaded.id,
            file_name: uploaded.name,
            size_bytes: uploaded
                .size
                .as_deref()
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(total_size),
            web_view_link: uploaded.web_view_link,
        })
    }

    async fn download_file_to_path(
        &self,
        creds: &CloudCredentials,
        file_id: &str,
        dest_path: &Path,
    ) -> Result<u64, CodedError> {
        let token = self.get_access_token(creds).await.map_err(drive_error)?;
        let resp = self
            .http
            .get(format!("{}/files/{}", self.drive_api_base, file_id.trim()))
            .bearer_auth(&token)
            .query(&[("alt", "media"), ("supportsAllDrives", "true")])
            .send()
            .await
            .map_err(|e| drive_error(format!("failed to download file {} from Drive: {}", file_id, e)))?;

        if !resp.status().is_success() {
            let st = resp.status().as_u16();
            let err_body = resp.text().await.unwrap_or_default();
            return Err(drive_error(format!(
                "Google Drive refused the download of {} (HTTP {}): {}",
                file_id,
                st,
                truncate_err(&err_body)
            )));
        }

        if let Some(parent) = dest_path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| drive_error(format!("failed to create temporary directory: {}", e)))?;
        }

        let mut out = File::create(dest_path)
            .await
            .map_err(|e| drive_error(format!("failed to create destination {:?}: {}", dest_path, e)))?;
        let mut total: u64 = 0;
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let bytes = chunk.map_err(|e| drive_error(format!("failed to read Drive stream: {}", e)))?;
            out.write_all(&bytes)
                .await
                .map_err(|e| drive_error(format!("failed to write Drive download: {}", e)))?;
            total = total.saturating_add(bytes.len() as u64);
        }
        out.flush()
            .await
            .map_err(|e| drive_error(format!("failed to close downloaded file: {}", e)))?;

        Ok(total)
    }

    async fn file_version(
        &self,
        creds: &CloudCredentials,
        file_id: &str,
    ) -> Result<Option<CloudFileVersion>, CodedError> {
        let token = self.get_access_token(creds).await.map_err(drive_error)?;
        let resp = self
            .http
            .get(format!("{}/files/{}", self.drive_api_base, file_id.trim()))
            .bearer_auth(&token)
            .query(&[("fields", "size,md5Checksum"), ("supportsAllDrives", "true")])
            .send()
            .await
            .map_err(|e| drive_error(format!("failed to look at Drive file {}: {}", file_id, e)))?;
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(drive_error(format!(
                "Google Drive returned HTTP {} while looking at {}: {}",
                status.as_u16(),
                file_id,
                truncate_err(&text)
            )));
        }
        let content: DriveFileContent = serde_json::from_str(&text)
            .map_err(|e| drive_error(format!("invalid description of a Drive file: {}", e)))?;
        let size = content.size.and_then(|size| size.parse().ok());
        Ok(size.zip(content.md5_checksum).map(|(size_bytes, tag)| CloudFileVersion { size_bytes, tag }))
    }

    async fn open_download_stream(
        &self,
        creds: &CloudCredentials,
        file_id: &str,
        part: Option<&CloudFilePart>,
    ) -> Result<CloudDownloadStream, CodedError> {
        let resp = self.open_media(creds, file_id, part).await?;
        let mut is_part = false;
        if let Some(part) = part.filter(|_| resp.status() == StatusCode::PARTIAL_CONTENT) {
            let CloudFilePart { bytes, version } = part;
            let expected = format!("bytes {}-{}/{}", bytes.start, bytes.end - 1, version.size_bytes);
            let sent = resp.headers().get(CONTENT_RANGE).and_then(|range| range.to_str().ok());
            // The answer does not say which content it has. It is the expected one if the file still
            // has it now, after the answer started
            if sent != Some(&expected) || self.file_version(creds, file_id).await?.as_ref() != Some(version) {
                return Err(drive_error("The file changed in Google Drive while it was being read."));
            }
            is_part = true;
        }

        let content_length = resp.content_length();
        let mapped = resp
            .bytes_stream()
            .map(|res| res.map_err(|e| std::io::Error::other(e.to_string())));

        Ok(CloudDownloadStream {
            stream: Box::new(mapped),
            content_length,
            is_part,
        })
    }

    async fn copy_file(
        &self,
        creds: &CloudCredentials,
        source_file_id: &str,
        new_name: &str,
        dest_folder_id: &str,
    ) -> Result<CloudUploadedFile, CodedError> {
        let token = self.get_access_token(creds).await.map_err(drive_error)?;
        let body = serde_json::json!({
            "name": new_name,
            "parents": [dest_folder_id],
        });

        let resp = self
            .http
            .post(format!("{}/files/{}/copy", self.drive_api_base, source_file_id.trim()))
            .bearer_auth(&token)
            .query(&[
                ("fields", "id,name,size,webViewLink"),
                ("supportsAllDrives", "true"),
            ])
            .json(&body)
            .send()
            .await
            .map_err(|e| drive_error(format!("failed to copy file in Google Drive: {}", e)))?;

        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(drive_error(format!(
                "Google Drive could not copy the file (HTTP {}): {}",
                status.as_u16(),
                truncate_err(&text)
            )));
        }

        let copied: DriveFileMeta = serde_json::from_str(&text)
            .map_err(|e| drive_error(format!("invalid response while copying in Drive: {}", e)))?;
        Ok(CloudUploadedFile {
            file_id: copied.id,
            file_name: copied.name,
            size_bytes: copied
                .size
                .as_deref()
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0),
            web_view_link: copied.web_view_link,
        })
    }

    async fn delete_file(
        &self,
        creds: &CloudCredentials,
        file_id: &str,
        _trash: TrashUse,
    ) -> Result<(), CodedError> {
        let token = self.get_access_token(creds).await.map_err(drive_error)?;
        let resp = self
            .http
            .delete(format!("{}/files/{}", self.drive_api_base, file_id.trim()))
            .bearer_auth(&token)
            .query(&[("supportsAllDrives", "true")])
            .send()
            .await
            .map_err(|e| drive_error(format!("failed to delete file {} in Drive: {}", file_id, e)))?;

        if resp.status().is_success() || resp.status().as_u16() == 404 {
            return Ok(());
        }
        let st = resp.status().as_u16();
        let err_body = resp.text().await.unwrap_or_default();
        Err(drive_error(format!(
            "Google Drive failed to delete {} (HTTP {}): {}",
            file_id,
            st,
            truncate_err(&err_body)
        )))
    }
}

/// Extracts a broker handoff token (`rcb1.*`) whether the user pasted the raw token
/// or a redirect URL containing `#gdrive_handoff=...` or `?gdrive_handoff=...`.
pub fn extract_broker_handoff_token(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        if let Ok(url) = reqwest::Url::parse(trimmed) {
            if let Some(frag) = url.fragment() {
                for (k, v) in reqwest::Url::parse(&format!("https://local/?{}", frag))
                    .ok()
                    .map(|u| {
                        u.query_pairs()
                            .map(|(k, v)| (k.into_owned(), v.into_owned()))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
                {
                    if k == "gdrive_handoff" && !v.trim().is_empty() {
                        return v;
                    }
                }
            }
            for (k, v) in url.query_pairs() {
                if k == "gdrive_handoff" && !v.trim().is_empty() {
                    return v.into_owned();
                }
            }
        }
    }
    trimmed.to_string()
}

/// Extracts an OAuth2 authorization code whether the user pasted the raw code
/// or the full redirect URL (e.g. `http://localhost/?code=4/0A...&scope=...`).
pub fn extract_oauth_code_from_input(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        if let Ok(url) = reqwest::Url::parse(trimmed) {
            for (k, v) in url.query_pairs() {
                if k == "code" {
                    return v.into_owned();
                }
            }
        }
    }
    trimmed.to_string()
}

/// The credentials of this provider. The ones of another are an error of the caller.
fn google_credentials(creds: &CloudCredentials) -> Result<&GoogleDriveCredentials, String> {
    match creds {
        CloudCredentials::GoogleDrive(creds) => Ok(creds),
        CloudCredentials::Webdav(_) => Err("These credentials are not of Google Drive.".to_string()),
    }
}

fn drive_error(message: impl Into<String>) -> CodedError {
    CodedError::new(ErrorCode::CloudProviderError, message)
}

/// An answer that rejects a request with `secrets`, which it could repeat.
fn rejection_text(body: &str, secrets: &[&str]) -> String {
    let redactor = SecretRedactor::new(secrets.iter().copied().map(Some));
    truncate_err(&redactor.redact(body))
}

fn truncate_err(raw: &str) -> String {
    raw.trim().chars().take(240).collect()
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: Option<u64>,
}

#[derive(Deserialize)]
struct BrokerRedeemResponse {
    access_token: String,
    refresh_token: String,
    expires_in: Option<u64>,
    state: String,
}

#[derive(Debug, Deserialize)]
struct BrokerPickerConfigResponse {
    client_id: Option<String>,
    app_id: Option<String>,
    api_key: Option<String>,
}

#[derive(Debug, Deserialize)]
struct DriveAboutResponse {
    user: Option<DriveUser>,
    #[serde(rename = "storageQuota")]
    storage_quota: Option<DriveStorageQuota>,
}

#[derive(Debug, Deserialize)]
struct DriveUser {
    #[serde(rename = "emailAddress")]
    email_address: Option<String>,
    #[serde(rename = "displayName")]
    display_name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct DriveStorageQuota {
    limit: Option<String>,
    usage: Option<String>,
}

#[derive(Debug, Deserialize)]
struct DriveFileListResponse {
    #[serde(default)]
    files: Vec<DriveFileItem>,
}

#[derive(Debug, Deserialize)]
struct DriveFileItem {
    id: String,
    name: String,
    #[serde(rename = "mimeType")]
    mime_type: Option<String>,
    size: Option<String>,
    #[serde(rename = "modifiedTime")]
    modified_time: Option<String>,
}

#[derive(Debug, Deserialize)]
struct DriveIdOnly {
    id: String,
}

#[derive(Debug, Deserialize)]
struct DriveFileContent {
    size: Option<String>,
    /// Google Docs have none, and they cannot be builds
    #[serde(rename = "md5Checksum")]
    md5_checksum: Option<String>,
}

#[derive(Debug, Deserialize)]
struct DriveFileMeta {
    id: String,
    name: String,
    size: Option<String>,
    #[serde(rename = "webViewLink")]
    web_view_link: Option<String>,
}
