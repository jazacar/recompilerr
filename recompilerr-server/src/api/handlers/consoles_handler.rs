use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::rejection::JsonRejection;
use axum::extract::{FromRequest, Multipart, Path, Request, State};
use axum::http::header::{CONTENT_LENGTH, CONTENT_TYPE};
use axum::Json;
use serde::Deserialize;
use tokio::io::AsyncWriteExt;
use utoipa::ToSchema;

use crate::api::auth_middleware::{AdminUser, AuthUser};
use crate::api::error::ApiError;
use crate::data::model::console_detection::ConsoleDetection;
use crate::data::model::console_id::ConsoleId;
use crate::data::model::console_info::ConsoleInfo;
use crate::data::model::error_code::ErrorCode;
use crate::di::app_state::AppState;
use crate::engine::console::console_adapter::ConsoleAdapter;
use crate::engine::console::console_detector::detect_console;
use crate::engine::console::firmware_archive::MAX_FIRMWARE_BYTES;
use crate::engine::space::disk_place::DiskPlace;
use crate::engine::space::place_bytes::PlaceBytes;
use crate::engine::space::space_holder::SpaceHolder;
use crate::engine::space::space_plan::SpacePlan;
use crate::engine::space::space_request::SpaceRequest;
use crate::util::app_logger;

/// Limit of the body of a detection
pub const MAX_DETECTION_BODY: usize = 2 * 1024 * 1024;
/// The archive and the rest of the form
pub const MAX_FIRMWARE_BODY: usize = MAX_FIRMWARE_BYTES as usize + 1024 * 1024;
/// Space to reserve at once for a file whose size is not known
const UNANNOUNCED_STEP: u64 = 64 * 1024 * 1024;
const MAX_DETECTION_NAMES: usize = 5000;
const MAX_DETECTION_NAME_BYTES: usize = 1024;

#[derive(Debug, Deserialize, ToSchema)]
pub struct VerifyKeysJsonRequest {
    pub file_name: String,
}

#[derive(ToSchema)]
#[allow(dead_code)]
pub struct FirmwareForm {
    /// A `.zip` of at most 4 GiB with the system files of the console
    #[schema(value_type = String, format = Binary)]
    file: String,
}

/// Names have at most 1024 bytes, and the whole body 2 MiB
#[derive(Debug, Deserialize, ToSchema)]
pub struct DetectConsoleRequest {
    /// Name of the `.zip`
    pub file_name: String,
    /// Paths inside the `.zip`, at most 5000. Leave out the deepest ones first: they say nothing
    /// about the console
    #[serde(default)]
    pub entry_names: Vec<String>,
}

#[utoipa::path(
    get,
    path = "/api/v1/consoles",
    tag = "Consoles",
    responses((status = 200, description = "List registered consoles", body = [ConsoleInfo]))
)]
pub async fn list_consoles(
    State(state): State<AppState>,
    AuthUser(_user): AuthUser,
) -> Result<Json<Vec<ConsoleInfo>>, ApiError> {
    let infos = state
        .console_registry
        .list_console_infos(
            &state.active_games,
            state.settings_repo.as_ref(),
            &state.config.firmware(),
        )
        .await?;
    Ok(Json(infos))
}

/// Deduces the console of a `.zip` before it is uploaded. It stores nothing, and the names are not
/// written to the log.
#[utoipa::path(
    post,
    path = "/api/v1/consoles/detect",
    tag = "Consoles",
    request_body = DetectConsoleRequest,
    responses((status = 200, description = "Console of the archive, or why it is not known", body = ConsoleDetection))
)]
pub async fn detect_archive_console(
    AdminUser(_admin): AdminUser,
    body: Result<Json<DetectConsoleRequest>, JsonRejection>,
) -> Result<Json<ConsoleDetection>, ApiError> {
    let Json(req) = body?;
    if req.entry_names.len() > MAX_DETECTION_NAMES {
        let message = format!("entry_names has more than {} names", MAX_DETECTION_NAMES);
        return Err(ApiError::invalid_request(message));
    }
    let mut names = req.entry_names.iter().chain([&req.file_name]);
    if names.any(|name| name.len() > MAX_DETECTION_NAME_BYTES) {
        let message = format!("a name has more than {} bytes", MAX_DETECTION_NAME_BYTES);
        return Err(ApiError::invalid_request(message));
    }
    let entry_names = req.entry_names.iter().map(String::as_str);
    Ok(Json(detect_console(&req.file_name, entry_names)))
}

