use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use recompilerr_server::api::router::build_router;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::local::database::init_database;
use recompilerr_server::data::model::ai_provider_id::AiProviderId;
use recompilerr_server::data::model::ai_transport_mode::AiTransportMode;
use recompilerr_server::data::repo::settings_repository::SettingsRepository;
use recompilerr_server::data::repo::settings_repository_impl::SettingsRepositoryImpl;
use recompilerr_server::di::app_state::AppState;
use serde_json::{json, Value};
use tempfile::TempDir;
use tower::ServiceExt;

async fn send_json(
    app: &axum::Router,
    method: Method,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(t) = token {
        builder = builder.header("authorization", format!("Bearer {}", t));
    }
    let req = if let Some(json_body) = body {
        builder = builder.header("content-type", "application/json");
        builder
            .body(Body::from(serde_json::to_vec(&json_body).unwrap()))
            .unwrap()
    } else {
        builder.body(Body::empty()).unwrap()
    };

    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let parsed: Value = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&bytes).to_string() }));
    (status, parsed)
}

#[tokio::test]
async fn test_legacy_sqlite_settings_migrate_to_opencode_cli_without_losing_token() {
    let tmp = TempDir::new().unwrap();
    let pool = init_database(&tmp.path().join("recompilerr.db")).await.unwrap();

    // Simulate a legacy DB written before `ai` existed in `app_settings`
    let legacy_json = json!({
        "opencode_connected": true,
        "opencode_model": "opencode-go/deepseek-v4.1-flash",
        "cpu_assigned": 4,
        "concurrency": 1,
        "check_frequency": "weekly",
        "auto_recompile": false,
        "retention": "last2",
        "quiet_enabled": false,
        "quiet_rules": [],
        "target_os": { "windows": true, "linux": true, "steamdeck": false, "macos": false }
    })
    .to_string();

    sqlx::query("INSERT INTO settings (key, value) VALUES ('app_settings', ?)")
        .bind(&legacy_json)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO settings (key, value) VALUES ('opencode_token', 'oc_legacy_secret_9999')")
        .execute(&pool)
        .await
        .unwrap();

    let repo = SettingsRepositoryImpl::new(pool);
    let loaded = repo.get_settings().await.unwrap();
    assert_eq!(loaded.ai.provider, AiProviderId::Opencode);
    assert_eq!(loaded.ai.transport, AiTransportMode::Cli);
    assert_eq!(loaded.ai.model, "opencode-go/deepseek-v4.1-flash");
    assert!(loaded.ai.connected);
    assert!(loaded.ai.api_key_set);
    assert_eq!(loaded.opencode_token_raw.as_deref(), Some("oc_legacy_secret_9999"));
    assert_eq!(loaded.ai.api_key_raw.as_deref(), Some("oc_legacy_secret_9999"));

    // Serialized JSON never leaks raw secrets
    let serialized = serde_json::to_string(&loaded).unwrap();
    assert!(!serialized.contains("oc_legacy_secret_9999"));
}

#[tokio::test]
async fn test_multi_ai_providers_tos_oauth_rejection_and_openapi() {
    let tmp = TempDir::new().unwrap();
    let cfg = ServerConfig::for_temp_dir(tmp.path(), true).unwrap();
    let state = AppState::from_config(cfg).await.unwrap();
    let app = build_router(state);

    // Setup admin
    let (status, setup) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/setup",
        None,
        Some(json!({
            "username": "admin",
            "display_name": "Admin",
            "password": "StrongPassword123!"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let admin_tok = setup["token"].as_str().unwrap().to_string();

    // 1. List providers -> all 5 supported providers
    let (status, providers) = send_json(
        &app,
        Method::GET,
        "/api/v1/settings/ai/providers",
        Some(&admin_tok),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let ids: Vec<&str> = providers
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec!["opencode", "claude", "openai", "antigravity", "openrouter"]);

    // Verify ToS warning flags on subscription-backed providers
    let claude_info = providers
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "claude")
        .unwrap();
    assert_eq!(claude_info["has_subscription_tos_warning"], true);
    let openrouter_info = providers
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "openrouter")
        .unwrap();
    assert_eq!(openrouter_info["has_subscription_tos_warning"], false);
    assert_eq!(openrouter_info["supports_usage_quota"], true);

    // 2. Reject prohibited Anthropic consumer OAuth token (`sk-ant-oat*`) in both update and test
    let (status, err_body) = send_json(
        &app,
        Method::PUT,
        "/api/v1/settings",
        Some(&admin_tok),
        Some(json!({
            "ai_provider": "claude",
            "ai_transport": "api",
            "ai_api_key": "sk-ant-oat01-prohibited-consumer-token"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err_body["code"], "ai_consumer_oauth_token_prohibited");

    let (status, err_test) = send_json(
        &app,
        Method::POST,
        "/api/v1/settings/ai/test",
        Some(&admin_tok),
        Some(json!({
            "provider": "claude",
            "transport": "api",
            "api_key": "sk-ant-oat01-prohibited-consumer-token",
            "model": "claude-sonnet-4-5"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err_test["code"], "ai_consumer_oauth_token_prohibited");

    // 3. Configure official Anthropic API key and test in Direct API mode
    let (status, saved) = send_json(
        &app,
        Method::PUT,
        "/api/v1/settings",
        Some(&admin_tok),
        Some(json!({
            "ai_provider": "claude",
            "ai_transport": "api",
            "ai_model": "claude-sonnet-4-5",
            "ai_api_key": "sk-ant-api03-official-console-key-1234"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(saved["ai"]["provider"], "claude");
    assert_eq!(saved["ai"]["transport"], "api");
    assert_eq!(saved["ai"]["api_key_set"], true);
    assert!(!serde_json::to_string(&saved).unwrap().contains("sk-ant-api03-official-console-key-1234"));

    // 4. Models & Usage & Test endpoints for OpenRouter API mode
    let (status, models) = send_json(
        &app,
        Method::GET,
        "/api/v1/settings/ai/models?provider=openrouter&transport=api",
        Some(&admin_tok),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(models["provider"], "openrouter");
    assert!(!models["models"].as_array().unwrap().is_empty());

    let (status, usage) = send_json(
        &app,
        Method::GET,
        "/api/v1/settings/ai/usage?provider=openrouter&transport=api",
        Some(&admin_tok),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(usage["provider"], "openrouter");
    assert_eq!(usage["quota_available"], true);
    assert!(usage["key_remaining_usd"].as_f64().is_some());

    let (status, test_ok) = send_json(
        &app,
        Method::POST,
        "/api/v1/settings/ai/test",
        Some(&admin_tok),
        Some(json!({
            "provider": "openrouter",
            "transport": "api",
            "api_key": "sk-or-v1-official-key-987654",
            "model": "anthropic/claude-sonnet-4.5"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(test_ok["ok"], true);
    assert_eq!(test_ok["provider"], "openrouter");
    assert_eq!(test_ok["transport"], "api");

    // 5. OpenAPI documents all new endpoints & schemas
    let (status, doc) = send_json(&app, Method::GET, "/api/v1/openapi.json", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(doc["paths"]["/api/v1/settings/ai/providers"].is_object());
    assert!(doc["paths"]["/api/v1/settings/ai/models"].is_object());
    assert!(doc["paths"]["/api/v1/settings/ai/usage"].is_object());
    assert!(doc["paths"]["/api/v1/settings/ai/test"].is_object());
    assert!(doc["components"]["schemas"]["AiProviderInfo"].is_object());
    assert!(doc["components"]["schemas"]["AiUsageResponse"].is_object());
}
