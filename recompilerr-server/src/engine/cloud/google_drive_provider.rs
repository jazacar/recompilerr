use std::path::Path;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures::StreamExt;
use reqwest::Client;
use serde::Deserialize;
use tokio::fs::File;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::RwLock;

use crate::data::model::cloud_file_entry::CloudFileEntry;
use crate::data::model::cloud_provider_id::CloudProviderId;
use crate::engine::cloud::cloud_storage_provider::{
    CloudAccountInfo, CloudCredentials, CloudDownloadStream, CloudStorageProvider,
    CloudUploadedFile, OAuthTokens,
};
use crate::util::app_logger;

const GOOGLE_AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const GOOGLE_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const DRIVE_API_BASE: &str = "https://www.googleapis.com/drive/v3";
const DRIVE_UPLOAD_BASE: &str = "https://www.googleapis.com/upload/drive/v3";
const DRIVE_SCOPE: &str = "https://www.googleapis.com/auth/drive";
const FOLDER_MIME: &str = "application/vnd.google-apps.folder";
// Google Drive resumable upload chunks must be multiples of 256 KiB (8 MiB = 32 * 256 KiB)
const UPLOAD_CHUNK_BYTES: usize = 8 * 1024 * 1024;

struct CachedAccessToken {
    refresh_token: String,
    access_token: String,
    expires_at: Instant,
}

pub struct GoogleDriveProvider {
    http: Client,
    cached_token: RwLock<Option<CachedAccessToken>>,
}

impl GoogleDriveProvider {
    pub fn new() -> Self {
        let http = Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .user_agent("Recompilerr/1.0 (+https://github.com/recompilerr)")
            .build()
            .unwrap_or_else(|_| Client::new());
        Self {
            http,
            cached_token: RwLock::new(None),
        }
    }

    async fn get_access_token(&self, creds: &CloudCredentials) -> Result<String, String> {
        {
            let guard = self.cached_token.read().await;
            if let Some(cached) = guard.as_ref() {
                if cached.refresh_token == creds.refresh_token
                    && Instant::now() + Duration::from_secs(60) < cached.expires_at
                {
                    return Ok(cached.access_token.clone());
                }
            }
        }

        let resp = self
            .http
            .post(GOOGLE_TOKEN_URL)
            .form(&[
                ("client_id", creds.client_id.as_str()),
                ("client_secret", creds.client_secret.as_str()),
                ("refresh_token", creds.refresh_token.as_str()),
                ("grant_type", "refresh_token"),
            ])
            .send()
            .await
            .map_err(|e| format!("error conectando con Google OAuth2: {}", e))?;

        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(format!(
                "Google OAuth2 rechazó la renovación del token (HTTP {}): {}",
                status.as_u16(),
                truncate_err(&body)
            ));
        }

        let parsed: TokenResponse = serde_json::from_str(&body)
            .map_err(|e| format!("respuesta OAuth2 inválida de Google: {}", e))?;
        let ttl = parsed.expires_in.unwrap_or(3600).max(120);

        let mut guard = self.cached_token.write().await;
        *guard = Some(CachedAccessToken {
            refresh_token: creds.refresh_token.clone(),
            access_token: parsed.access_token.clone(),
            expires_at: Instant::now() + Duration::from_secs(ttl),
        });
        Ok(parsed.access_token)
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
            .get(format!("{}/files", DRIVE_API_BASE))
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
            .map_err(|e| format!("error buscando carpeta '{}' en Drive: {}", name, e))?;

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
            .post(format!("{}/files", DRIVE_API_BASE))
            .bearer_auth(token)
            .query(&[("fields", "id"), ("supportsAllDrives", "true")])
            .json(&meta)
            .send()
            .await
            .map_err(|e| format!("error creando carpeta '{}' en Drive: {}", name, e))?;

        let status = create_resp.status();
        let body = create_resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(format!(
                "Google Drive no pudo crear la carpeta '{}' (HTTP {}): {}",
                name,
                status.as_u16(),
                truncate_err(&body)
            ));
        }

        let created: DriveIdOnly = serde_json::from_str(&body)
            .map_err(|e| format!("respuesta inválida al crear carpeta en Drive: {}", e))?;
        Ok(created.id)
    }
}

