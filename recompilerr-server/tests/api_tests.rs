use std::collections::HashSet;
use std::io::{Cursor, Write};
use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use recompilerr_server::api::router::build_router;
use recompilerr_server::config::{ServerConfig, APP_VERSION};
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::seed::maybe_seed_demo_data;
use serde_json::{json, Value};
use tempfile::TempDir;
use tower::ServiceExt;
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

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

fn create_sample_switch_zip_bytes(entry_path: &str) -> Vec<u8> {
    let cursor = Cursor::new(Vec::new());
    let mut zw = ZipWriter::new(cursor);
    let opts = SimpleFileOptions::default();
    zw.start_file(entry_path, opts).unwrap();
    zw.write_all(b"NSO0-SAMPLE-SWITCH-PAYLOAD-BYTES-FOR-TESTS")
        .unwrap();
    zw.start_file("romfs/info.txt", opts).unwrap();
    zw.write_all(b"recompilerr test romfs").unwrap();
    zw.finish().unwrap().into_inner()
}

#[tokio::test]
async fn test_full_auth_rbac_users_settings_consoles_and_openapi() {
    let tmp = TempDir::new().unwrap();
    let mut cfg = ServerConfig::for_temp_dir(tmp.path(), true).unwrap();
    // This test sends many wrong passwords; login_throttle_tests.rs covers the limit.
    cfg.login_limits.max_failures = 0;
    cfg.login_limits.max_failures_per_address = 0;
    let state = AppState::from_config(cfg).await.unwrap();
    let app = build_router(state);

    // 1. Health & Auth Status (needs_setup = true)
    let (st, body) = send_json(&app, Method::GET, "/api/v1/health", None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body["status"], "ok");
    assert_eq!(body["version"], APP_VERSION);

    let (st, body) = send_json(&app, Method::GET, "/api/v1/auth/status", None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body["needs_setup"], true);

    // 2. Initial Admin Setup
    let (st, setup_body) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/setup",
        None,
        Some(json!({
            "username": "admin",
            "display_name": "Carlos Admin",
            "password": "AdminPassword123!",
            "opencode_token": "oc_live_setup_token_9988"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let admin_token = setup_body["token"].as_str().unwrap().to_string();
    let admin_id = setup_body["user"]["id"].as_str().unwrap().to_string();
    assert_eq!(setup_body["user"]["role"], "ADMIN");
    assert!(setup_body["user"].get("password_hash").is_none());

    // Second setup must return 409 Conflict
    let (st, _) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/setup",
        None,
        Some(json!({ "username": "other", "password": "OtherPassword123!" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);

    // Auth status now false
    let (st, body) = send_json(&app, Method::GET, "/api/v1/auth/status", None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body["needs_setup"], false);

    // 3. Login + Me + Bad Password
    let (st, _) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "username": "admin", "password": "wrong" })),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    let (st, login_body) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "username": "admin", "password": "AdminPassword123!", "remember": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(login_body["user"]["last_login_at"].is_string());

    let (st, me_body) =
        send_json(&app, Method::GET, "/api/v1/auth/me", Some(&admin_token), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(me_body["username"], "admin");

    // 4. Create standard USER + RBAC 403 tests
    let (st, created_user) = send_json(
        &app,
        Method::POST,
        "/api/v1/users",
        Some(&admin_token),
        Some(json!({
            "username": "elena",
            "display_name": "Elena Ruiz",
            "password": "ElenaPassword123!",
            "role": "USER"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let elena_id = created_user["id"].as_str().unwrap().to_string();

    let (st, elena_login) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "username": "elena", "password": "ElenaPassword123!" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let user_token = elena_login["token"].as_str().unwrap().to_string();

    // Standard USER gets 403 on admin endpoints
    for (method, path) in [
        (Method::GET, "/api/v1/users"),
        (Method::GET, "/api/v1/settings"),
        (Method::POST, "/api/v1/uploads"),
        (Method::GET, "/api/v1/uploads"),
        (Method::POST, "/api/v1/consoles/detect"),
    ] {
        let (st, _) = send_json(&app, method, path, Some(&user_token), None).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "expected 403 for USER on {}", path);
    }

    // Admin self-protection: cannot demote/disable/delete self
    let (st, _) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{}", admin_id),
        Some(&admin_token),
        Some(json!({ "role": "USER" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    let (st, _) = send_json(
        &app,
        Method::DELETE,
        &format!("/api/v1/users/{}", admin_id),
        Some(&admin_token),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // Admin updates & deletes another user
    let (st, patched) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{}", elena_id),
        Some(&admin_token),
        Some(json!({ "display_name": "Elena R." })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(patched["display_name"], "Elena R.");

    let (st, users_list) =
        send_json(&app, Method::GET, "/api/v1/users", Some(&admin_token), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(users_list.as_array().unwrap().len(), 2);

    // Change password as elena
    let (st, body) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/change-password",
        Some(&user_token),
        Some(json!({
            "current_password": "ElenaPassword123!",
            "new_password": "NewElenaPassword456!"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body["ok"], true);

    let (st, _) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "username": "elena", "password": "NewElenaPassword456!" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // Login must not reveal whether a username exists or is disabled without the right password
    let (st, _) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{}", elena_id),
        Some(&admin_token),
        Some(json!({ "active": false })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let long_password = "x".repeat(100_000);
    let mut failures = Vec::new();
    for username in ["admin", " ADMIN ", "elena", " Elena ", "nobody", " NoBody ", ""] {
        for password in ["wrong", "", long_password.as_str()] {
            failures.push(
                send_json(
                    &app,
                    Method::POST,
                    "/api/v1/auth/login",
                    None,
                    Some(json!({ "username": username, "password": password })),
                )
                .await,
            );
        }
    }
    assert_eq!(failures[0].0, StatusCode::UNAUTHORIZED);
    assert!(failures.iter().all(|f| *f == failures[0]));

    // The right password still explains that the account is disabled
    let (st, body) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "username": "elena", "password": "NewElenaPassword456!" })),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert!(body.to_string().contains("disabled"));

    // Delete elena
    let (st, del_body) = send_json(
        &app,
        Method::DELETE,
        &format!("/api/v1/users/{}", elena_id),
        Some(&admin_token),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(del_body["deleted"], true);

    // 5. Settings Persistence + OpenCode Models + OpenCode Test + Server Status
    let (st, initial_settings) = send_json(
        &app,
        Method::GET,
        "/api/v1/settings",
        Some(&admin_token),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(initial_settings["opencode_fallback_model"], "auto");

    let (st, openapi_spec) = send_json(
        &app,
        Method::GET,
        "/api/v1/openapi.json",
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        openapi_spec["components"]["schemas"]["AppSettings"]["properties"]
            .get("opencode_fallback_model")
            .is_some()
    );
    assert!(
        openapi_spec["components"]["schemas"]["UpdateSettingsRequest"]["properties"]
            .get("opencode_fallback_model")
            .is_some()
    );

    let (st, models_body) = send_json(
        &app,
        Method::GET,
        "/api/v1/settings/opencode-models",
        Some(&admin_token),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(!models_body["models"].as_array().unwrap().is_empty());
    assert_eq!(models_body["current_model"], "opencode/big-pickle");

    let (st, usage_body) = send_json(
        &app,
        Method::GET,
        "/api/v1/settings/opencode-usage",
        Some(&admin_token),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(usage_body["quota_available"], true);
    assert!(usage_body["rolling_5h"]["remaining_percent"].as_f64().is_some());
    assert!(usage_body["weekly"]["remaining_percent"].as_f64().is_some());
    assert!(usage_body["monthly"]["remaining_percent"].as_f64().is_some());

    let (st, settings_body) = send_json(
        &app,
        Method::PUT,
        "/api/v1/settings",
        Some(&admin_token),
        Some(json!({
            "opencode_model": "opencode-go/deepseek-v4.1-flash",
            "opencode_fallback_model": "opencode-go/deepseek-v4-pro",
            "cpu_assigned": 2,
            "concurrency": 2,
            "check_frequency": "daily",
            "auto_recompile": true,
            "retention": "last3",
            "quiet_enabled": true,
            "quiet_rules": [
                { "id": "r1", "start": "09:00", "end": "23:00", "days": ["L", "M", "X", "J", "V"] }
            ],
            "github_token": "ghp_1234567890abcdef",
            "target_os": { "windows": true, "linux": true, "steamdeck": true, "macos": false }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(settings_body["opencode_fallback_model"], "opencode-go/deepseek-v4-pro");
    assert_eq!(settings_body["target_os"]["linux"], true);
    assert_eq!(settings_body["target_os"]["steamdeck"], true);

    // Fallback model options: specific model, none (disabled), auto (and empty -> auto), plus invalid rejection
    for (value, expected_status, expected_saved) in [
        ("none", StatusCode::OK, Some("none")),
        ("NONE", StatusCode::OK, Some("none")),
        ("opencode/deepseek-v4.1-flash-free", StatusCode::OK, Some("opencode/deepseek-v4.1-flash-free")),
        ("", StatusCode::OK, Some("auto")),
        ("auto", StatusCode::OK, Some("auto")),
        ("   ", StatusCode::BAD_REQUEST, None),
        ("bad model", StatusCode::BAD_REQUEST, None),
        ("no-slash", StatusCode::BAD_REQUEST, None),
        ("/foo", StatusCode::BAD_REQUEST, None),
        ("foo/", StatusCode::BAD_REQUEST, None),
    ] {
        let (st, body) = send_json(
            &app,
            Method::PUT,
            "/api/v1/settings",
            Some(&admin_token),
            Some(json!({ "opencode_fallback_model": value })),
        )
        .await;
        assert_eq!(st, expected_status, "fallback={value:?}");
        if let Some(saved) = expected_saved {
            assert_eq!(body["opencode_fallback_model"], saved);
        }
    }
    let (st, current_after_fallback) = send_json(
        &app,
        Method::GET,
        "/api/v1/settings",
        Some(&admin_token),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(current_after_fallback["opencode_fallback_model"], "auto");

    // Every check frequency can be saved, and an unknown one is rejected without changing it
    for (freq, expected) in [
        ("3days", StatusCode::OK),
        ("weekly", StatusCode::OK),
        ("biweekly", StatusCode::OK),
        ("manual", StatusCode::OK),
        ("daily", StatusCode::OK),
        ("15days", StatusCode::BAD_REQUEST),
    ] {
        let (st, body) = send_json(
            &app,
            Method::PUT,
            "/api/v1/settings",
            Some(&admin_token),
            Some(json!({ "check_frequency": freq })),
        )
        .await;
        assert_eq!(st, expected, "{freq}");
        if st == StatusCode::OK {
            assert_eq!(body["check_frequency"], freq);
        }
    }
    let (st, current) = send_json(
        &app,
        Method::GET,
        "/api/v1/settings",
        Some(&admin_token),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(current["check_frequency"], "daily");

    // Reject disabling every target OS
    let (st, _) = send_json(
        &app,
        Method::PUT,
        "/api/v1/settings",
        Some(&admin_token),
        Some(json!({
            "target_os": { "windows": false, "linux": false, "steamdeck": false, "macos": false }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(
        settings_body["opencode_model"],
        "opencode-go/deepseek-v4.1-flash"
    );
    assert_eq!(settings_body["concurrency"], 2);
    assert_eq!(settings_body["check_frequency"], "daily");
    assert_eq!(settings_body["retention"], "last3");
    assert_eq!(settings_body["github_token_set"], true);
    assert!(settings_body["github_token_masked"].is_string());

    let (st, test_oc) = send_json(
        &app,
        Method::POST,
        "/api/v1/settings/test-opencode",
        Some(&admin_token),
        Some(json!({
            "token": "oc_live_verified_123456",
            "model": "opencode-go/deepseek-v4-pro"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(test_oc["ok"], true);

    let (st, srv_status) = send_json(
        &app,
        Method::GET,
        "/api/v1/server/status",
        Some(&admin_token),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(srv_status["version"], APP_VERSION);
    assert!(srv_status["storage"]["total_bytes"].as_u64().unwrap() > 0);
    // Builds of this server run in its own process
    assert_eq!(srv_status["builds_isolated"], false);

    // 6. Consoles list + Switch keys JSON verify
    let (st, consoles) = send_json(
        &app,
        Method::GET,
        "/api/v1/consoles",
        Some(&admin_token),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let arr = consoles.as_array().unwrap();
    assert_eq!(arr.len(), 4);
    assert_eq!(arr[0]["id"], "switch");
    assert_eq!(arr[0]["enabled"], true);
    assert_eq!(arr[1]["id"], "switch2");
    assert_eq!(arr[1]["enabled"], true);
    assert_eq!(arr[2]["id"], "n64");
    assert_eq!(arr[2]["future"], true);

    let (st, console_updated) = send_json(
        &app,
        Method::POST,
        "/api/v1/consoles/switch/keys",
        Some(&admin_token),
        Some(json!({ "file_name": "prod.keys" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(console_updated["aux_status"], "configured");

    let archive = json!({
        "file_name": "sample.zip",
        "entry_names": ["Sample [04000000DEAD0000].nup"],
    });
    let detect = "/api/v1/consoles/detect";
    let (st, found) =
        send_json(&app, Method::POST, detect, Some(&admin_token), Some(archive.clone())).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(found["console_id"], "switch2");
    assert_eq!(found["confidence"], "strong");
    assert_eq!(found["signals"][0], json!({ "kind": "title_id", "value": "04000000DEAD0000" }));
    // The names inside are optional
    let only_name = json!({ "file_name": "sample.zip" });
    let (st, found) = send_json(&app, Method::POST, detect, Some(&admin_token), Some(only_name)).await;
    assert_eq!((st, &found["console_id"]), (StatusCode::OK, &Value::Null));
    let (st, _) = send_json(&app, Method::POST, detect, None, Some(archive)).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // 7. Cloud Providers endpoint & OpenAPI 3.1 Spec
    let (st, cloud_status) = send_json(
        &app,
        Method::GET,
        "/api/v1/cloud/providers",
        Some(&admin_token),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(cloud_status["storage_backend"], "local");
    assert_eq!(cloud_status["providers"].as_array().unwrap().len(), 4);
    assert_eq!(cloud_status["providers"][0]["id"], "google_drive");
    assert_eq!(cloud_status["providers"][0]["enabled"], true);
    assert_eq!(cloud_status["providers"][1]["id"], "dropbox");
    assert_eq!(cloud_status["providers"][1]["future"], true);
    assert_eq!(cloud_status["providers"][3]["id"], "webdav");
    assert_eq!(cloud_status["providers"][3]["enabled"], true);
    assert_eq!(cloud_status["providers"][3]["future"], false);

    let (st, openapi) = send_json(&app, Method::GET, "/api/v1/openapi.json", None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(openapi["openapi"].as_str().unwrap().starts_with("3.1"));
    assert_eq!(openapi["info"]["version"], APP_VERSION);
    assert!(openapi["paths"]["/api/v1/games"].is_object());
    assert!(openapi["paths"]["/api/v1/uploads"].is_object());
    assert!(openapi["paths"]["/api/v1/consoles/detect"].is_object());
    assert!(openapi["paths"]["/api/v1/cloud/providers"].is_object());
    assert!(openapi["paths"]["/api/v1/events"].is_object());
    let status_fields = &openapi["components"]["schemas"]["ServerStatus"]["properties"];
    for field in ["storage_backend", "active_cloud_provider", "cloud_connected"] {
        assert!(status_fields[field].is_object(), "{field}");
    }
}

#[tokio::test]
async fn test_chunked_upload_cover_recompile_redaction_download_and_delete() {
    let tmp = TempDir::new().unwrap();
    let cfg = ServerConfig::for_temp_dir(tmp.path(), true).unwrap();
    let state = AppState::from_config(cfg).await.unwrap();
    let app = build_router(state);

    // Setup admin + regular user
    let (_, setup_body) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/setup",
        None,
        Some(json!({
            "username": "admin",
            "password": "AdminPassword123!"
        })),
    )
    .await;
    let admin_token = setup_body["token"].as_str().unwrap().to_string();

    send_json(
        &app,
        Method::POST,
        "/api/v1/users",
        Some(&admin_token),
        Some(json!({
            "username": "player",
            "display_name": "Player One",
            "password": "PlayerPassword123!",
            "role": "USER"
        })),
    )
    .await;
    let (_, player_login) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "username": "player", "password": "PlayerPassword123!" })),
    )
    .await;
    let user_token = player_login["token"].as_str().unwrap().to_string();

    // Test cancel upload
    let (st, cancel_sess) = send_json(
        &app,
        Method::POST,
        "/api/v1/uploads",
        Some(&admin_token),
        Some(json!({
            "file_name": "temp.zip",
            "total_bytes": 100,
            "console_id": "switch",
            "auto_recompile": false
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let cancel_id = cancel_sess["id"].as_str().unwrap();
    let (st, canceled) = send_json(
        &app,
        Method::DELETE,
        &format!("/api/v1/uploads/{}", cancel_id),
        Some(&admin_token),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(canceled["canceled"], true);

    // Multi-chunk real Switch .zip upload
    let zip_bytes = create_sample_switch_zip_bytes("010093801237C000/exefs/main.nso");
    let total_len = zip_bytes.len() as u64;
    let split = zip_bytes.len() / 2;

    let (st, session) = send_json(
        &app,
        Method::POST,
        "/api/v1/uploads",
        Some(&admin_token),
        Some(json!({
            "file_name": "Metroid_Dread_Dump.zip",
            "total_bytes": total_len,
            "console_id": "switch",
            "auto_recompile": false
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let upload_id = session["id"].as_str().unwrap().to_string();

    // Chunk 1
    let req1 = Request::builder()
        .method(Method::PATCH)
        .uri(format!("/api/v1/uploads/{}", upload_id))
        .header("authorization", format!("Bearer {}", admin_token))
        .header("x-chunk-offset", "0")
        .body(Body::from(zip_bytes[..split].to_vec()))
        .unwrap();
    let resp1 = app.clone().oneshot(req1).await.unwrap();
    assert_eq!(resp1.status(), StatusCode::OK);

    // Chunk 2
    let req2 = Request::builder()
        .method(Method::PATCH)
        .uri(format!("/api/v1/uploads/{}", upload_id))
        .header("authorization", format!("Bearer {}", admin_token))
        .header("x-chunk-offset", split.to_string())
        .body(Body::from(zip_bytes[split..].to_vec()))
        .unwrap();
    let resp2 = app.clone().oneshot(req2).await.unwrap();
    assert_eq!(resp2.status(), StatusCode::OK);
    let body2: Value = serde_json::from_slice(&resp2.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(body2["uploaded_bytes"].as_u64().unwrap(), total_len);

    // Complete upload
    let (st, game) = send_json(
        &app,
        Method::POST,
        &format!("/api/v1/uploads/{}/complete", upload_id),
        Some(&admin_token),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let game_id = game["id"].as_str().unwrap().to_string();
    assert_eq!(game["title"], "Metroid Dread");
    assert_eq!(game["title_id"], "010093801237C000");
    assert_eq!(game["status"], "uncompiled");

    // Upload cover PNG via multipart
    let boundary = "RECOMPILERRBOUNDARY";
    let png_header: Vec<u8> = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x01];
    let mut mp_body = Vec::new();
    mp_body.extend_from_slice(
        format!(
            "--{b}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"cover.png\"\r\nContent-Type: image/png\r\n\r\n",
            b = boundary
        )
        .as_bytes(),
    );
    mp_body.extend_from_slice(&png_header);
    mp_body.extend_from_slice(format!("\r\n--{}--\r\n", boundary).as_bytes());

    let cover_req = Request::builder()
        .method(Method::POST)
        .uri(format!("/api/v1/games/{}/cover", game_id))
        .header("authorization", format!("Bearer {}", admin_token))
        .header(
            "content-type",
            format!("multipart/form-data; boundary={}", boundary),
        )
        .body(Body::from(mp_body))
        .unwrap();
    let cover_resp = app.clone().oneshot(cover_req).await.unwrap();
    assert_eq!(cover_resp.status(), StatusCode::OK);

    // Fetch cover publicly
    let get_cover = Request::builder()
        .method(Method::GET)
        .uri(format!("/api/v1/games/{}/cover", game_id))
        .body(Body::empty())
        .unwrap();
    let cover_get_resp = app.clone().oneshot(get_cover).await.unwrap();
    assert_eq!(cover_get_resp.status(), StatusCode::OK);
    assert_eq!(
        cover_get_resp.headers().get("content-type").unwrap(),
        "image/png"
    );
    let cover_bytes = cover_get_resp.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(cover_bytes.as_ref(), png_header.as_slice());

    // Patch title + clear_cover
    let (st, patched) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/v1/games/{}", game_id),
        Some(&admin_token),
        Some(json!({ "title": "Metroid Dread Special", "clear_cover": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(patched["title"], "Metroid Dread Special");
    assert!(patched["cover_url"].is_null());

    // Trigger simulated recompile and wait until ready
    let (st, queued) = send_json(
        &app,
        Method::POST,
        &format!("/api/v1/games/{}/recompile", game_id),
        Some(&admin_token),
        Some(json!({ "force": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(queued["status"], "queued");

    // A busy disk makes builds much slower, so the limit is only for one that is stuck
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    let ready_game = loop {
        tokio::time::sleep(Duration::from_millis(150)).await;
        let (_, current) = send_json(
            &app,
            Method::GET,
            &format!("/api/v1/games/{}", game_id),
            Some(&admin_token),
            None,
        )
        .await;
        if current["status"] == "ready" {
            break current;
        }
        assert_ne!(current["status"], "failed", "{}", current);
        assert!(std::time::Instant::now() < deadline, "not ready in time: {}", current);
    };
    assert_eq!(ready_game["status"], "ready");
    assert_eq!(ready_game["has_build"], true);
    assert!(ready_game["strategy"].is_object());
    assert!(!ready_game["logs"].as_array().unwrap().is_empty());

    // Verify USER role redaction on GET /games/:id and GET /games
    let (st, user_view) = send_json(
        &app,
        Method::GET,
        &format!("/api/v1/games/{}", game_id),
        Some(&user_token),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(user_view["strategy"].is_null());
    assert!(user_view["logs"].as_array().unwrap().is_empty());

    // Stream real .zip download via ?token= query param as USER
    let dl_req = Request::builder()
        .method(Method::GET)
        .uri(format!(
            "/api/v1/games/{}/download?os=windows&token={}",
            game_id, user_token
        ))
        .body(Body::empty())
        .unwrap();
    let dl_resp = app.clone().oneshot(dl_req).await.unwrap();
    assert_eq!(dl_resp.status(), StatusCode::OK);
    assert_eq!(
        dl_resp.headers().get("content-type").unwrap(),
        "application/zip"
    );
    assert!(dl_resp
        .headers()
        .get("content-disposition")
        .unwrap()
        .to_str()
        .unwrap()
        .contains("attachment; filename="));

    let dl_bytes = dl_resp.into_body().collect().await.unwrap().to_bytes();
    let archive = ZipArchive::new(Cursor::new(dl_bytes.to_vec())).unwrap();
    assert!(!archive.is_empty());

    // Delete game
    let (st, del) = send_json(
        &app,
        Method::DELETE,
        &format!("/api/v1/games/{}", game_id),
        Some(&admin_token),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(del["deleted"], true);

    let (st, _) = send_json(
        &app,
        Method::GET,
        &format!("/api/v1/games/{}", game_id),
        Some(&admin_token),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn test_demo_seed_produces_all_statuses_and_valid_zip_downloads() {
    let tmp = TempDir::new().unwrap();
    let mut cfg = ServerConfig::for_temp_dir(tmp.path(), true).unwrap();

    // Without an explicit password the seed must fail and leave no accounts behind
    let unset = AppState::from_config(cfg.clone()).await.unwrap();
    let err = maybe_seed_demo_data(&unset).await.unwrap_err();
    assert!(err.contains("RECOMPILERR_DEMO_PASSWORD"));
    assert_eq!(unset.user_repo.count().await.unwrap(), 0);
    drop(unset);

    let demo_password = uuid::Uuid::new_v4().to_string();
    cfg.demo_password = Some(demo_password.clone());
    let state = AppState::from_config(cfg).await.unwrap();
    maybe_seed_demo_data(&state).await.unwrap();
    let app = build_router(state);

    // Login as seeded admin & elena
    let (st, admin_login) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "username": "admin", "password": demo_password })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let admin_token = admin_login["token"].as_str().unwrap().to_string();

    let (st, elena_login) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "username": "elena", "password": demo_password })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let elena_token = elena_login["token"].as_str().unwrap().to_string();

    // Check all 9 statuses exist across seeded Switch games
    let (st, games_json) = send_json(
        &app,
        Method::GET,
        "/api/v1/games?console=switch",
        Some(&admin_token),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let games = games_json.as_array().unwrap();
    assert_eq!(games.len(), 10);

    let statuses: HashSet<String> = games
        .iter()
        .map(|g| g["status"].as_str().unwrap().to_string())
        .collect();
    for expected in [
        "uncompiled",
        "searching",
        "preparing",
        "queued",
        "recompiling",
        "ready",
        "update_available",
        "no_project_found",
        "failed",
    ] {
        assert!(statuses.contains(expected), "missing status {}", expected);
    }

    // Download seeded BotW zip artifact via ?token=
    let dl_req = Request::builder()
        .method(Method::GET)
        .uri(format!(
            "/api/v1/games/zelda-botw/download?os=windows&token={}",
            elena_token
        ))
        .body(Body::empty())
        .unwrap();
    let dl_resp = app.clone().oneshot(dl_req).await.unwrap();
    assert_eq!(dl_resp.status(), StatusCode::OK);
    let bytes = dl_resp.into_body().collect().await.unwrap().to_bytes();
    let archive = ZipArchive::new(Cursor::new(bytes.to_vec())).unwrap();
    assert!(archive.len() >= 3); // exe + README.txt + manifest

    // Verify cover was copied for seeded BotW (when local design assets folder exists)
    let botw = games.iter().find(|g| g["id"] == "zelda-botw").unwrap();
    if botw["cover_url"].is_string() {
        let cover_req = Request::builder()
            .method(Method::GET)
            .uri("/api/v1/games/zelda-botw/cover")
            .body(Body::empty())
            .unwrap();
        let cover_resp = app.clone().oneshot(cover_req).await.unwrap();
        assert_eq!(cover_resp.status(), StatusCode::OK);
        assert_eq!(
            cover_resp.headers().get("content-type").unwrap(),
            "image/jpeg"
        );
    }

    // Verify filtering & sorting on GET /api/v1/games
    let (st, filtered) = send_json(
        &app,
        Method::GET,
        "/api/v1/games?console=switch&status=ready&q=zelda&sort=alpha",
        Some(&admin_token),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let filtered_arr = filtered.as_array().unwrap();
    assert_eq!(filtered_arr.len(), 1);
    assert_eq!(filtered_arr[0]["id"], "zelda-botw");

    // Verify POST /api/v1/games/:id/search triggers discovery
    let (st, searching) = send_json(
        &app,
        Method::POST,
        "/api/v1/games/mario-3d-world/search",
        Some(&admin_token),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(searching["status"], "searching");

    // Verify SSE endpoint auth + initial server_status event + USER redaction
    let unauth_sse = Request::builder()
        .method(Method::GET)
        .uri("/api/v1/events")
        .body(Body::empty())
        .unwrap();
    let unauth_resp = app.clone().oneshot(unauth_sse).await.unwrap();
    assert_eq!(unauth_resp.status(), StatusCode::UNAUTHORIZED);

    let sse_req = Request::builder()
        .method(Method::GET)
        .uri(format!("/api/v1/events?token={}", elena_token))
        .body(Body::empty())
        .unwrap();
    let sse_resp = app.clone().oneshot(sse_req).await.unwrap();
    assert_eq!(sse_resp.status(), StatusCode::OK);
    let ct = sse_resp
        .headers()
        .get("content-type")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(ct.starts_with("text/event-stream"));

    // Read the first SSE frame (initial server_status snapshot)
    let mut body = sse_resp.into_body();
    let first_frame = tokio::time::timeout(Duration::from_secs(2), body.frame())
        .await
        .expect("timed out waiting for initial SSE frame")
        .expect("SSE stream ended unexpectedly")
        .expect("SSE frame error");
    let frame_text = String::from_utf8_lossy(first_frame.data_ref().unwrap());
    assert!(frame_text.contains("event: server_status"));
    // Only administrators can see whether builds are isolated, here and in the API
    assert!(!frame_text.contains("builds_isolated") && !frame_text.contains("worker_online"));
    let path = "/api/v1/server/status";
    let (st, status) = send_json(&app, Method::GET, path, Some(&elena_token), None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(status.get("builds_isolated").is_none() && status.get("worker_online").is_none());
    let admin_sse = Request::builder()
        .uri(format!("/api/v1/events?token={}", admin_token))
        .body(Body::empty())
        .unwrap();
    let mut body = app.clone().oneshot(admin_sse).await.unwrap().into_body();
    let frame = tokio::time::timeout(Duration::from_secs(2), body.frame())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(String::from_utf8_lossy(frame.data_ref().unwrap()).contains("\"builds_isolated\":false"));
}