/// Saves a `.keys` file of a console. It is saved also if it does not open the firmware:
/// `firmware_keys` of the answer says so.
#[utoipa::path(
    post,
    path = "/api/v1/consoles/{id}/keys",
    tag = "Consoles",
    params(("id" = String, Path, description = "Console ID (e.g. switch)")),
    responses((status = 200, description = "Updated console info", body = ConsoleInfo))
)]
pub async fn upload_console_keys(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Path(id): Path<String>,
    req: Request,
) -> Result<Json<ConsoleInfo>, ApiError> {
    let adapter = enabled_adapter(&state, &id)?;
    let console_id = adapter.id();

    let content_type = req
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();

    let summary = if content_type.starts_with("multipart/form-data") {
        let mut multipart = Multipart::from_request(req, &state)
            .await
            .map_err(|e| ApiError::invalid_request(format!("invalid multipart payload: {}", e)))?;

        let mut uploaded_file: Option<(String, Vec<u8>)> = None;
        while let Some(field) = multipart
            .next_field()
            .await
            .map_err(|e| ApiError::from_multipart("multipart field error", e))?
        {
            let file_name = field
                .file_name()
                .map(String::from)
                .or_else(|| field.name().map(String::from))
                .unwrap_or_else(|| "prod.keys".to_string());
            let data = field
                .bytes()
                .await
                .map_err(|e| ApiError::from_multipart("failed reading upload bytes", e))?;
            if !data.is_empty() {
                uploaded_file = Some((file_name, data.to_vec()));
                break;
            }
        }

        let (file_name, data) = uploaded_file
            .ok_or_else(|| ApiError::new(ErrorCode::KeysFileMissing, "no .keys file provided in upload"))?;

        let validated = adapter
            .validate_aux_key_file(&file_name, &data)?;

        let console_keys_dir = state.config.keys_dir().join(console_id.as_str());
        std::fs::create_dir_all(&console_keys_dir)
            .map_err(|e| ApiError::internal(format!("failed to create keys dir: {}", e)))?;

        let safe_name = std::path::Path::new(&file_name)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("prod.keys");
        let target_path = console_keys_dir.join(safe_name);
        std::fs::write(&target_path, &data)
            .map_err(|e| ApiError::internal(format!("failed to save key file: {}", e)))?;

        validated
    } else {
        let body = Bytes::from_request(req, &state)
            .await
            .map_err(|e| ApiError::invalid_request(format!("invalid body: {}", e)))?;
        let parsed: VerifyKeysJsonRequest = serde_json::from_slice(&body)
            .map_err(|e| ApiError::invalid_request(format!("invalid json payload: {}", e)))?;
        let fname = parsed.file_name.trim();
        if !fname.to_ascii_lowercase().ends_with(".keys") {
            return Err(ApiError::new(
                ErrorCode::KeysFileInvalid,
                "file_name must be a .keys file",
            ));
        }
        format!("{} (verified)", fname)
    };

    state
        .settings_repo
        .save_console_aux(console_id, "configured", &summary)
        .await?;

    app_logger::info(
        "consoles_handler::upload_console_keys",
        &format!("updated keys for console={} summary={}", console_id, summary),
    );

    console_info(&state, console_id).await
}

/// The adapter of a console of a path that files can be uploaded for.
fn enabled_adapter(state: &AppState, id: &str) -> Result<Arc<dyn ConsoleAdapter>, ApiError> {
    let adapter = ConsoleId::from_storage_value(id)
        .and_then(|console_id| state.console_registry.get(console_id))
        .ok_or_else(|| ApiError::new(ErrorCode::ConsoleNotFound, format!("unknown console '{}'", id)))?;
    if !adapter.enabled() {
        return Err(ApiError::new(
            ErrorCode::ConsoleNotEnabled,
            format!("{} is not enabled yet", adapter.name()),
        )
        .with("console", adapter.name()));
    }
    Ok(adapter)
}

async fn console_info(state: &AppState, id: ConsoleId) -> Result<Json<ConsoleInfo>, ApiError> {
    let settings = state.settings_repo.as_ref();
    let info = state
        .console_registry
        .info_for(id, &state.active_games, settings, &state.config.firmware())
        .await?
        .ok_or_else(|| ApiError::internal("console info unavailable"))?;
    Ok(Json(info))
}