impl Default for GoogleDriveProvider {
    fn default() -> Self {
        Self::new()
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

    fn build_oauth_url(
        &self,
        client_id: &str,
        redirect_uri: &str,
        state: &str,
    ) -> Result<String, String> {
        let cid = client_id.trim();
        let ruri = redirect_uri.trim();
        if cid.is_empty() {
            return Err("Introduce el OAuth Client ID de Google Cloud primero.".to_string());
        }
        if ruri.is_empty() {
            return Err("Redirect URI inválido.".to_string());
        }

        let url = reqwest::Url::parse_with_params(
            GOOGLE_AUTH_URL,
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
        .map_err(|e| format!("error construyendo URL OAuth2: {}", e))?;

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
            return Err("El código de autorización de Google está vacío.".to_string());
        }

        let resp = self
            .http
            .post(GOOGLE_TOKEN_URL)
            .form(&[
                ("client_id", client_id.trim()),
                ("client_secret", client_secret.trim()),
                ("code", clean_code.as_str()),
                ("redirect_uri", redirect_uri.trim()),
                ("grant_type", "authorization_code"),
            ])
            .send()
            .await
            .map_err(|e| format!("error intercambiando código OAuth2 con Google: {}", e))?;

        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(format!(
                "Google OAuth2 rechazó el código (HTTP {}): {}",
                status.as_u16(),
                truncate_err(&body)
            ));
        }

        let parsed: TokenResponse = serde_json::from_str(&body)
            .map_err(|e| format!("respuesta de token inválida: {}", e))?;

        Ok(OAuthTokens {
            access_token: parsed.access_token,
            refresh_token: parsed.refresh_token,
            expires_in_secs: parsed.expires_in.unwrap_or(3600),
        })
    }

    async fn test_connection(&self, creds: &CloudCredentials) -> Result<CloudAccountInfo, String> {
        let token = self.get_access_token(creds).await?;
        let resp = self
            .http
            .get(format!("{}/about", DRIVE_API_BASE))
            .bearer_auth(&token)
            .query(&[("fields", "user(emailAddress,displayName),storageQuota(limit,usage)")])
            .send()
            .await
            .map_err(|e| format!("error consultando cuenta de Google Drive: {}", e))?;

        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(format!(
                "Google Drive devolvió HTTP {}: {}",
                status.as_u16(),
                truncate_err(&body)
            ));
        }

