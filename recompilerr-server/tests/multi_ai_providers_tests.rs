use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::extract::State as AxumState;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use http_body_util::BodyExt;
use recompilerr_server::api::router::build_router;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::local::database::init_database;
use recompilerr_server::data::model::ai_provider_id::AiProviderId;
use recompilerr_server::data::model::ai_transport_mode::AiTransportMode;
use recompilerr_server::data::model::build_strategy::BuildStrategy;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::data::repo::settings_repository::SettingsRepository;
use recompilerr_server::data::repo::settings_repository_impl::SettingsRepositoryImpl;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::ai::ai_provider_registry::{AiApiBaseUrls, AiProviderRegistry};
use recompilerr_server::engine::ai::ai_runtime_config::AiRuntimeConfig;
use recompilerr_server::engine::builder::api_build_agent::{
    resolve_scoped_path, run_api_build_agent_with_base_url, run_api_build_agent_with_registry,
};
use recompilerr_server::engine::builder::build_log::BuildLog;
use recompilerr_server::engine::builder::build_runner::BuildRequest;
use recompilerr_server::engine::builder::system_data_check::SystemDataCheck;
use recompilerr_server::util::secret_redactor::SecretRedactor;
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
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

#[test]
fn test_resolve_scoped_path_blocks_traversal_and_symlinks() {
    let tmp = TempDir::new().unwrap();
    let work_cwd = tmp.path().join("work");
    let staged_dir = tmp.path().join("staged");
    let outside_dir = tmp.path().join("outside");
    std::fs::create_dir_all(&work_cwd).unwrap();
    std::fs::create_dir_all(&staged_dir).unwrap();
    std::fs::create_dir_all(&outside_dir).unwrap();

    let allowed_file = work_cwd.join("README.md");
    std::fs::write(&allowed_file, "hello").unwrap();
    let outside_secret = outside_dir.join("secret.txt");
    std::fs::write(&outside_secret, "TOP_SECRET").unwrap();

    // Valid read & write paths inside workspace and staged output dir
    let ok_read = resolve_scoped_path("README.md", &work_cwd, &staged_dir, false).unwrap();
    assert_eq!(ok_read, std::fs::canonicalize(&allowed_file).unwrap());
    let ok_write = resolve_scoped_path("sub/new.txt", &work_cwd, &staged_dir, true).unwrap();
    assert!(ok_write.starts_with(std::fs::canonicalize(&work_cwd).unwrap()));
    let ok_staged =
        resolve_scoped_path("../staged/out.bin", &work_cwd, &staged_dir, true).unwrap();
    assert!(ok_staged.starts_with(std::fs::canonicalize(&staged_dir).unwrap()));

    // Traversal and absolute outside paths rejected
    assert!(resolve_scoped_path("../outside/secret.txt", &work_cwd, &staged_dir, false).is_err());
    assert!(resolve_scoped_path("sub/../../outside/secret.txt", &work_cwd, &staged_dir, true).is_err());
    assert!(
        resolve_scoped_path(outside_secret.to_str().unwrap(), &work_cwd, &staged_dir, false)
            .is_err()
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        // Symlink file pointing outside workspace
        let leak_file = work_cwd.join("leak_file");
        symlink(&outside_secret, &leak_file).unwrap();
        assert!(resolve_scoped_path("leak_file", &work_cwd, &staged_dir, false).is_err());
        assert!(resolve_scoped_path("leak_file", &work_cwd, &staged_dir, true).is_err());

        // Symlink directory pointing outside workspace
        let leak_dir = work_cwd.join("leak_dir");
        symlink(&outside_dir, &leak_dir).unwrap();
        assert!(resolve_scoped_path("leak_dir/secret.txt", &work_cwd, &staged_dir, false).is_err());
        assert!(resolve_scoped_path("leak_dir/pwned.txt", &work_cwd, &staged_dir, true).is_err());

        // Dangling symlink pointing to non-existent file outside workspace
        let dangling = work_cwd.join("dangling_out");
        symlink(outside_dir.join("created_outside.txt"), &dangling).unwrap();
        assert!(resolve_scoped_path("dangling_out", &work_cwd, &staged_dir, false).is_err());
        assert!(resolve_scoped_path("dangling_out", &work_cwd, &staged_dir, true).is_err());
    }
}

fn make_agent_build_request(
    tmp: &TempDir,
    provider: AiProviderId,
    model: &str,
    api_key: &str,
) -> BuildRequest {
    let (log_tx, _log_rx) = mpsc::channel(16);
    BuildRequest {
        game_id: "agent-test".to_string(),
        console_id: recompilerr_server::data::model::console_id::ConsoleId::Switch,
        game_title: "Agent Test".to_string(),
        title_id: "0100000000000001".to_string(),
        repo_url: Some("https://github.com/example/agent-test".to_string()),
        commit_hash: "abcdef1".to_string(),
        version: "1.0.0".to_string(),
        strategy: Some(BuildStrategy {
            deps: "cmake".to_string(),
            command: "cmake --build build".to_string(),
            packaging: "zip".to_string(),
        }),
        rom_path: None,
        keys_dir: None,
        firmware_path: None,
        firmware_keys: Default::default(),
        work_dir: tmp.path().to_path_buf(),
        opencode_home: tmp.path().join(".ai"),
        opencode_token: Some(api_key.to_string()),
        opencode_model: model.to_string(),
        opencode_fallback_model: "auto".to_string(),
        ai_provider: provider,
        ai_transport: AiTransportMode::Api,
        target_os: TargetOs::Linux,
        gpu_vendor: None,
        cpu_cores: 2,
        memory_limit_mb: None,
        simulate: false,
        cancel: Default::default(),
        full_log: Arc::new(BuildLog::forwarding(log_tx)),
        metrics_tx: None,
    }
}

