use std::collections::BTreeMap;
use std::path::Path;

use axum::extract::{Path as AxumPath, State};
use axum::Json;

use crate::api::error::ApiError;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::language_bundle::LanguageBundle;
use crate::data::model::language_info::LanguageInfo;
use crate::di::app_state::AppState;

/// Strict allowlist for language codes (`en`, `es`, `pt-BR`), preventing path traversal.
pub fn is_valid_lang_code(code: &str) -> bool {
    let mut parts = code.split('-');
    let Some(lang) = parts.next() else {
        return false;
    };
    if !(2..=3).contains(&lang.len()) || !lang.bytes().all(|b| b.is_ascii_lowercase()) {
        return false;
    }
    match parts.next() {
        None => true,
        Some(region) => {
            parts.next().is_none()
                && region.len() == 2
                && region.bytes().all(|b| b.is_ascii_uppercase())
        }
    }
}

fn known_language_name(code: &str) -> Option<&'static str> {
    match code {
        "en" => Some("English"),
        "es" => Some("Español"),
        "fr" => Some("Français"),
        "de" => Some("Deutsch"),
        "it" => Some("Italiano"),
        "pt" => Some("Português"),
        "pt-BR" => Some("Português (Brasil)"),
        "ja" => Some("日本語"),
        "zh" => Some("中文"),
        "ko" => Some("한국어"),
        "ru" => Some("Русский"),
        "nl" => Some("Nederlands"),
        "pl" => Some("Polski"),
        _ => None,
    }
}

fn resolve_display_name(code: &str, messages: &BTreeMap<String, String>) -> String {
    let key = format!("main_settings_lang_{}", code.to_ascii_lowercase().replace('-', "_"));
    if let Some(name) = messages.get(&key).map(|s| s.trim()).filter(|s| !s.is_empty()) {
        return name.to_string();
    }
    if let Some(known) = known_language_name(code) {
        return known.to_string();
    }
    code.to_uppercase()
}

fn load_language_file(path: &Path, code: &str) -> Option<LanguageBundle> {
    if !path.is_file() {
        return None;
    }
    let raw = std::fs::read_to_string(path).ok()?;
    let messages: BTreeMap<String, String> = serde_json::from_str(&raw).ok()?;
    let has_non_empty = messages.values().any(|v| !v.trim().is_empty());
    if !has_non_empty {
        return None;
    }
    let name = resolve_display_name(code, &messages);
    Some(LanguageBundle {
        code: code.to_string(),
        name,
        messages,
    })
}

#[utoipa::path(
    get,
    path = "/api/v1/i18n/languages",
    tag = "System",
    responses(
        (status = 200, description = "Available UI languages detected from existing translation files", body = [LanguageInfo])
    )
)]
pub async fn list_languages(State(state): State<AppState>) -> Json<Vec<LanguageInfo>> {
    let dir = &state.config.locales_dir;
    let mut languages: Vec<LanguageInfo> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if !is_valid_lang_code(stem) {
                continue;
            }
            if let Some(bundle) = load_language_file(&path, stem) {
                languages.push(bundle.info());
            }
        }
    }
    languages.sort_by(|a, b| a.code.cmp(&b.code));
    Json(languages)
}

#[utoipa::path(
    get,
    path = "/api/v1/i18n/{code}",
    tag = "System",
    params(("code" = String, Path, description = "Language code (e.g. en, es, pt-BR)")),
    responses(
        (status = 200, description = "Translation dictionary for the requested language", body = LanguageBundle),
        (status = 404, description = "Language translation file not found or invalid")
    )
)]
pub async fn get_language_bundle(
    State(state): State<AppState>,
    AxumPath(code): AxumPath<String>,
) -> Result<Json<LanguageBundle>, ApiError> {
    if !is_valid_lang_code(&code) {
        return Err(ApiError::new(
            ErrorCode::LanguageNotFound,
            format!("language '{}' is not available", code),
        )
        .with("code", code.as_str()));
    }
    let path = state.config.locales_dir.join(format!("{}.json", code));
    let bundle = load_language_file(&path, &code).ok_or_else(|| {
        ApiError::new(
            ErrorCode::LanguageNotFound,
            format!("language '{}' is not available", code),
        )
        .with("code", code.as_str())
    })?;
    Ok(Json(bundle))
}