/// Saves the firmware of a console, which replaces the earlier one only if the whole archive is
/// valid. The user must dump it from their own console. It is saved also if the keys do not open it:
/// `firmware_keys` of the answer says so.
#[utoipa::path(
    post,
    path = "/api/v1/consoles/{id}/firmware",
    tag = "Consoles",
    params(("id" = String, Path, description = "Console ID (e.g. switch)")),
    request_body(content = FirmwareForm, content_type = "multipart/form-data"),
    responses(
        (status = 200, description = "Updated console info", body = ConsoleInfo),
        (status = 413, description = "The archive is too large: `firmware_too_large`"),
        (status = 507, description = "Not enough disk space (`disk_space_insufficient`, `disk_space_reserved`, `disk_busy`)")
    )
)]
pub async fn upload_console_firmware(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Path(id): Path<String>,
    req: Request,
) -> Result<Json<ConsoleInfo>, ApiError> {
    let adapter = enabled_adapter(&state, &id)?;
    // A little more than the file. Without it, the space is reserved while the file arrives.
    let announced = req.headers().get(CONTENT_LENGTH).and_then(|v| v.to_str().ok()?.parse().ok());
    let announced: u64 = announced.unwrap_or(0);
    if announced > MAX_FIRMWARE_BODY as u64 {
        return Err(firmware_too_large());
    }
    let mut multipart = Multipart::from_request(req, &state)
        .await
        .map_err(|e| ApiError::invalid_request(format!("invalid multipart payload: {}", e)))?;
    let mut file = loop {
        let field = multipart
            .next_field()
            .await
            .map_err(|e| ApiError::from_multipart("multipart field error", e))?;
        match field {
            Some(field) if field.file_name().is_some() => break field,
            Some(_) => {}
            None => {
                let message = "no firmware .zip provided in upload";
                return Err(ApiError::new(ErrorCode::FirmwareFileMissing, message));
            }
        }
    };

    let plan = |bytes| SpacePlan::single(PlaceBytes::of(DiskPlace::Data, bytes));
    let holder =
        SpaceHolder::Upload { file_name: format!("the {} firmware", adapter.short_name()) };
    let request = SpaceRequest::temporary(holder, DiskPlace::Data, announced);
    let space = state.space.reserve(request).await.map_err(|refusal| refusal.file_error())?;
    let mut reserved = announced;

    // Dropped before the space: it deletes the file unless it is saved
    let upload = state.config.firmware().start_upload(adapter.id())?;
    let cannot_save = |e| ApiError::internal(format!("failed to save the firmware: {}", e));
    let mut out = tokio::fs::File::create_new(upload.path()).await.map_err(cannot_save)?;
    let mut written = 0u64;
    while let Some(chunk) = file
        .chunk()
        .await
        .map_err(|e| ApiError::from_multipart("failed reading upload bytes", e))?
    {
        written += chunk.len() as u64;
        if written > MAX_FIRMWARE_BYTES {
            return Err(firmware_too_large());
        }
        if written > reserved {
            reserved = written + UNANNOUNCED_STEP;
            let resized = state.space.resize(&space, plan(reserved)).await;
            resized.map_err(|refusal| refusal.file_error())?;
        }
        out.write_all(&chunk).await.map_err(cannot_save)?;
        space.set_written(DiskPlace::Data, written);
    }
    out.flush().await.map_err(cannot_save)?;
    drop(out);
    if written == 0 {
        return Err(ApiError::new(ErrorCode::FirmwareFileMissing, "the firmware file is empty"));
    }

    // It goes on if the client leaves, so it keeps what it needs
    let checker = Arc::clone(&adapter);
    let archive = tokio::task::spawn_blocking(move || {
        let _space = space;
        upload.commit(checker.as_ref())
    })
    .await
    .map_err(|e| ApiError::internal(format!("checking the firmware failed: {}", e)))??;
    app_logger::info(
        "consoles_handler::upload_console_firmware",
        &format!("updated firmware for console={} files={}", adapter.id(), archive.file_count),
    );
    console_info(&state, adapter.id()).await
}

fn firmware_too_large() -> ApiError {
    let max_gib = MAX_FIRMWARE_BYTES >> 30;
    let message = format!("the firmware archive has more than {} GiB", max_gib);
    ApiError::new(ErrorCode::FirmwareTooLarge, message).with("max_gib", max_gib)
}

/// Deletes the firmware of a console. It is not an error if there is none.
#[utoipa::path(
    delete,
    path = "/api/v1/consoles/{id}/firmware",
    tag = "Consoles",
    params(("id" = String, Path, description = "Console ID (e.g. switch)")),
    responses((status = 200, description = "Updated console info", body = ConsoleInfo))
)]
pub async fn delete_console_firmware(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Path(id): Path<String>,
) -> Result<Json<ConsoleInfo>, ApiError> {
    let adapter = enabled_adapter(&state, &id)?;
    state.config.firmware().delete(adapter.id())?;
    app_logger::info(
        "consoles_handler::delete_console_firmware",
        &format!("deleted firmware for console={}", adapter.id()),
    );
    console_info(&state, adapter.id()).await
}