#[tokio::test]
async fn test_anthropic_direct_api_agent_tool_use_protocol_and_sandbox() {
    let tmp = TempDir::new().unwrap();
    let work_cwd = tmp.path().join("repo");
    let staged_dir = tmp.path().join("staged");
    let outside_dir = tmp.path().join("outside");
    std::fs::create_dir_all(&work_cwd).unwrap();
    std::fs::create_dir_all(&staged_dir).unwrap();
    std::fs::create_dir_all(&outside_dir).unwrap();
    std::fs::write(work_cwd.join("README.md"), "SAFE_BUILD_NOTES").unwrap();
    std::fs::write(outside_dir.join("secret.env"), "SUPER_SECRET_TOKEN").unwrap();

    #[cfg(unix)]
    std::os::unix::fs::symlink(outside_dir.join("secret.env"), work_cwd.join("leak_env")).unwrap();

    let captured_requests: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    let state = Arc::clone(&captured_requests);

    let app = Router::new()
        .route(
            "/messages",
            post(
                |AxumState(reqs): AxumState<Arc<Mutex<Vec<Value>>>>, Json(body): Json<Value>| async move {
                    let turn = {
                        let mut guard = reqs.lock().unwrap();
                        guard.push(body);
                        guard.len()
                    };
                    if turn == 1 {
                        // Return ONLY tool_use blocks (empty assistant text), which previously caused HTTP 400
                        Json(json!({
                            "id": "msg_1",
                            "type": "message",
                            "role": "assistant",
                            "content": [
                                {
                                    "type": "tool_use",
                                    "id": "toolu_01",
                                    "name": "read_file",
                                    "input": { "path": "README.md" }
                                },
                                {
                                    "type": "tool_use",
                                    "id": "toolu_02",
                                    "name": "read_file",
                                    "input": { "path": "leak_env" }
                                }
                            ]
                        }))
                    } else {
                        Json(json!({
                            "id": "msg_2",
                            "type": "message",
                            "role": "assistant",
                            "content": [
                                { "type": "text", "text": "Build complete." }
                            ]
                        }))
                    }
                },
            ),
        )
        .with_state(state);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let req = make_agent_build_request(
        &tmp,
        AiProviderId::Claude,
        "claude-sonnet-4-5",
        "sk-ant-api03-test-key",
    );
    let (tx, _rx) = mpsc::channel(32);
    let mut logs = Vec::new();
    let base_url = format!("http://{}", addr);

    run_api_build_agent_with_base_url(
        &req,
        &work_cwd,
        &staged_dir,
        "Build the project.",
        &tx,
        &mut logs,
        Some(&base_url),
    )
    .await
    .unwrap();

    server.abort();

    let reqs = captured_requests.lock().unwrap();
    assert_eq!(reqs.len(), 2);

    // Turn 2 must send proper Anthropic tool_use + tool_result content block arrays
    let turn2_msgs = reqs[1]["messages"].as_array().unwrap();
    assert_eq!(turn2_msgs.len(), 3);

    // Assistant turn contains structured tool_use blocks and NO empty text content
    assert_eq!(turn2_msgs[1]["role"], "assistant");
    let assistant_blocks = turn2_msgs[1]["content"].as_array().unwrap();
    assert_eq!(assistant_blocks.len(), 2);
    assert_eq!(assistant_blocks[0]["type"], "tool_use");
    assert_eq!(assistant_blocks[0]["id"], "toolu_01");
    assert_eq!(assistant_blocks[1]["type"], "tool_use");
    assert_eq!(assistant_blocks[1]["id"], "toolu_02");

    // User turn contains structured tool_result blocks matching tool_use_ids,
    // with safe file read and symlink secret blocked!
    assert_eq!(turn2_msgs[2]["role"], "user");
    let result_blocks = turn2_msgs[2]["content"].as_array().unwrap();
    assert_eq!(result_blocks.len(), 2);
    assert_eq!(result_blocks[0]["type"], "tool_result");
    assert_eq!(result_blocks[0]["tool_use_id"], "toolu_01");
    assert_eq!(result_blocks[0]["content"], "SAFE_BUILD_NOTES");
    assert_eq!(result_blocks[1]["type"], "tool_result");
    assert_eq!(result_blocks[1]["tool_use_id"], "toolu_02");
    let leak_reply = result_blocks[1]["content"].as_str().unwrap();
    assert!(!leak_reply.contains("SUPER_SECRET_TOKEN"));
    assert!(leak_reply.starts_with("error:"));
}

