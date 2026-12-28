//! Integration tests for `/api/v1/i18n/*` dynamic language discovery and translation bundles.

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use recompilerr_server::api::handlers::i18n_handler::is_valid_lang_code;
use recompilerr_server::api::router::build_router;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::di::app_state::AppState;
use serde_json::Value;
use tempfile::TempDir;
use tower::ServiceExt;

async fn get_json(app: &axum::Router, uri: &str) -> (StatusCode, Value) {
    let req = Request::builder()
        .method(Method::GET)
        .uri(uri)
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let parsed = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, parsed)
}

#[test]
fn test_is_valid_lang_code() {
    assert!(is_valid_lang_code("en"));
    assert!(is_valid_lang_code("es"));
    assert!(is_valid_lang_code("pt-BR"));
    assert!(is_valid_lang_code("ast"));
    assert!(!is_valid_lang_code(""));
    assert!(!is_valid_lang_code("e"));
    assert!(!is_valid_lang_code("english"));
    assert!(!is_valid_lang_code("EN"));
    assert!(!is_valid_lang_code("pt-br"));
    assert!(!is_valid_lang_code("../en"));
    assert!(!is_valid_lang_code("en/es"));
    assert!(!is_valid_lang_code("en.json"));
}

#[tokio::test]
async fn test_i18n_default_bundled_languages_and_openapi() {
    let tmp = TempDir::new().unwrap();
    let cfg = ServerConfig::for_temp_dir(tmp.path(), true).unwrap();
    let state = AppState::from_config(cfg).await.unwrap();
    let app = build_router(state);

    let (st, langs) = get_json(&app, "/api/v1/i18n/languages").await;
    assert_eq!(st, StatusCode::OK);
    let arr = langs.as_array().unwrap();
    let codes: Vec<&str> = arr.iter().map(|v| v["code"].as_str().unwrap()).collect();
    assert_eq!(codes, vec!["en", "es"]);
    assert_eq!(arr[0]["name"], "English");
    assert_eq!(arr[1]["name"], "Español");

    let (st, bundle) = get_json(&app, "/api/v1/i18n/es").await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(bundle["code"], "es");
    assert_eq!(bundle["name"], "Español");
    assert!(bundle["messages"].is_object());
    assert!(bundle["messages"].as_object().unwrap().len() > 100);
    assert_eq!(bundle["messages"]["main_settings_lang_es"], "Español");

    let (st, doc) = get_json(&app, "/api/v1/openapi.json").await;
    assert_eq!(st, StatusCode::OK);
    assert!(doc["paths"]["/api/v1/i18n/languages"]["get"].is_object());
    assert!(doc["paths"]["/api/v1/i18n/{code}"]["get"].is_object());
    assert!(doc["components"]["schemas"]["LanguageInfo"].is_object());
    assert!(doc["components"]["schemas"]["LanguageBundle"].is_object());
}

#[tokio::test]
async fn test_i18n_custom_locales_dir_filters_invalid_and_blocks_traversal() {
    let tmp = TempDir::new().unwrap();
    let locales_dir = tmp.path().join("custom-locales");
    std::fs::create_dir_all(&locales_dir).unwrap();

    // Valid French file
    std::fs::write(
        locales_dir.join("fr.json"),
        r#"{"main_settings_lang_fr":"Français","common_app_name":"Recompilerr"}"#,
    )
    .unwrap();
    // Valid Portuguese (Brazil) file using built-in name fallback
    std::fs::write(
        locales_dir.join("pt-BR.json"),
        r#"{"common_app_name":"Recompilerr"}"#,
    )
    .unwrap();
    // Invalid files that must be ignored
    std::fs::write(locales_dir.join("de.json"), "not valid json").unwrap();
    std::fs::write(locales_dir.join("it.json"), "{}").unwrap();
    std::fs::write(locales_dir.join("ru.json"), r#"{"only_empty":"   "}"#).unwrap();
    std::fs::write(locales_dir.join("BAD.json"), r#"{"a":"b"}"#).unwrap();
    std::fs::write(locales_dir.join("notes.txt"), "hello").unwrap();

    let mut cfg = ServerConfig::for_temp_dir(tmp.path(), true).unwrap();
    cfg.locales_dir = locales_dir;
    let state = AppState::from_config(cfg).await.unwrap();
    let app = build_router(state);

    let (st, langs) = get_json(&app, "/api/v1/i18n/languages").await;
    assert_eq!(st, StatusCode::OK);
    let arr = langs.as_array().unwrap();
    let codes: Vec<&str> = arr.iter().map(|v| v["code"].as_str().unwrap()).collect();
    assert_eq!(codes, vec!["fr", "pt-BR"]);
    assert_eq!(arr[0]["name"], "Français");
    assert_eq!(arr[1]["name"], "Português (Brasil)");

    let (st, fr) = get_json(&app, "/api/v1/i18n/fr").await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(fr["messages"]["main_settings_lang_fr"], "Français");

    for missing in ["en", "de", "it", "ru", "BAD", "..%2F..%2Fetc%2Fpasswd"] {
        let (st, err) = get_json(&app, &format!("/api/v1/i18n/{}", missing)).await;
        assert_eq!(st, StatusCode::NOT_FOUND, "expected 404 for {}", missing);
        assert_eq!(err["code"], "language_not_found");
    }
}
