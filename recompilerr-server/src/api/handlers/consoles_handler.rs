use axum::body::Bytes;
use axum::extract::{FromRequest, Multipart, Path, Request, State};
use axum::http::header::CONTENT_TYPE;
use axum::Json;
use serde::Deserialize;
use utoipa::ToSchema;

use crate::api::auth_middleware::{AdminUser, AuthUser};
use crate::api::error::ApiError;
use crate::data::model::console_id::ConsoleId;
use crate::data::model::console_info::ConsoleInfo;
use crate::di::app_state::AppState;
use crate::util::app_logger;

#[derive(Debug, Deserialize, ToSchema)]
pub struct VerifyKeysJsonRequest {
    pub file_name: String,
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
        .list_console_infos(state.game_repo.as_ref(), state.settings_repo.as_ref())
        .await;
    Ok(Json(infos))
}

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
    let console_id = ConsoleId::from_storage_value(&id)
        .ok_or_else(|| ApiError::NotFound(format!("unknown console '{}'", id)))?;

    let adapter = state
        .console_registry
        .get(console_id)
        .ok_or_else(|| ApiError::NotFound(format!("console '{}' not registered", id)))?;

    if !adapter.enabled() {
        return Err(ApiError::BadRequest(format!(
            "{} is not enabled yet",
            adapter.name()
        )));
    }

    let content_type = req
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();

    let summary = if content_type.starts_with("multipart/form-data") {
        let mut multipart = Multipart::from_request(req, &state)
            .await
            .map_err(|e| ApiError::BadRequest(format!("invalid multipart payload: {}", e)))?;

        let mut uploaded_file: Option<(String, Vec<u8>)> = None;
        while let Some(field) = multipart
            .next_field()
            .await
            .map_err(|e| ApiError::BadRequest(format!("multipart field error: {}", e)))?
        {
            let file_name = field
                .file_name()
                .map(String::from)
                .or_else(|| field.name().map(String::from))
                .unwrap_or_else(|| "prod.keys".to_string());
            let data = field
                .bytes()
                .await
                .map_err(|e| ApiError::BadRequest(format!("failed reading upload bytes: {}", e)))?;
            if !data.is_empty() {
                uploaded_file = Some((file_name, data.to_vec()));
                break;
            }
        }

        let (file_name, data) = uploaded_file
            .ok_or_else(|| ApiError::BadRequest("no .keys file provided in upload".to_string()))?;

        let validated = adapter
            .validate_aux_key_file(&file_name, &data)
            .map_err(ApiError::BadRequest)?;

        let console_keys_dir = state.config.keys_dir().join(console_id.as_str());
        std::fs::create_dir_all(&console_keys_dir)
            .map_err(|e| ApiError::Internal(format!("failed to create keys dir: {}", e)))?;

        let safe_name = std::path::Path::new(&file_name)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("prod.keys");
        let target_path = console_keys_dir.join(safe_name);
        std::fs::write(&target_path, &data)
            .map_err(|e| ApiError::Internal(format!("failed to save key file: {}", e)))?;

        validated
    } else {
        let body = Bytes::from_request(req, &state)
            .await
            .map_err(|e| ApiError::BadRequest(format!("invalid body: {}", e)))?;
        let parsed: VerifyKeysJsonRequest = serde_json::from_slice(&body)
            .map_err(|e| ApiError::BadRequest(format!("invalid json payload: {}", e)))?;
        let fname = parsed.file_name.trim();
        if !fname.to_ascii_lowercase().ends_with(".keys") {
            return Err(ApiError::BadRequest(
                "file_name must be a .keys file".to_string(),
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

    let info = state
        .console_registry
        .info_for(
            console_id,
            state.game_repo.as_ref(),
            state.settings_repo.as_ref(),
        )
        .await
        .ok_or_else(|| ApiError::Internal("console info unavailable".to_string()))?;

    Ok(Json(info))
}