#[tokio::test]
async fn the_logs_of_the_direct_api_agent_have_no_key_values() {
    const KEY: &str = "0f1e2d3c4b5a69788796a5b4c3d2e1f0";
    let tmp = TempDir::new().unwrap();
    let work_cwd = tmp.path().join("repo");
    let staged_dir = tmp.path().join("staged");
    std::fs::create_dir_all(&work_cwd).unwrap();
    std::fs::create_dir_all(&staged_dir).unwrap();
    // The limit of a line of the log is in the middle of the last one
    let output = format!("{KEY} {}{}", "x ".repeat(175), KEY.to_uppercase());
    std::fs::write(work_cwd.join("output.txt"), output).unwrap();
    let console = tmp.path().join("keys/switch");
    std::fs::create_dir_all(&console).unwrap();
    std::fs::write(console.join("prod.keys"), format!("sample_00 = {KEY}\n")).unwrap();
    let mut redactor = SecretRedactor::default();
    redactor.add_key_files(&tmp.path().join("keys"));

    let turns = Arc::new(Mutex::new(0));
    let app = Router::new().route(
        "/messages",
        post(move || async move {
            *turns.lock().unwrap() += 1;
            Json(if *turns.lock().unwrap() == 1 {
                json!({ "content": [
                    { "type": "text", "text": format!("The value is {KEY}") },
                    { "type": "tool_use", "id": "t1", "name": "read_file", "input": { "path": "output.txt" } },
                ] })
            } else {
                json!({ "content": [
                    { "type": "text", "text": format!("BUILD_BLOCKED: SYSTEM_DATA: {KEY} does not open it") },
                ] })
            })
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let mut req =
        make_agent_build_request(&tmp, AiProviderId::Claude, "claude-sonnet-4-5", "made-up-key");
    req.full_log = Arc::new(BuildLog::create(&tmp.path().join("logs"), redactor, 1024 * 1024));
    let (tx, mut rx) = mpsc::channel(32);
    let mut logs = Vec::new();
    let error = run_api_build_agent_with_base_url(
        &req, &work_cwd, &staged_dir, "Build.", &tx, &mut logs, Some(&base_url),
    )
    .await
    .unwrap_err();
    server.abort();
    let mut steps = Vec::new();
    while let Ok(step) = rx.try_recv() {
        steps.push(step);
    }
    assert_eq!(error, "BUILD_BLOCKED: SYSTEM_DATA: [REDACTED] does not open it");
    for text in [format!("{logs:?}"), format!("{steps:?}")] {
        assert!(text.contains("[REDACTED]"), "{text}");
        assert!(!text.to_lowercase().contains(&KEY[..8]), "{text}");
    }
}

/// Only what the agent says counts: its tools can print a file with the same text.
#[tokio::test]
async fn the_direct_api_agent_answers_what_is_missing_in_the_finished_game() {
    let check = SystemDataCheck::default();
    let prompt = check.prompt(None);
    let code = prompt.split("SYSTEM_DATA_NONE: ").nth(1).unwrap().split('`').next().unwrap();
    let nothing_missing = format!("SYSTEM_DATA_NONE: {code}");
    let missing = "SYSTEM_DATA_MISSING: the characters have no face";
    let long_text = "x ".repeat(400); // the log cuts it
    for (file, text, expected) in [
        ("notes", format!("{long_text}\n{nothing_missing}\nBye."), ("info", "needs no more data")),
        (missing, "Done.".to_string(), ("warn", "did not say")),
        (nothing_missing.as_str(), "Done.".to_string(), ("warn", "did not say")),
        ("notes", format!("{long_text}\n**{missing}**"), ("warn", missing)),
    ] {
        let tmp = TempDir::new().unwrap();
        let work_cwd = tmp.path().join("repo");
        let staged_dir = tmp.path().join("staged");
        std::fs::create_dir_all(&work_cwd).unwrap();
        std::fs::create_dir_all(&staged_dir).unwrap();
        std::fs::write(work_cwd.join("notes.txt"), file).unwrap();
        let turns = Arc::new(Mutex::new(0));
        let app = Router::new().route(
            "/messages",
            post(move || async move {
                *turns.lock().unwrap() += 1;
                Json(if *turns.lock().unwrap() == 1 {
                    json!({ "content": [
                        { "type": "tool_use", "id": "t1", "name": "read_file", "input": { "path": "notes.txt" } },
                    ] })
                } else {
                    json!({ "content": [{ "type": "text", "text": text }] })
                })
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let mut req =
            make_agent_build_request(&tmp, AiProviderId::Claude, "claude-sonnet-4-5", "made-up-key");
        req.full_log = Default::default();
        let (tx, mut rx) = mpsc::channel(32);
        let mut logs = Vec::new();
        run_api_build_agent_with_base_url(
            &req, &work_cwd, &staged_dir, &prompt, &tx, &mut logs, Some(&base_url),
        )
        .await
        .unwrap();
        server.abort();
        drop(tx);
        let mut shown = Vec::new();
        while let Some(step) = rx.recv().await {
            shown.extend(step.log);
        }
        shown.extend(check.report(&logs, true, None));
        let warnings = shown.iter().filter(|log| log.level == "warn").count();
        assert_eq!(warnings, usize::from(expected.0 == "warn"), "{shown:?}");
        let last = shown.last().unwrap();
        assert_eq!(last.level, expected.0, "{shown:?}");
        assert!(last.msg.contains(expected.1), "{shown:?}");
    }
}

#[tokio::test]
async fn test_openai_compat_direct_api_agent_tool_calls_protocol() {
    let tmp = TempDir::new().unwrap();
    let work_cwd = tmp.path().join("repo");
    let staged_dir = tmp.path().join("staged");
    std::fs::create_dir_all(&work_cwd).unwrap();
    std::fs::create_dir_all(&staged_dir).unwrap();

    let captured: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    let state = Arc::clone(&captured);

    let app = Router::new()
        .route(
            "/chat/completions",
            post(
                |AxumState(reqs): AxumState<Arc<Mutex<Vec<Value>>>>, Json(body): Json<Value>| async move {
                    let turn = {
                        let mut guard = reqs.lock().unwrap();
                        guard.push(body);
                        guard.len()
                    };
                    if turn == 1 {
                        Json(json!({
                            "choices": [{
                                "message": {
                                    "role": "assistant",
                                    "content": null,
                                    "tool_calls": [{
                                        "id": "call_write_1",
                                        "type": "function",
                                        "function": {
                                            "name": "write_file",
                                            "arguments": "{\"path\":\"hello.txt\",\"content\":\"compiled_ok\"}"
                                        }
                                    }]
                                }
                            }]
                        }))
                    } else {
                        Json(json!({
                            "choices": [{
                                "message": {
                                    "role": "assistant",
                                    "content": "Done."
                                }
                            }]
                        }))
                    }
                },
            ),
        )
        .with_state(state);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let req = make_agent_build_request(&tmp, AiProviderId::Openai, "gpt-5", "sk-proj-test-key");
    let (tx, _rx) = mpsc::channel(32);
    let mut logs = Vec::new();
    let base_url = format!("http://{}", addr);

    run_api_build_agent_with_base_url(
        &req,
        &work_cwd,
        &staged_dir,
        "Write hello.txt.",
        &tx,
        &mut logs,
        Some(&base_url),
    )
    .await
    .unwrap();

    server.abort();

    assert_eq!(
        std::fs::read_to_string(work_cwd.join("hello.txt")).unwrap(),
        "compiled_ok"
    );

    let reqs = captured.lock().unwrap();
    assert_eq!(reqs.len(), 2);
    let msgs = reqs[1]["messages"].as_array().unwrap();
    assert_eq!(msgs[1]["role"], "assistant");
    assert_eq!(msgs[1]["tool_calls"][0]["id"], "call_write_1");
    assert_eq!(msgs[2]["role"], "tool");
    assert_eq!(msgs[2]["tool_call_id"], "call_write_1");
}

#[tokio::test]
async fn test_real_http_openrouter_usage_anthropic_connection_and_cli_models_isolation() {
    let tmp = TempDir::new().unwrap();
    let models_hits = Arc::new(Mutex::new(0usize));
    let hits_state = Arc::clone(&models_hits);

    let app = Router::new()
        .route(
            "/openrouter/key",
            get(|| async {
                Json(json!({
                    "data": {
                        "usage": 3.25,
                        "limit": 25.0,
                        "limit_remaining": 21.75
                    }
                }))
            }),
        )
        .route(
            "/anthropic/messages",
            post(|| async {
                Json(json!({
                    "content": [{ "type": "text", "text": "{\"ok\": true}" }]
                }))
            }),
        )
        .route(
            "/anthropic/models",
            get(|AxumState(hits): AxumState<Arc<Mutex<usize>>>| async move {
                *hits.lock().unwrap() += 1;
                Json(json!({
                    "data": [
                        { "id": "claude-sonnet-4-5" },
                        { "id": "claude-haiku-4-5" }
                    ]
                }))
            }),
        )
        .with_state(hits_state);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let base_urls = AiApiBaseUrls {
        openrouter: format!("http://{}/openrouter", addr),
        anthropic: format!("http://{}/anthropic", addr),
        ..AiApiBaseUrls::default()
    };
    let registry = AiProviderRegistry::with_base_urls(
        tmp.path().to_path_buf(),
        "claude-sonnet-4-5".to_string(),
        false,
        base_urls,
    );

    // 1. Real HTTP OpenRouter /key usage parsing (simulate_mode = false)
    let or_cfg = AiRuntimeConfig {
        provider: AiProviderId::Openrouter,
        transport: AiTransportMode::Api,
        model: "anthropic/claude-sonnet-4.5".to_string(),
        opencode_fallback_model: "auto".to_string(),
        api_key: Some("sk-or-v1-live-test".to_string()),
        agent_home_dir: tmp.path().to_path_buf(),
        simulate_mode: false,
    };
    let usage = registry.get_usage(&or_cfg).await;
    assert!(usage.quota_available);
    assert_eq!(usage.quota_source, "openrouter-key");
    assert_eq!(usage.key_usage_usd, Some(3.25));
    assert_eq!(usage.key_limit_usd, Some(25.0));
    assert_eq!(usage.key_remaining_usd, Some(21.75));

    // 2. Real HTTP Anthropic test_connection (simulate_mode = false)
    let claude_api_cfg = AiRuntimeConfig {
        provider: AiProviderId::Claude,
        transport: AiTransportMode::Api,
        model: "claude-sonnet-4-5".to_string(),
        opencode_fallback_model: "auto".to_string(),
        api_key: Some("sk-ant-api03-live-test".to_string()),
        agent_home_dir: tmp.path().to_path_buf(),
        simulate_mode: false,
    };
    let conn = registry.test_connection(&claude_api_cfg).await;
    assert!(conn.ok, "expected Anthropic test_connection ok, got: {}", conn.message);

    // 3. list_models in CLI mode does NOT hit HTTP API; API mode DOES hit HTTP API
    let mut claude_cli_cfg = claude_api_cfg.clone();
    claude_cli_cfg.transport = AiTransportMode::Cli;
    let (_cli_models, cli_source) = registry.list_models(&claude_cli_cfg).await;
    assert_eq!(cli_source, "curated");
    assert_eq!(*models_hits.lock().unwrap(), 0);

    let (api_models, api_source) = registry.list_models(&claude_api_cfg).await;
    assert_eq!(api_source, "api");
    assert_eq!(api_models, vec!["claude-sonnet-4-5", "claude-haiku-4-5"]);
    assert_eq!(*models_hits.lock().unwrap(), 1);

    server.abort();
}

#[tokio::test]
async fn test_openrouter_models_returns_all_tool_capable_models_sorted_and_deduped() {
    let tmp = TempDir::new().unwrap();

    // Serve >80 models in unsorted order across a..z, including duplicates, tool-capable models,
    // non-tool models with explicit supported_parameters lacking "tools", and a minimal model
    // omitting supported_parameters altogether.
    let mut entries = vec![
        json!({ "id": "z-vendor/tool-model", "supported_parameters": ["tools", "temperature"] }),
        json!({ "id": "z-vendor/minimal-model" }),
        json!({ "id": "qwen/qwen3-coder", "supported_parameters": ["tools", "temperature"] }),
        json!({ "id": "openai/gpt-5", "supported_parameters": ["tools", "temperature"] }),
        json!({ "id": "openai/gpt-5", "supported_parameters": ["tools", "temperature"] }),
        json!({ "id": "openai/no-tools-legacy", "supported_parameters": ["temperature"] }),
        json!({ "id": "google/gemini-2.5-pro", "supported_parameters": ["tools", "temperature"] }),
        json!({ "id": "deepseek/deepseek-r1", "supported_parameters": ["tools", "temperature"] }),
        json!({ "id": "deepseek/deepseek-r1", "supported_parameters": ["tools", "temperature"] }),
        json!({ "id": "cohere/command-r-plus", "supported_parameters": ["tools", "temperature"] }),
        json!({ "id": "a-vendor/no-tools-model", "supported_parameters": ["temperature"] }),
    ];
    for i in (0..75).rev() {
        let vendor = match i / 25 {
            0 => "a-vendor",
            1 => "b-vendor",
            _ => "c-vendor",
        };
        entries.push(json!({
            "id": format!("{vendor}/model-{i:02}"),
            "supported_parameters": ["tools", "temperature"]
        }));
    }
    assert!(entries.len() > 80);

    let payload = Arc::new(json!({ "data": entries }));
    let payload_state = Arc::clone(&payload);

    let app = Router::new()
        .route(
            "/openrouter/models",
            get(|AxumState(body): AxumState<Arc<Value>>| async move { Json((*body).clone()) }),
        )
        .with_state(payload_state);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let base_urls = AiApiBaseUrls {
        openrouter: format!("http://{}/openrouter", addr),
        ..AiApiBaseUrls::default()
    };
    let registry = AiProviderRegistry::with_base_urls(
        tmp.path().to_path_buf(),
        "openai/gpt-5".to_string(),
        false,
        base_urls,
    );
    let or_cfg = AiRuntimeConfig {
        provider: AiProviderId::Openrouter,
        transport: AiTransportMode::Api,
        model: "openai/gpt-5".to_string(),
        opencode_fallback_model: "auto".to_string(),
        api_key: Some("sk-or-v1-live-test".to_string()),
        agent_home_dir: tmp.path().to_path_buf(),
        simulate_mode: false,
    };

    let (models, source) = registry.list_models(&or_cfg).await;
    server.abort();

    assert_eq!(source, "api");
    // 75 early + cohere + deepseek + google + openai + qwen + z-vendor/minimal + z-vendor/tool = 82
    assert_eq!(models.len(), 82);

    // Verify models past position 60 are returned
    for expected in [
        "cohere/command-r-plus",
        "deepseek/deepseek-r1",
        "google/gemini-2.5-pro",
        "openai/gpt-5",
        "qwen/qwen3-coder",
        "z-vendor/tool-model",
        "z-vendor/minimal-model",
    ] {
        assert!(
            models.iter().any(|m| m == expected),
            "expected model {expected} to be returned"
        );
    }
    for past_60 in [
        "deepseek/deepseek-r1",
        "google/gemini-2.5-pro",
        "openai/gpt-5",
        "qwen/qwen3-coder",
    ] {
        let idx = models.iter().position(|m| m == past_60).unwrap();
        assert!(idx >= 60, "expected {past_60} past position 60, got index {idx}");
    }

    // Verify explicit non-tool models are excluded
    assert!(!models.iter().any(|m| m == "a-vendor/no-tools-model"));
    assert!(!models.iter().any(|m| m == "openai/no-tools-legacy"));

    // Verify sorted and deduplicated
    let mut normalized = models.clone();
    normalized.sort();
    normalized.dedup();
    assert_eq!(models, normalized);
}

#[derive(Clone)]
struct RecordedRequest {
    path: String,
    auth: Option<String>,
    x_api_key: Option<String>,
    anthropic_version: Option<String>,
    x_goog_api_key: Option<String>,
    opencode_session: Option<String>,
    body: Value,
}

fn record_request(path: &str, headers: &HeaderMap, body: Value) -> RecordedRequest {
    let header_str = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(String::from)
    };
    RecordedRequest {
        path: path.to_string(),
        auth: header_str("authorization"),
        x_api_key: header_str("x-api-key"),
        anthropic_version: header_str("anthropic-version"),
        x_goog_api_key: header_str("x-goog-api-key"),
        opencode_session: header_str("x-opencode-session"),
        body,
    }
}

#[tokio::test]
async fn test_opencode_direct_api_routes_go_zen_and_multi_protocol_models() {
    let tmp = TempDir::new().unwrap();
    let recorded: Arc<Mutex<Vec<RecordedRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let state = Arc::clone(&recorded);

    let app = Router::new()
        .route(
            "/go/openai/v1/chat/completions",
            post(
                |AxumState(reqs): AxumState<Arc<Mutex<Vec<RecordedRequest>>>>,
                 headers: HeaderMap,
                 Json(body): Json<Value>| async move {
                    reqs.lock()
                        .unwrap()
                        .push(record_request("/go/openai/v1/chat/completions", &headers, body));
                    Json(json!({
                        "choices": [{ "message": { "content": "{\"ok\": true}" } }]
                    }))
                },
            ),
        )
        .route(
            "/go/anthropic/v1/messages",
            post(
                |AxumState(reqs): AxumState<Arc<Mutex<Vec<RecordedRequest>>>>,
                 headers: HeaderMap,
                 Json(body): Json<Value>| async move {
                    reqs.lock()
                        .unwrap()
                        .push(record_request("/go/anthropic/v1/messages", &headers, body));
                    Json(json!({
                        "content": [{ "type": "text", "text": "{\"ok\": true}" }]
                    }))
                },
            ),
        )
        .route(
            "/go/google/v1beta/models/gemini-4-argon:generateContent",
            post(
                |AxumState(reqs): AxumState<Arc<Mutex<Vec<RecordedRequest>>>>,
                 headers: HeaderMap,
                 Json(body): Json<Value>| async move {
                    reqs.lock().unwrap().push(record_request(
                        "/go/google/v1beta/models/gemini-4-argon:generateContent",
                        &headers,
                        body,
                    ));
                    Json(json!({
                        "candidates": [{
                            "content": { "parts": [{ "text": "{\"ok\": true}" }] }
                        }]
                    }))
                },
            ),
        )
        .route(
            "/go/openai/v1/responses",
            post(
                |AxumState(reqs): AxumState<Arc<Mutex<Vec<RecordedRequest>>>>,
                 headers: HeaderMap,
                 Json(body): Json<Value>| async move {
                    reqs.lock()
                        .unwrap()
                        .push(record_request("/go/openai/v1/responses", &headers, body));
                    Json(json!({
                        "output": [{
                            "type": "message",
                            "role": "assistant",
                            "content": [{ "type": "output_text", "text": "{\"ok\": true}" }]
                        }]
                    }))
                },
            ),
        )
        .route(
            "/zen/v1/chat/completions",
            post(
                |AxumState(reqs): AxumState<Arc<Mutex<Vec<RecordedRequest>>>>,
                 headers: HeaderMap,
                 Json(body): Json<Value>| async move {
                    reqs.lock()
                        .unwrap()
                        .push(record_request("/zen/v1/chat/completions", &headers, body));
                    Json(json!({
                        "choices": [{ "message": { "content": "{\"ok\": true}" } }]
                    }))
                },
            ),
        )
        .with_state(state);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let base_urls = AiApiBaseUrls {
        opencode_zen: format!("http://{addr}/zen/v1"),
        opencode_go: format!("http://{addr}/go"),
        opencode_inference: format!("http://{addr}/inference"),
        ..AiApiBaseUrls::default()
    };
    let registry = AiProviderRegistry::with_base_urls(
        tmp.path().to_path_buf(),
        "opencode-go/deepseek-v4.1-flash".to_string(),
        false,
        base_urls,
    );

    let make_cfg = |model: &str| AiRuntimeConfig {
        provider: AiProviderId::Opencode,
        transport: AiTransportMode::Api,
        model: model.to_string(),
        opencode_fallback_model: "auto".to_string(),
        api_key: Some("oc-live-test-key".to_string()),
        agent_home_dir: tmp.path().to_path_buf(),
        simulate_mode: false,
    };

    // 1. Go OpenAI chat completions
    let r1 = registry
        .test_connection(&make_cfg("opencode-go/deepseek-v4.1-flash"))
        .await;
    assert!(r1.ok, "expected Go chat ok, got: {}", r1.message);

    // 2. Go Anthropic messages
    let r2 = registry
        .test_connection(&make_cfg("opencode-go/claude-haiku-5-5"))
        .await;
    assert!(r2.ok, "expected Go anthropic ok, got: {}", r2.message);

    // 3. Go Gemini generateContent
    let r3 = registry
        .test_connection(&make_cfg("opencode-go/gemini-4-argon"))
        .await;
    assert!(r3.ok, "expected Go gemini ok, got: {}", r3.message);

    // 4. Go OpenAI responses
    let r4 = registry
        .test_connection(&make_cfg("opencode-go/gpt-5.6-luna"))
        .await;
    assert!(r4.ok, "expected Go responses ok, got: {}", r4.message);

    // 5. Zen chat completions
    let r5 = registry
        .test_connection(&make_cfg("opencode/big-pickle"))
        .await;
    assert!(r5.ok, "expected Zen chat ok, got: {}", r5.message);

    server.abort();

    let reqs = recorded.lock().unwrap();
    assert_eq!(reqs.len(), 5);

    for req in reqs.iter() {
        let sid = req
            .opencode_session
            .as_deref()
            .expect("x-opencode-session header must be present");
        assert!(sid.starts_with("ses_"), "unexpected session id: {sid}");
    }

    assert_eq!(reqs[0].path, "/go/openai/v1/chat/completions");
    assert_eq!(reqs[0].auth.as_deref(), Some("Bearer oc-live-test-key"));
    assert_eq!(reqs[0].body["model"], "deepseek-v4.1-flash");

    assert_eq!(reqs[1].path, "/go/anthropic/v1/messages");
    assert_eq!(reqs[1].x_api_key.as_deref(), Some("oc-live-test-key"));
    assert_eq!(reqs[1].anthropic_version.as_deref(), Some("2023-06-01"));
    assert_eq!(reqs[1].body["model"], "claude-haiku-5-5");

    assert_eq!(
        reqs[2].path,
        "/go/google/v1beta/models/gemini-4-argon:generateContent"
    );
    assert_eq!(reqs[2].x_goog_api_key.as_deref(), Some("oc-live-test-key"));

    assert_eq!(reqs[3].path, "/go/openai/v1/responses");
    assert_eq!(reqs[3].auth.as_deref(), Some("Bearer oc-live-test-key"));
    assert_eq!(reqs[3].body["model"], "gpt-5.6-luna");
    assert!(reqs[3].body.get("input").is_some());

    assert_eq!(reqs[4].path, "/zen/v1/chat/completions");
    assert_eq!(reqs[4].auth.as_deref(), Some("Bearer oc-live-test-key"));
    assert_eq!(reqs[4].body["model"], "big-pickle");
}

#[tokio::test]
async fn test_opencode_list_models_prefixes_filters_and_caches_protocol() {
    let tmp = TempDir::new().unwrap();
    let recorded: Arc<Mutex<Vec<RecordedRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let state = Arc::clone(&recorded);

    let app = Router::new()
        .route(
            "/zen/v1/models",
            get(|| async {
                Json(json!({
                    "data": [
                        { "id": "big-pickle", "type": "chat", "recommended_api": "chat-completions" },
                        { "id": "zen-embed-1", "type": "embedding" },
                        { "id": "zen-no-tools", "type": "chat", "capabilities": { "tools": { "supported": false } } }
                    ]
                }))
            }),
        )
        .route(
            "/go/v1/models",
            get(|| async {
                Json(json!({
                    "data": [
                        {
                            "id": "minimax-m4",
                            "type": "chat",
                            "recommended_api": "responses",
                            "api": { "chat-completions": true, "responses": true }
                        },
                        {
                            "id": "deepseek-custom-msg",
                            "type": "chat",
                            "recommended_api": "messages"
                        },
                        { "id": "go-image-1", "type": "image" },
                        { "id": "go-no-tools", "type": "chat", "capabilities": { "tools": { "supported": false } } }
                    ]
                }))
            }),
        )
        .route(
            "/go/openai/v1/chat/completions",
            post(
                |AxumState(reqs): AxumState<Arc<Mutex<Vec<RecordedRequest>>>>,
                 headers: HeaderMap,
                 Json(body): Json<Value>| async move {
                    reqs.lock()
                        .unwrap()
                        .push(record_request("/go/openai/v1/chat/completions", &headers, body));
                    Json(json!({
                        "choices": [{ "message": { "content": "{\"ok\": true}" } }]
                    }))
                },
            ),
        )
        .route(
            "/go/anthropic/v1/messages",
            post(
                |AxumState(reqs): AxumState<Arc<Mutex<Vec<RecordedRequest>>>>,
                 headers: HeaderMap,
                 Json(body): Json<Value>| async move {
                    reqs.lock()
                        .unwrap()
                        .push(record_request("/go/anthropic/v1/messages", &headers, body));
                    Json(json!({
                        "content": [{ "type": "text", "text": "{\"ok\": true}" }]
                    }))
                },
            ),
        )
        .with_state(state);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let base_urls = AiApiBaseUrls {
        opencode_zen: format!("http://{addr}/zen/v1"),
        opencode_go: format!("http://{addr}/go"),
        opencode_inference: format!("http://{addr}/inference"),
        ..AiApiBaseUrls::default()
    };
    let registry = AiProviderRegistry::with_base_urls(
        tmp.path().to_path_buf(),
        "opencode/big-pickle".to_string(),
        false,
        base_urls,
    );

    let cfg = AiRuntimeConfig {
        provider: AiProviderId::Opencode,
        transport: AiTransportMode::Api,
        model: "opencode/big-pickle".to_string(),
        opencode_fallback_model: "auto".to_string(),
        api_key: Some("oc-live-test-key".to_string()),
        agent_home_dir: tmp.path().to_path_buf(),
        simulate_mode: false,
    };

    let (models, source) = registry.list_models(&cfg).await;
    assert_eq!(source, "api");
    assert_eq!(
        models,
        vec![
            "opencode-go/deepseek-custom-msg",
            "opencode-go/minimax-m4",
            "opencode/big-pickle",
        ]
    );
    assert!(models
        .iter()
        .all(|m| m.starts_with("opencode/") || m.starts_with("opencode-go/")));

    // Cached protocol from /models overrides fallback (`deepseek-*` -> Anthropic messages)
    let mut override_cfg = cfg.clone();
    override_cfg.model = "opencode-go/deepseek-custom-msg".to_string();
    let r_override = registry.test_connection(&override_cfg).await;
    assert!(r_override.ok, "expected cached override ok, got: {}", r_override.message);

    // Multi-API model prefers chat-completions over responses
    let mut multi_cfg = cfg;
    multi_cfg.model = "opencode-go/minimax-m4".to_string();
    let r_multi = registry.test_connection(&multi_cfg).await;
    assert!(r_multi.ok, "expected minimax-m4 ok, got: {}", r_multi.message);

    server.abort();

    let reqs = recorded.lock().unwrap();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0].path, "/go/anthropic/v1/messages");
    assert_eq!(reqs[0].body["model"], "deepseek-custom-msg");
    assert_eq!(reqs[1].path, "/go/openai/v1/chat/completions");
    assert_eq!(reqs[1].body["model"], "minimax-m4");
}

type SessionRequests = Arc<Mutex<Vec<(Option<String>, Value)>>>;

#[tokio::test]
async fn test_opencode_go_build_agent_sends_consistent_session_and_stripped_model() {
    let tmp = TempDir::new().unwrap();
    let work_cwd = tmp.path().join("repo");
    let staged_dir = tmp.path().join("staged");
    std::fs::create_dir_all(&work_cwd).unwrap();
    std::fs::create_dir_all(&staged_dir).unwrap();

    let captured: SessionRequests = Arc::new(Mutex::new(Vec::new()));
    let state = Arc::clone(&captured);

    let app = Router::new()
        .route(
            "/openai/v1/chat/completions",
            post(
                |AxumState(reqs): AxumState<SessionRequests>,
                 headers: HeaderMap,
                 Json(body): Json<Value>| async move {
                    let sid = headers
                        .get("x-opencode-session")
                        .and_then(|v| v.to_str().ok())
                        .map(String::from);
                    let turn = {
                        let mut guard = reqs.lock().unwrap();
                        guard.push((sid, body));
                        guard.len()
                    };
                    if turn == 1 {
                        Json(json!({
                            "choices": [{
                                "message": {
                                    "role": "assistant",
                                    "content": null,
                                    "tool_calls": [{
                                        "id": "call_go_1",
                                        "type": "function",
                                        "function": {
                                            "name": "write_file",
                                            "arguments": "{\"path\":\"go.txt\",\"content\":\"go_ok\"}"
                                        }
                                    }]
                                }
                            }]
                        }))
                    } else {
                        Json(json!({
                            "choices": [{
                                "message": {
                                    "role": "assistant",
                                    "content": "Go build done."
                                }
                            }]
                        }))
                    }
                },
            ),
        )
        .with_state(state);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let req = make_agent_build_request(
        &tmp,
        AiProviderId::Opencode,
        "opencode-go/deepseek-v4.1-flash",
        "oc-go-agent-key",
    );
    let (tx, _rx) = mpsc::channel(32);
    let mut logs = Vec::new();
    let base_url = format!("http://{addr}");

    run_api_build_agent_with_base_url(
        &req,
        &work_cwd,
        &staged_dir,
        "Write go.txt.",
        &tx,
        &mut logs,
        Some(&base_url),
    )
    .await
    .unwrap();

    server.abort();

    assert_eq!(std::fs::read_to_string(work_cwd.join("go.txt")).unwrap(), "go_ok");

    let reqs = captured.lock().unwrap();
    assert_eq!(reqs.len(), 2);
    let sid1 = reqs[0].0.as_deref().expect("turn 1 missing x-opencode-session");
    let sid2 = reqs[1].0.as_deref().expect("turn 2 missing x-opencode-session");
    assert!(sid1.starts_with("ses_"));
    assert_eq!(sid1, sid2, "x-opencode-session must stay consistent across turns");
    assert_eq!(reqs[0].1["model"], "deepseek-v4.1-flash");
    assert_eq!(reqs[1].1["model"], "deepseek-v4.1-flash");
}

#[tokio::test]
async fn test_opencode_go_responses_build_agent_tool_loop() {
    let tmp = TempDir::new().unwrap();
    let work_cwd = tmp.path().join("repo");
    let staged_dir = tmp.path().join("staged");
    std::fs::create_dir_all(&work_cwd).unwrap();
    std::fs::create_dir_all(&staged_dir).unwrap();

    let captured: SessionRequests = Arc::new(Mutex::new(Vec::new()));
    let state = Arc::clone(&captured);

    let app = Router::new()
        .route(
            "/openai/v1/responses",
            post(
                |AxumState(reqs): AxumState<SessionRequests>,
                 headers: HeaderMap,
                 Json(body): Json<Value>| async move {
                    let sid = headers
                        .get("x-opencode-session")
                        .and_then(|v| v.to_str().ok())
                        .map(String::from);
                    let turn = {
                        let mut guard = reqs.lock().unwrap();
                        guard.push((sid, body));
                        guard.len()
                    };
                    if turn == 1 {
                        Json(json!({
                            "output": [{
                                "type": "function_call",
                                "call_id": "call_resp_1",
                                "name": "write_file",
                                "arguments": "{\"path\":\"resp.txt\",\"content\":\"resp_ok\"}"
                            }]
                        }))
                    } else {
                        Json(json!({
                            "output": [{
                                "type": "message",
                                "role": "assistant",
                                "content": [{ "type": "output_text", "text": "Responses build done." }]
                            }]
                        }))
                    }
                },
            ),
        )
        .with_state(state);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let req = make_agent_build_request(
        &tmp,
        AiProviderId::Opencode,
        "opencode-go/gpt-5.6-luna",
        "oc-go-resp-key",
    );
    let (tx, _rx) = mpsc::channel(32);
    let mut logs = Vec::new();
    let base_url = format!("http://{addr}");

    run_api_build_agent_with_base_url(
        &req,
        &work_cwd,
        &staged_dir,
        "Write resp.txt.",
        &tx,
        &mut logs,
        Some(&base_url),
    )
    .await
    .unwrap();

    server.abort();

    assert_eq!(std::fs::read_to_string(work_cwd.join("resp.txt")).unwrap(), "resp_ok");

    let reqs = captured.lock().unwrap();
    assert_eq!(reqs.len(), 2);
    let sid1 = reqs[0].0.as_deref().expect("turn 1 missing x-opencode-session");
    let sid2 = reqs[1].0.as_deref().expect("turn 2 missing x-opencode-session");
    assert!(sid1.starts_with("ses_"));
    assert_eq!(sid1, sid2, "x-opencode-session must stay consistent across turns");
    assert_eq!(reqs[0].1["model"], "gpt-5.6-luna");
    assert_eq!(reqs[1].1["model"], "gpt-5.6-luna");
    let input = reqs[1].1["input"].as_array().unwrap();
    assert_eq!(input[1]["type"], "function_call");
    assert_eq!(input[1]["call_id"], "call_resp_1");
    assert_eq!(input[2]["type"], "function_call_output");
    assert_eq!(input[2]["call_id"], "call_resp_1");
}

#[tokio::test]
async fn test_opencode_build_agent_uses_catalog_protocol_cache_and_rejects_empty_models() {
    let tmp = TempDir::new().unwrap();
    let work_cwd = tmp.path().join("repo");
    let staged_dir = tmp.path().join("staged");
    std::fs::create_dir_all(&work_cwd).unwrap();
    std::fs::create_dir_all(&staged_dir).unwrap();

    let model_fetches = Arc::new(Mutex::new(0usize));
    let fetches_state = Arc::clone(&model_fetches);
    let recorded: Arc<Mutex<Vec<RecordedRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let recorded_state = Arc::clone(&recorded);

    let app = Router::new()
        .route(
            "/go/v1/models",
            get(|axum::Extension(hits): axum::Extension<Arc<Mutex<usize>>>| async move {
                *hits.lock().unwrap() += 1;
                Json(json!({
                    "data": [{
                        "id": "deepseek-custom-msg",
                        "type": "chat",
                        "recommended_api": "messages"
                    }]
                }))
            }),
        )
        .route(
            "/go/anthropic/v1/messages",
            post(
                |AxumState(reqs): AxumState<Arc<Mutex<Vec<RecordedRequest>>>>,
                 headers: HeaderMap,
                 Json(body): Json<Value>| async move {
                    reqs.lock()
                        .unwrap()
                        .push(record_request("/go/anthropic/v1/messages", &headers, body));
                    Json(json!({
                        "content": [{ "type": "text", "text": "Catalog override build done." }]
                    }))
                },
            ),
        )
        .route(
            "/v1/models",
            get(|| async {
                Json(json!({
                    "data": [{
                        "id": "deepseek-cold-msg",
                        "type": "chat",
                        "recommended_api": "messages"
                    }]
                }))
            }),
        )
        .route(
            "/anthropic/v1/messages",
            post(
                |AxumState(reqs): AxumState<Arc<Mutex<Vec<RecordedRequest>>>>,
                 headers: HeaderMap,
                 Json(body): Json<Value>| async move {
                    reqs.lock()
                        .unwrap()
                        .push(record_request("/anthropic/v1/messages", &headers, body));
                    Json(json!({
                        "content": [{ "type": "text", "text": "Cold cache build done." }]
                    }))
                },
            ),
        )
        .with_state(recorded_state)
        .layer(axum::Extension(fetches_state));

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    // 1. Warm cache path: registry.list_models populates cache; build agent reuses it directly
    // without fetching /go/v1/models again.
    let base_urls = AiApiBaseUrls {
        opencode_zen: format!("http://{addr}/zen/v1"),
        opencode_go: format!("http://{addr}/go"),
        opencode_inference: format!("http://{addr}/inference"),
        ..AiApiBaseUrls::default()
    };
    let registry = AiProviderRegistry::with_base_urls(
        tmp.path().to_path_buf(),
        "opencode-go/deepseek-custom-msg".to_string(),
        false,
        base_urls,
    );
    let cfg = AiRuntimeConfig {
        provider: AiProviderId::Opencode,
        transport: AiTransportMode::Api,
        model: "opencode-go/deepseek-custom-msg".to_string(),
        opencode_fallback_model: "auto".to_string(),
        api_key: Some("oc-cache-key".to_string()),
        agent_home_dir: tmp.path().to_path_buf(),
        simulate_mode: false,
    };
    let (_models, source) = registry.list_models(&cfg).await;
    assert_eq!(source, "api");
    let fetches_after_list = *model_fetches.lock().unwrap();
    assert_eq!(fetches_after_list, 1);

    let req = make_agent_build_request(
        &tmp,
        AiProviderId::Opencode,
        "opencode-go/deepseek-custom-msg",
        "oc-cache-key",
    );
    let (tx, _rx) = mpsc::channel(32);
    let mut logs = Vec::new();
    run_api_build_agent_with_registry(
        &req,
        &work_cwd,
        &staged_dir,
        "Build with cached override.",
        &tx,
        &mut logs,
        &registry,
    )
    .await
    .unwrap();
    assert_eq!(*model_fetches.lock().unwrap(), fetches_after_list);

    // 2. Cold cache path: fresh build agent with base_url_override fetches /v1/models on miss.
    let cold_req = make_agent_build_request(
        &tmp,
        AiProviderId::Opencode,
        "opencode-go/deepseek-cold-msg",
        "oc-cold-key",
    );
    let cold_base = format!("http://{addr}");
    run_api_build_agent_with_base_url(
        &cold_req,
        &work_cwd,
        &staged_dir,
        "Build with cold catalog override.",
        &tx,
        &mut logs,
        Some(&cold_base),
    )
    .await
    .unwrap();

    // 3. Empty model IDs after prefix are rejected cleanly before hitting upstream.
    for invalid_model in ["opencode-go/", "opencode/", "   "] {
        let mut bad_cfg = cfg.clone();
        bad_cfg.model = invalid_model.to_string();
        let conn = registry.test_connection(&bad_cfg).await;
        assert!(!conn.ok, "expected failure for invalid model {invalid_model:?}");

        let bad_req =
            make_agent_build_request(&tmp, AiProviderId::Opencode, invalid_model, "oc-bad-key");
        let err = run_api_build_agent_with_base_url(
            &bad_req,
            &work_cwd,
            &staged_dir,
            "Should fail.",
            &tx,
            &mut logs,
            Some(&cold_base),
        )
        .await
        .unwrap_err();
        assert!(
            err.to_ascii_lowercase().contains("empty"),
            "unexpected error for {invalid_model:?}: {err}"
        );
    }

    server.abort();

    let reqs = recorded.lock().unwrap();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0].path, "/go/anthropic/v1/messages");
    assert_eq!(reqs[0].body["model"], "deepseek-custom-msg");
    assert!(reqs[0]
        .opencode_session
        .as_deref()
        .is_some_and(|s| s.starts_with("ses_")));
    assert_eq!(reqs[1].path, "/anthropic/v1/messages");
    assert_eq!(reqs[1].body["model"], "deepseek-cold-msg");
    assert!(reqs[1]
        .opencode_session
        .as_deref()
        .is_some_and(|s| s.starts_with("ses_")));
}