        let about: DriveAboutResponse = serde_json::from_str(&body)
            .map_err(|e| format!("respuesta inválida de Google Drive /about: {}", e))?;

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
    ) -> Result<Vec<CloudFileEntry>, String> {
        let token = self.get_access_token(creds).await?;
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
            .get(format!("{}/files", DRIVE_API_BASE))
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
            .map_err(|e| format!("error listando archivos en Google Drive: {}", e))?;

        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(format!(
                "Google Drive rechazó listar archivos (HTTP {}): {}",
                status.as_u16(),
                truncate_err(&body)
            ));
        }

        let parsed: DriveFileListResponse = serde_json::from_str(&body)
            .map_err(|e| format!("respuesta de listado inválida en Drive: {}", e))?;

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
    ) -> Result<String, String> {
        let token = self.get_access_token(creds).await?;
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
                .await?;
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
    ) -> Result<CloudUploadedFile, String> {
        let token = self.get_access_token(creds).await?;
        let meta_fs = tokio::fs::metadata(local_path)
            .await
            .map_err(|e| format!("no se pudo leer tamaño de {:?}: {}", local_path, e))?;
        let total_size = meta_fs.len();
        if total_size == 0 {
            return Err("no se puede subir un archivo vacío a Google Drive".to_string());
        }

        // 1. Initiate Resumable Upload session
        let metadata = serde_json::json!({
            "name": file_name,
            "parents": [folder_id],
        });

        let init_resp = self
            .http
            .post(format!("{}/files", DRIVE_UPLOAD_BASE))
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
            .map_err(|e| format!("error iniciando subida resumible a Drive: {}", e))?;

        if !init_resp.status().is_success() {
            let st = init_resp.status().as_u16();
            let err_body = init_resp.text().await.unwrap_or_default();
            return Err(format!(
                "Google Drive rechazó iniciar la subida (HTTP {}): {}",
                st,
                truncate_err(&err_body)
            ));
        }

        let upload_uri = init_resp
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
            .map(String::from)
            .ok_or_else(|| "Google Drive no devolvió cabecera Location para subida resumible".to_string())?;

        // 2. Stream file in 8 MiB chunks (constant RAM even for 20+ GB Switch ROMs)
        let mut file = File::open(local_path)
            .await
            .map_err(|e| format!("error abriendo {:?} para subir a Drive: {}", local_path, e))?;

        let mut offset: u64 = 0;
        let mut buf = vec![0u8; UPLOAD_CHUNK_BYTES];
        let mut final_body = String::new();

        while offset < total_size {
            let mut filled = 0usize;
            while filled < buf.len() && offset + (filled as u64) < total_size {
                let n = file
                    .read(&mut buf[filled..])
                    .await
                    .map_err(|e| format!("error leyendo bloque local: {}", e))?;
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
                .map_err(|e| format!("error subiendo bloque {} a Drive: {}", content_range, e))?;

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
            return Err(format!(
                "Google Drive falló en bloque {} (HTTP {}): {}",
                content_range,
                st,
                truncate_err(&err_body)
            ));
        }

        let uploaded: DriveFileMeta = serde_json::from_str(&final_body)
            .map_err(|e| format!("respuesta final inválida de subida Drive: {}", e))?;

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
    ) -> Result<u64, String> {
        let token = self.get_access_token(creds).await?;
        let resp = self
            .http
            .get(format!("{}/files/{}", DRIVE_API_BASE, file_id.trim()))
            .bearer_auth(&token)
            .query(&[("alt", "media"), ("supportsAllDrives", "true")])
            .send()
            .await
            .map_err(|e| format!("error descargando archivo {} desde Drive: {}", file_id, e))?;

        if !resp.status().is_success() {
            let st = resp.status().as_u16();
            let err_body = resp.text().await.unwrap_or_default();
            return Err(format!(
                "Google Drive rechazó la descarga de {} (HTTP {}): {}",
                file_id,
                st,
                truncate_err(&err_body)
            ));
        }

        if let Some(parent) = dest_path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| format!("error creando directorio temporal: {}", e))?;
        }

        let mut out = File::create(dest_path)
            .await
            .map_err(|e| format!("error creando destino {:?}: {}", dest_path, e))?;
        let mut total: u64 = 0;
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let bytes = chunk.map_err(|e| format!("error leyendo stream de Drive: {}", e))?;
            out.write_all(&bytes)
                .await
                .map_err(|e| format!("error escribiendo descarga de Drive: {}", e))?;
            total = total.saturating_add(bytes.len() as u64);
        }
        out.flush()
            .await
            .map_err(|e| format!("error cerrando archivo descargado: {}", e))?;

        Ok(total)
    }

    async fn open_download_stream(
        &self,
        creds: &CloudCredentials,
        file_id: &str,
    ) -> Result<CloudDownloadStream, String> {
        let token = self.get_access_token(creds).await?;
        let resp = self
            .http
            .get(format!("{}/files/{}", DRIVE_API_BASE, file_id.trim()))
            .bearer_auth(&token)
            .query(&[("alt", "media"), ("supportsAllDrives", "true")])
            .send()
            .await
            .map_err(|e| format!("error abriendo stream de Drive {}: {}", file_id, e))?;

        if !resp.status().is_success() {
            let st = resp.status().as_u16();
            let err_body = resp.text().await.unwrap_or_default();
            return Err(format!(
                "Google Drive devolvió HTTP {} al descargar {}: {}",
                st,
                file_id,
                truncate_err(&err_body)
            ));
        }

        let content_length = resp.content_length();
        let mapped = resp
            .bytes_stream()
            .map(|res| res.map_err(|e| std::io::Error::other(e.to_string())));

        Ok(CloudDownloadStream {
            stream: Box::new(mapped),
            content_length,
        })
    }

    async fn copy_file(
        &self,
        creds: &CloudCredentials,
        source_file_id: &str,
        new_name: &str,
        dest_folder_id: &str,
    ) -> Result<CloudUploadedFile, String> {
        let token = self.get_access_token(creds).await?;
        let body = serde_json::json!({
            "name": new_name,
            "parents": [dest_folder_id],
        });

        let resp = self
            .http
            .post(format!("{}/files/{}/copy", DRIVE_API_BASE, source_file_id.trim()))
            .bearer_auth(&token)
            .query(&[
                ("fields", "id,name,size,webViewLink"),
                ("supportsAllDrives", "true"),
            ])
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("error copiando archivo en Google Drive: {}", e))?;

        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(format!(
                "Google Drive no pudo copiar el archivo (HTTP {}): {}",
                status.as_u16(),
                truncate_err(&text)
            ));
        }

        let copied: DriveFileMeta = serde_json::from_str(&text)
            .map_err(|e| format!("respuesta inválida al copiar en Drive: {}", e))?;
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

    async fn delete_file(&self, creds: &CloudCredentials, file_id: &str) -> Result<(), String> {
        let token = self.get_access_token(creds).await?;
        let resp = self
            .http
            .delete(format!("{}/files/{}", DRIVE_API_BASE, file_id.trim()))
            .bearer_auth(&token)
            .query(&[("supportsAllDrives", "true")])
            .send()
            .await
            .map_err(|e| format!("error borrando archivo {} en Drive: {}", file_id, e))?;

        if resp.status().is_success() || resp.status().as_u16() == 404 {
            return Ok(());
        }
        let st = resp.status().as_u16();
        let err_body = resp.text().await.unwrap_or_default();
        Err(format!(
            "Google Drive no pudo eliminar {} (HTTP {}): {}",
            file_id,
            st,
            truncate_err(&err_body)
        ))
    }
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

fn truncate_err(raw: &str) -> String {
    raw.trim().chars().take(240).collect()
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: Option<u64>,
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
struct DriveFileMeta {
    id: String,
    name: String,
    size: Option<String>,
    #[serde(rename = "webViewLink")]
    web_view_link: Option<String>,
}
