//! Admin-bound API tokens, optional unauthenticated admin fallback, and built-in MCP server tests.

#[allow(dead_code)]
mod fakes;

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use axum::Router;
use chrono::{Duration, Utc};
use http_body_util::BodyExt;
use recompilerr_server::api::router::build_router;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::local::database::init_database;
use recompilerr_server::data::model::api_token::ApiToken;
use recompilerr_server::data::model::app_settings::AppSettings;
use recompilerr_server::data::model::build_artifact::BuildArtifact;
use recompilerr_server::data::model::cloud_config::CloudConfig;
use recompilerr_server::data::model::game_repo_info::GameRepoInfo;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::model::job_log::JobLog;
use recompilerr_server::data::model::project_candidate::ProjectCandidate;
use recompilerr_server::data::model::sse_event::SseEvent;
use recompilerr_server::data::model::storage_backend_mode::StorageBackendMode;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::data::repo::artifact_repository_impl::ArtifactRepositoryImpl;
use recompilerr_server::data::repo::game_repository_impl::GameRepositoryImpl;
use recompilerr_server::data::repo::settings_repository_impl::SettingsRepositoryImpl;
use recompilerr_server::data::repo::user_repository_impl::UserRepositoryImpl;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::cloud::cloud_storage_provider::CloudStorageProvider;
use recompilerr_server::engine::cloud::cloud_storage_registry::CloudStorageRegistry;
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use recompilerr_server::util::crypto::hash_api_token;
use serde_json::{json, Value};
use tempfile::TempDir;
use tower::ServiceExt;

use crate::fakes::fake_ai_provider::FakeAiProvider;
use crate::fakes::fake_build_runner::FakeBuildRunner;
use crate::fakes::fake_cloud_provider::FakeCloudStorageProvider;
use crate::fakes::sample_game::sample_game;

async fn send_req(
    app: &Router,
    method: Method,
    uri: &str,
    auth_header: Option<(&str, &str)>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some((h, v)) = auth_header {
        builder = builder.header(h, v);
    }
    let req = if let Some(b) = body {
        builder
            .header("content-type", "application/json")
            .body(Body::from(b.to_string()))
            .unwrap()
    } else {
        builder.body(Body::empty()).unwrap()
    };
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, json)
}

#[tokio::test]
async fn test_api_tokens_rbac_lifecycle_and_admin_demotion_invalidation() {
    let tmp = TempDir::new().unwrap();
    let config = ServerConfig::for_temp_dir(tmp.path(), true).unwrap();
    let state = AppState::from_config(config).await.unwrap();
    let app = build_router(state.clone());

    // Setup primary admin
    let (st, setup) = send_req(
        &app,
        Method::POST,
        "/api/v1/auth/setup",
        None,
        Some(json!({ "username": "admin1", "password": "AdminPassword123!" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let admin1_jwt = format!("Bearer {}", setup["token"].as_str().unwrap());

    // Create a second admin and a regular user
    let (st, admin2) = send_req(
        &app,
        Method::POST,
        "/api/v1/users",
        Some(("authorization", &admin1_jwt)),
        Some(json!({ "username": "admin2", "display_name": "Admin Two", "password": "AdminPassword123!", "role": "ADMIN" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let admin2_id = admin2["id"].as_str().unwrap().to_string();

    let (st, _) = send_req(
        &app,
        Method::POST,
        "/api/v1/users",
        Some(("authorization", &admin1_jwt)),
        Some(json!({ "username": "player", "display_name": "Player", "password": "PlayerPassword123!", "role": "USER" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let (_, admin2_login) = send_req(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "username": "admin2", "password": "AdminPassword123!" })),
    )
    .await;
    let admin2_jwt = format!("Bearer {}", admin2_login["token"].as_str().unwrap());

    let (_, user_login) = send_req(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "username": "player", "password": "PlayerPassword123!" })),
    )
    .await;
    let user_jwt = format!("Bearer {}", user_login["token"].as_str().unwrap());

    // Regular USER gets 403 on all /api/v1/api-tokens endpoints
    let (st, _) = send_req(&app, Method::GET, "/api/v1/api-tokens", Some(("authorization", &user_jwt)), None).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _) = send_req(
        &app,
        Method::POST,
        "/api/v1/api-tokens",
        Some(("authorization", &user_jwt)),
        Some(json!({ "name": "Not Allowed" })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Admin2 creates a token: raw secret returned once with `rcp_` prefix
    let (st, created) = send_req(
        &app,
        Method::POST,
        "/api/v1/api-tokens",
        Some(("authorization", &admin2_jwt)),
        Some(json!({ "name": "Automation CLI", "expires_in_days": 30 })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let raw_token = created["token"].as_str().unwrap().to_string();
    assert!(raw_token.starts_with("rcp_"));
    let tok_id = created["api_token"]["id"].as_str().unwrap().to_string();
    assert_eq!(created["api_token"]["owner_username"], "admin2");
    assert!(created["api_token"]["token_hash"].is_null());

    // Subsequent GET only returns masked prefix, never raw secret or trailing secret chars
    let (st, list) = send_req(&app, Method::GET, "/api/v1/api-tokens", Some(("authorization", &admin1_jwt)), None).await;
    assert_eq!(st, StatusCode::OK);
    let list_str = list.to_string();
    assert!(!list_str.contains(&raw_token));
    let prefix = list[0]["token_prefix"].as_str().unwrap();
    assert!(prefix.starts_with("rcp_"));
    assert!(!prefix.ends_with(&raw_token[raw_token.len() - 4..]));
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert!(list[0]["last_used_at"].is_null());

    // Accepted via Authorization: Bearer, X-API-Key, and ?token=
    let bearer_api_tok = format!("Bearer {}", raw_token);
    let (st, _) = send_req(&app, Method::GET, "/api/v1/settings", Some(("authorization", &bearer_api_tok)), None).await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = send_req(&app, Method::GET, "/api/v1/settings", Some(("x-api-key", &raw_token)), None).await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = send_req(&app, Method::GET, &format!("/api/v1/settings?token={}", raw_token), None, None).await;
    assert_eq!(st, StatusCode::OK);

    // Using the token updates `last_used_at`
    let (st, list_after_use) = send_req(&app, Method::GET, "/api/v1/api-tokens", Some(("authorization", &admin1_jwt)), None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        list_after_use[0]["last_used_at"].as_str().is_some(),
        "last_used_at should be recorded after token authentication"
    );

    // Demoting admin2 to USER immediately invalidates all tokens bound to admin2
    let (st, _) = send_req(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{}", admin2_id),
        Some(("authorization", &admin1_jwt)),
        Some(json!({ "role": "USER" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = send_req(&app, Method::GET, "/api/v1/settings", Some(("x-api-key", &raw_token)), None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // Create & revoke a token as admin1
    let (st, created1) = send_req(
        &app,
        Method::POST,
        "/api/v1/api-tokens",
        Some(("authorization", &admin1_jwt)),
        Some(json!({ "name": "Temp Token" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let tok1_raw = created1["token"].as_str().unwrap().to_string();
    let tok1_id = created1["api_token"]["id"].as_str().unwrap().to_string();

    let (st, _) = send_req(&app, Method::DELETE, &format!("/api/v1/api-tokens/{}", tok1_id), Some(("authorization", &admin1_jwt)), None).await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = send_req(&app, Method::GET, "/api/v1/settings", Some(("x-api-key", &tok1_raw)), None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // Already-revoked token returns 404 api_token_not_found
    let (st, body) = send_req(&app, Method::DELETE, &format!("/api/v1/api-tokens/{}", tok_id), Some(("authorization", &admin1_jwt)), None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], "api_token_not_found");
}

#[tokio::test]
async fn test_unauthenticated_flag_semantics_force_auth_and_mcp_server() {
    let tmp = TempDir::new().unwrap();
    let config = ServerConfig::for_temp_dir(tmp.path(), true).unwrap();
    let state = AppState::from_config(config).await.unwrap();
    state.game_repo.upsert(&sample_game("zelda-mcp")).await.unwrap();
    let app = build_router(state.clone());

    let (_, setup) = send_req(
        &app,
        Method::POST,
        "/api/v1/auth/setup",
        None,
        Some(json!({ "username": "rootadmin", "password": "AdminPassword123!" })),
    )
    .await;
    let admin_jwt = format!("Bearer {}", setup["token"].as_str().unwrap());

    // Create a regular user to verify explicit USER JWT never gets silently elevated
    let (st, _) = send_req(
        &app,
        Method::POST,
        "/api/v1/users",
        Some(("authorization", &admin_jwt)),
        Some(json!({ "username": "normal", "display_name": "Normal", "password": "PlayerPassword123!", "role": "USER" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let (_, user_login) = send_req(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "username": "normal", "password": "PlayerPassword123!" })),
    )
    .await;
    let user_jwt = format!("Bearer {}", user_login["token"].as_str().unwrap());

    // Default secure state: tokenless REST & MCP return 401
    let (st, _) = send_req(&app, Method::GET, "/api/v1/games", None, None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    let (st, _) = send_req(
        &app,
        Method::POST,
        "/api/v1/mcp",
        None,
        Some(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize" })),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // Disable api_auth_required as rootadmin
    let (st, updated_settings) = send_req(
        &app,
        Method::PUT,
        "/api/v1/settings",
        Some(("authorization", &admin_jwt)),
        Some(json!({ "api_auth_required": false })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(updated_settings["api_auth_required"], false);
    assert_eq!(updated_settings["api_unauthenticated_admin_username"], "rootadmin");

    // Tokenless REST & MCP now succeed as rootadmin
    let (st, games) = send_req(&app, Method::GET, "/api/v1/games", None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(games.as_array().unwrap().len(), 1);

    // Explicit invalid token STILL returns 401 (never falls back to unauthenticated admin!)
    let (st, _) = send_req(
        &app,
        Method::GET,
        "/api/v1/games",
        Some(("authorization", "Bearer rcp_invalid_token")),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // Explicit USER JWT STILL stays USER (403 on admin endpoints!)
    let (st, _) = send_req(&app, Method::GET, "/api/v1/settings", Some(("authorization", &user_jwt)), None).await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // MCP initialize, tools/list, tools/call (list_games, get_settings), resources/read
    let (st, init_resp) = send_req(
        &app,
        Method::POST,
        "/api/v1/mcp",
        None,
        Some(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(init_resp["result"]["serverInfo"]["name"], "recompilerr");

    let (st, tools_resp) = send_req(
        &app,
        Method::POST,
        "/api/v1/mcp",
        None,
        Some(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(tools_resp["result"]["tools"].as_array().unwrap().len() >= 10);

    let (st, call_resp) = send_req(
        &app,
        Method::POST,
        "/api/v1/mcp",
        None,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "list_games", "arguments": {} }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(call_resp["result"]["isError"], false);
    assert_eq!(call_resp["result"]["structuredContent"]["games"][0]["id"], "zelda-mcp");

    let (st, res_resp) = send_req(
        &app,
        Method::POST,
        "/api/v1/mcp",
        None,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "resources/read",
            "params": { "uri": "recompilerr://games/zelda-mcp" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(res_resp["result"]["contents"][0]["text"]
        .as_str()
        .unwrap()
        .contains("zelda-mcp"));

    // OpenAPI includes the new endpoints and schemas (including GET and DELETE /api/v1/mcp)
    let (st, openapi) = send_req(&app, Method::GET, "/api/v1/openapi.json", None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(openapi["paths"]["/api/v1/api-tokens"]["post"].is_object());
    assert!(openapi["paths"]["/api/v1/mcp"]["post"].is_object());
    assert!(openapi["paths"]["/api/v1/mcp"]["get"].is_object());
    assert!(openapi["paths"]["/api/v1/mcp"]["delete"].is_object());
    assert!(openapi["components"]["schemas"]["ApiToken"].is_object());

    // Verify RECOMPILERR_FORCE_AUTH=true refuses disabling api_auth_required (409)
    // and MCP get_settings reflects api_auth_required=true even if DB had false
    let tmp_forced = TempDir::new().unwrap();
    let mut cfg_forced = ServerConfig::for_temp_dir(tmp_forced.path(), true).unwrap();
    cfg_forced.force_auth = true;
    let forced_state = AppState::from_config(cfg_forced).await.unwrap();
    forced_state
        .settings_repo
        .update_settings(&mut |s| {
            s.api_auth_required = false;
            true
        })
        .await
        .unwrap();
    let forced_app = build_router(forced_state);
    let (_, s2) = send_req(
        &forced_app,
        Method::POST,
        "/api/v1/auth/setup",
        None,
        Some(json!({ "username": "locked", "password": "AdminPassword123!" })),
    )
    .await;
    let locked_jwt = format!("Bearer {}", s2["token"].as_str().unwrap());
    let (st, err) = send_req(
        &forced_app,
        Method::PUT,
        "/api/v1/settings",
        Some(("authorization", &locked_jwt)),
        Some(json!({ "api_auth_required": false })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(err["code"], "api_auth_locked_by_config");

    let (st, mcp_settings) = send_req(
        &forced_app,
        Method::POST,
        "/api/v1/mcp",
        Some(("authorization", &locked_jwt)),
        Some(json!({
            "jsonrpc": "2.0",
            "id": 99,
            "method": "tools/call",
            "params": { "name": "get_settings", "arguments": {} }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(mcp_settings["result"]["structuredContent"]["api_auth_required"], true);
    assert_eq!(
        mcp_settings["result"]["structuredContent"]["api_auth_forced_by_env"],
        true
    );
}

#[tokio::test]
async fn test_api_tokens_admin_disable_delete_and_expiry_rejection() {
    let tmp = TempDir::new().unwrap();
    let config = ServerConfig::for_temp_dir(tmp.path(), true).unwrap();
    let state = AppState::from_config(config).await.unwrap();
    let app = build_router(state.clone());

    let (st, setup) = send_req(
        &app,
        Method::POST,
        "/api/v1/auth/setup",
        None,
        Some(json!({ "username": "owner", "password": "AdminPassword123!" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let owner_jwt = format!("Bearer {}", setup["token"].as_str().unwrap());
    let owner_id = setup["user"]["id"].as_str().unwrap().to_string();

    // Create two extra admins: one will be disabled, one will be deleted
    let (st, admin_a) = send_req(
        &app,
        Method::POST,
        "/api/v1/users",
        Some(("authorization", &owner_jwt)),
        Some(json!({ "username": "admin_a", "display_name": "Admin A", "password": "AdminPassword123!", "role": "ADMIN" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let admin_a_id = admin_a["id"].as_str().unwrap().to_string();

    let (st, admin_b) = send_req(
        &app,
        Method::POST,
        "/api/v1/users",
        Some(("authorization", &owner_jwt)),
        Some(json!({ "username": "admin_b", "display_name": "Admin B", "password": "AdminPassword123!", "role": "ADMIN" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let admin_b_id = admin_b["id"].as_str().unwrap().to_string();

    let (_, login_a) = send_req(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "username": "admin_a", "password": "AdminPassword123!" })),
    )
    .await;
    let jwt_a = format!("Bearer {}", login_a["token"].as_str().unwrap());

    let (_, login_b) = send_req(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "username": "admin_b", "password": "AdminPassword123!" })),
    )
    .await;
    let jwt_b = format!("Bearer {}", login_b["token"].as_str().unwrap());

    let (st, tok_a_resp) = send_req(
        &app,
        Method::POST,
        "/api/v1/api-tokens",
        Some(("authorization", &jwt_a)),
        Some(json!({ "name": "Token A" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let tok_a = tok_a_resp["token"].as_str().unwrap().to_string();

    let (st, tok_b_resp) = send_req(
        &app,
        Method::POST,
        "/api/v1/api-tokens",
        Some(("authorization", &jwt_b)),
        Some(json!({ "name": "Token B" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let tok_b = tok_b_resp["token"].as_str().unwrap().to_string();

    // Both tokens work initially
    let (st, _) = send_req(&app, Method::GET, "/api/v1/settings", Some(("x-api-key", &tok_a)), None).await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = send_req(&app, Method::GET, "/api/v1/settings", Some(("x-api-key", &tok_b)), None).await;
    assert_eq!(st, StatusCode::OK);

    // Disabling admin_a revokes Token A immediately
    let (st, _) = send_req(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{}", admin_a_id),
        Some(("authorization", &owner_jwt)),
        Some(json!({ "active": false })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = send_req(&app, Method::GET, "/api/v1/settings", Some(("x-api-key", &tok_a)), None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // Deleting admin_b revokes/cascades Token B immediately
    let (st, _) = send_req(
        &app,
        Method::DELETE,
        &format!("/api/v1/users/{}", admin_b_id),
        Some(("authorization", &owner_jwt)),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = send_req(&app, Method::GET, "/api/v1/settings", Some(("x-api-key", &tok_b)), None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // Expired token is rejected with 401
    let expired_raw = "rcp_expired_test_token_00000000000000000000000000000000000000000000";
    let expired_record = ApiToken {
        id: "tok-expired-1".to_string(),
        user_id: owner_id,
        owner_username: Some("owner".to_string()),
        name: "Expired".to_string(),
        token_prefix: "rcp_expi••••".to_string(),
        token_hash: hash_api_token(expired_raw),
        created_at: (Utc::now() - Duration::days(2)).to_rfc3339(),
        last_used_at: None,
        expires_at: Some((Utc::now() - Duration::minutes(5)).to_rfc3339()),
        revoked_at: None,
    };
    state.api_token_repo.create(&expired_record).await.unwrap();
    let (st, _) = send_req(
        &app,
        Method::GET,
        "/api/v1/settings",
        Some(("x-api-key", expired_raw)),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn test_mcp_delete_game_cleans_artifacts_and_strict_validation() {
    let tmp = TempDir::new().unwrap();
    let config = ServerConfig::for_temp_dir(tmp.path(), true).unwrap();
    let state = AppState::from_config(config).await.unwrap();

    // Seed a game with local ROM, cover, artifact file + DB row, and builds dir
    let game_id = "mcp-cleanup-game";
    let rom_path = state.config.roms_dir.join(format!("{}.zip", game_id));
    std::fs::write(&rom_path, b"fake rom").unwrap();
    let cover_path = state.config.covers_dir().join(format!("{}.png", game_id));
    std::fs::write(&cover_path, b"fake cover").unwrap();
    let builds_dir = state.config.builds_dir.join(game_id);
    std::fs::create_dir_all(&builds_dir).unwrap();
    let artifact_path = builds_dir.join("game-win.zip");
    std::fs::write(&artifact_path, b"fake build zip").unwrap();

    let mut game = sample_game(game_id);
    game.status = GameStatus::Uncompiled;
    game.rom_path = Some(rom_path.to_string_lossy().to_string());
    game.cover_path = Some(cover_path.to_string_lossy().to_string());
    state.game_repo.upsert(&game).await.unwrap();

    let artifact = BuildArtifact {
        id: "art-mcp-1".to_string(),
        game_id: game_id.to_string(),
        target_os: TargetOs::Windows,
        gpu_vendor: None,
        version: "1.0.0".to_string(),
        commit_hash: "abcdef1".to_string(),
        file_name: "game-win.zip".to_string(),
        file_path: artifact_path.to_string_lossy().to_string(),
        size_bytes: 14,
        sha256: "0".repeat(64),
        is_current: true,
        encrypted: false,
        repo_name: None,
        repo_url: None,
        created_at: Utc::now().to_rfc3339(),
    };
    state.artifact_repo.insert_raw(&artifact).await.unwrap();

    let app = build_router(state.clone());
    let (_, setup) = send_req(
        &app,
        Method::POST,
        "/api/v1/auth/setup",
        None,
        Some(json!({ "username": "mcpadmin", "password": "AdminPassword123!" })),
    )
    .await;
    let admin_jwt = format!("Bearer {}", setup["token"].as_str().unwrap());

    // MCP recompile_game rejects invalid targets without enqueueing a build
    let (st, bad_targets_resp) = send_req(
        &app,
        Method::POST,
        "/api/v1/mcp",
        Some(("authorization", &admin_jwt)),
        Some(json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": {
                "name": "recompile_game",
                "arguments": { "id": game_id, "targets": ["steam-deck"] }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(bad_targets_resp["result"]["isError"], true);
    let stored = state.game_repo.find_by_id(game_id).await.unwrap().unwrap();
    assert_eq!(stored.status, GameStatus::Uncompiled);

    // MCP update_settings rejects invalid enum values
    let (st, bad_settings_resp) = send_req(
        &app,
        Method::POST,
        "/api/v1/mcp",
        Some(("authorization", &admin_jwt)),
        Some(json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": {
                "name": "update_settings",
                "arguments": { "check_frequency": "hourly" }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(bad_settings_resp["result"]["isError"], true);

    // MCP delete_game cleans up DB rows, artifacts, ROM, cover, and builds dir
    let (st, del_resp) = send_req(
        &app,
        Method::POST,
        "/api/v1/mcp",
        Some(("authorization", &admin_jwt)),
        Some(json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "tools/call",
            "params": {
                "name": "delete_game",
                "arguments": { "id": game_id }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(del_resp["result"]["isError"], false);
    assert!(state.game_repo.find_by_id(game_id).await.unwrap().is_none());
    assert!(state.artifact_repo.list_by_game(game_id).await.unwrap().is_empty());
    assert!(!artifact_path.exists());
    assert!(!rom_path.exists());
    assert!(!cover_path.exists());
    assert!(!builds_dir.exists());
}

#[tokio::test]
async fn test_mcp_update_settings_broadcasts_server_status() {
    let tmp = TempDir::new().unwrap();
    let cfg = ServerConfig::for_temp_dir(tmp.path(), true).unwrap();
    let state = AppState::from_config(cfg).await.unwrap();
    let mut sse_rx = state.sse_tx.subscribe();
    let app = build_router(state.clone());

    let admin_password = format!("Pw-{}!", uuid::Uuid::new_v4());
    let (st, setup) = send_req(
        &app,
        Method::POST,
        "/api/v1/auth/setup",
        None,
        Some(json!({ "username": "sseadmin", "password": admin_password })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let admin_jwt = format!("Bearer {}", setup["token"].as_str().unwrap());

    // Drain any events emitted before our MCP update calls.
    while sse_rx.try_recv().is_ok() {}

    let before = state.scheduler.server_status().await.unwrap();
    let target_cpus = if before.cpu_total > 1 {
        if before.cpu_assigned == before.cpu_total {
            before.cpu_total - 1
        } else {
            before.cpu_total
        }
    } else {
        1
    };

    // Updating cpu_assigned to a valid value on the same core count must emit ServerStatus over SSE.
    let (st, resp) = send_req(
        &app,
        Method::POST,
        "/api/v1/mcp",
        Some(("authorization", &admin_jwt)),
        Some(json!({
            "jsonrpc": "2.0",
            "id": 20,
            "method": "tools/call",
            "params": {
                "name": "update_settings",
                "arguments": { "cpu_assigned": target_cpus }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(resp["result"]["isError"], false);
    assert_eq!(resp["result"]["structuredContent"]["cpu_assigned"], target_cpus);

    match sse_rx
        .try_recv()
        .expect("MCP update_settings must broadcast ServerStatus when cpu_assigned changes")
    {
        SseEvent::ServerStatus(status) => {
            assert_eq!(status.cpu_assigned, target_cpus);
            assert_eq!(status.cpu_total, before.cpu_total);
        }
        other => panic!("expected ServerStatus SSE event, got {:?}", other),
    }

    // Updating another operational setting (concurrency) must also broadcast ServerStatus.
    let next_concurrency = if before.concurrency == 2 { 3 } else { 2 };
    let (st, resp) = send_req(
        &app,
        Method::POST,
        "/api/v1/mcp",
        Some(("authorization", &admin_jwt)),
        Some(json!({
            "jsonrpc": "2.0",
            "id": 21,
            "method": "tools/call",
            "params": {
                "name": "update_settings",
                "arguments": { "concurrency": next_concurrency }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(resp["result"]["isError"], false);
    assert_eq!(resp["result"]["structuredContent"]["concurrency"], next_concurrency);

    match sse_rx
        .try_recv()
        .expect("MCP update_settings must broadcast ServerStatus when concurrency changes")
    {
        SseEvent::ServerStatus(status) => {
            assert_eq!(status.concurrency, next_concurrency);
            assert_eq!(status.cpu_assigned, target_cpus);
        }
        other => panic!("expected ServerStatus SSE event, got {:?}", other),
    }

    // Rejected updates must NOT broadcast a ServerStatus event.
    let (st, bad_resp) = send_req(
        &app,
        Method::POST,
        "/api/v1/mcp",
        Some(("authorization", &admin_jwt)),
        Some(json!({
            "jsonrpc": "2.0",
            "id": 22,
            "method": "tools/call",
            "params": {
                "name": "update_settings",
                "arguments": { "concurrency": 99 }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(bad_resp["result"]["isError"], true);
    assert!(
        sse_rx.try_recv().is_err(),
        "invalid MCP update_settings must not emit ServerStatus SSE events"
    );
}

async fn call_mcp_tool(
    app: &Router,
    auth_header: (&str, &str),
    id: u64,
    name: &str,
    arguments: Value,
) -> Value {
    let (st, resp) = send_req(
        app,
        Method::POST,
        "/api/v1/mcp",
        Some(auth_header),
        Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": { "name": name, "arguments": arguments }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "tool {name} HTTP status");
    assert_eq!(
        resp["result"]["isError"], false,
        "tool {name} returned error: {resp}"
    );
    let structured = resp["result"]["structuredContent"].clone();
    assert!(
        structured.is_object(),
        "tool {name} structuredContent must be a JSON object, got: {structured}"
    );
    let text = resp["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("tool {name} missing content[0].text"));
    let parsed: Value = serde_json::from_str(text)
        .unwrap_or_else(|e| panic!("tool {name} content[0].text is not valid JSON: {e}"));
    assert_eq!(
        structured, parsed,
        "tool {name} structuredContent must match parsed content[0].text"
    );
    structured
}

#[tokio::test]
async fn test_mcp_all_tools_return_object_structured_content() {
    let tmp = TempDir::new().unwrap();
    let config = Arc::new(ServerConfig::for_temp_dir(tmp.path(), false).unwrap());
    let pool = init_database(&config.db_path()).await.unwrap();
    let drive = Arc::new(FakeCloudStorageProvider::new());
    drive.seed_file("cloud-rom-1", "mario.zip", "roms", b"fake-rom-1".to_vec());
    drive.seed_file("cloud-rom-2", "metroid.zip", "roms", b"fake-rom-2".to_vec());

    let state = AppState::from_parts_with_cloud(
        config,
        Arc::new(UserRepositoryImpl::new(pool.clone())),
        Arc::new(GameRepositoryImpl::new(pool.clone())),
        Arc::new(ArtifactRepositoryImpl::new(pool.clone())),
        Arc::new(SettingsRepositoryImpl::new(pool.clone())),
        Arc::new(ConsoleRegistry::new_default()),
        Arc::new(CloudStorageRegistry::with_providers(vec![
            Arc::clone(&drive) as Arc<dyn CloudStorageProvider>
        ])),
        Arc::new(FakeAiProvider::found()),
        Arc::new(FakeBuildRunner::succeeding()),
    );

    let settings = AppSettings {
        opencode_connected: true,
        opencode_token_raw: Some("fake-opencode-key".to_string()),
        cloud: CloudConfig {
            storage_backend: StorageBackendMode::Cloud,
            connected: true,
            account_email: Some("admin@example.com".to_string()),
            client_id: Some("fake-client-id".to_string()),
            client_secret_raw: Some("fake-secret".to_string()),
            refresh_token_raw: Some("fake-refresh".to_string()),
            zip_password_raw: Some("SampleZip99!".to_string()),
            ..Default::default()
        },
        ..Default::default()
    };
    state.settings_repo.save_settings(&settings).await.unwrap();

    let cover_path = state.config.covers_dir().join("cloud-game-1.png");
    std::fs::write(&cover_path, b"fake cover").unwrap();
    let mut game1 = sample_game("cloud-game-1");
    game1.rom_path = Some("cloud://google_drive/cloud-rom-1".to_string());
    game1.cover_path = Some(cover_path.to_string_lossy().to_string());
    game1.status = GameStatus::Uncompiled;
    game1.logs = vec![JobLog::now("info", "initialized")];
    state.game_repo.upsert(&game1).await.unwrap();

    let mut game2 = sample_game("cloud-game-2");
    game2.rom_path = Some("cloud://google_drive/cloud-rom-2".to_string());
    game2.status = GameStatus::Uncompiled;
    state.game_repo.upsert(&game2).await.unwrap();

    let app = build_router(state.clone());
    let (_, setup) = send_req(
        &app,
        Method::POST,
        "/api/v1/auth/setup",
        None,
        Some(json!({ "username": "mcpowner", "password": "AdminPassword123!" })),
    )
    .await;
    let admin_jwt = format!("Bearer {}", setup["token"].as_str().unwrap());
    let auth = ("authorization", admin_jwt.as_str());

    // Ensure every registered tool is accounted for here.
    let (st, tools_resp) = send_req(
        &app,
        Method::POST,
        "/api/v1/mcp",
        Some(auth),
        Some(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let mut registered: Vec<String> = tools_resp["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect();
    registered.sort();

    // `fetch_online_cover` calls external cover APIs (Nintendo EU / Wikipedia),
    // so it is excluded from offline execution; it returns a `Game` object via
    // `tool_ok`, whose non-object guard is covered by unit tests in `mcp_handler`.
    let mut expected = vec![
        "delete_game",
        "fetch_online_cover",
        "get_game",
        "get_game_logs",
        "get_opencode_usage",
        "get_server_status",
        "get_settings",
        "list_cloud_files",
        "list_consoles",
        "list_games",
        "list_opencode_models",
        "recompile_game",
        "search_game_projects",
        "update_game",
        "update_settings",
    ]
    .into_iter()
    .map(String::from)
    .collect::<Vec<_>>();
    expected.sort();
    assert_eq!(
        registered, expected,
        "update this test when MCP tools are added or removed"
    );

    let status = call_mcp_tool(&app, auth, 10, "get_server_status", json!({})).await;
    assert!(status["cpu_total"].as_u64().unwrap() >= 1);

    let consoles = call_mcp_tool(&app, auth, 11, "list_consoles", json!({})).await;
    assert!(!consoles["consoles"].as_array().unwrap().is_empty());

    let games = call_mcp_tool(&app, auth, 12, "list_games", json!({})).await;
    let game_ids: Vec<&str> = games["games"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["id"].as_str().unwrap())
        .collect();
    assert!(game_ids.contains(&"cloud-game-1"));

    let empty_games = call_mcp_tool(
        &app,
        auth,
        13,
        "list_games",
        json!({ "q": "no-such-game-xyz" }),
    )
    .await;
    assert_eq!(empty_games["games"].as_array().unwrap().len(), 0);

    let game = call_mcp_tool(
        &app,
        auth,
        14,
        "get_game",
        json!({ "id": "cloud-game-1" }),
    )
    .await;
    assert_eq!(game["id"], "cloud-game-1");

    let logs = call_mcp_tool(
        &app,
        auth,
        15,
        "get_game_logs",
        json!({ "id": "cloud-game-1", "limit": 10 }),
    )
    .await;
    assert_eq!(logs["game_id"], "cloud-game-1");
    assert_eq!(logs["total_lines"], 1);

    let got_settings = call_mcp_tool(&app, auth, 16, "get_settings", json!({})).await;
    assert_eq!(got_settings["cloud"]["storage_backend"], "cloud");

    let models = call_mcp_tool(&app, auth, 17, "list_opencode_models", json!({})).await;
    assert!(!models["models"].as_array().unwrap().is_empty());

    let usage = call_mcp_tool(&app, auth, 18, "get_opencode_usage", json!({})).await;
    assert_eq!(usage["quota_available"], true);

    let files = call_mcp_tool(&app, auth, 19, "list_cloud_files", json!({})).await;
    assert_eq!(files["files"].as_array().unwrap().len(), 2);

    let empty_files = call_mcp_tool(
        &app,
        auth,
        20,
        "list_cloud_files",
        json!({ "q": "no-such-file-xyz" }),
    )
    .await;
    assert_eq!(empty_files["files"].as_array().unwrap().len(), 0);

    let updated_settings = call_mcp_tool(
        &app,
        auth,
        21,
        "update_settings",
        json!({ "auto_recompile": true }),
    )
    .await;
    assert_eq!(updated_settings["auto_recompile"], true);

    let updated_game = call_mcp_tool(
        &app,
        auth,
        22,
        "update_game",
        json!({ "id": "cloud-game-1", "title": "Renamed Cloud Game" }),
    )
    .await;
    assert_eq!(updated_game["title"], "Renamed Cloud Game");

    let searched = call_mcp_tool(
        &app,
        auth,
        23,
        "search_game_projects",
        json!({ "id": "cloud-game-2" }),
    )
    .await;
    assert_eq!(searched["id"], "cloud-game-2");

    let mut settled = false;
    for _ in 0..200 {
        let g = state.game_repo.find_by_id("cloud-game-2").await.unwrap().unwrap();
        if g.status != GameStatus::Searching {
            settled = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(settled, "cloud-game-2 discovery should finish");

    let queued = call_mcp_tool(
        &app,
        auth,
        24,
        "recompile_game",
        json!({ "id": "cloud-game-2" }),
    )
    .await;
    assert_eq!(queued["id"], "cloud-game-2");
    assert_eq!(queued["status"], "queued");

    let deleted = call_mcp_tool(
        &app,
        auth,
        25,
        "delete_game",
        json!({ "id": "cloud-game-1" }),
    )
    .await;
    assert_eq!(deleted["deleted"], true);
    assert_eq!(deleted["id"], "cloud-game-1");
}

#[tokio::test]
async fn test_mcp_rejects_unknown_args_invalid_filters_types_and_model_formats() {
    let tmp = TempDir::new().unwrap();
    let cfg = ServerConfig::for_temp_dir(tmp.path(), true).unwrap();
    let state = AppState::from_config(cfg).await.unwrap();
    let mut sse_rx = state.sse_tx.subscribe();

    let mut game = sample_game("g-mcp-valid");
    game.status = GameStatus::Uncompiled;
    game.logs = vec![JobLog::now("info", "line 1")];
    game.candidates = vec![ProjectCandidate {
        platform_verdicts: Vec::new(),
        repo: GameRepoInfo {
            name: "game-recomp".to_string(),
            url: "https://github.com/example/game-recomp".to_string(),
            commit_hash: "abc1234".to_string(),
            version: "v1.0.0".to_string(),
            last_check_at: None,
            next_check_at: None,
        },
        strategy: None,
        feasible: true,
        feasibility_reason: None,
        feasibility_source: None,
        releases_url: None,
        discarded_reason: None,
    }];
    state.game_repo.upsert(&game).await.unwrap();

    let app = build_router(state.clone());
    let (st, setup) = send_req(
        &app,
        Method::POST,
        "/api/v1/auth/setup",
        None,
        Some(json!({ "username": "strictadmin", "password": "AdminPassword123!" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let admin_jwt = format!("Bearer {}", setup["token"].as_str().unwrap());
    let auth = ("authorization", admin_jwt.as_str());

    // Schema contract checks across all 15 tools
    let (st, tools_resp) = send_req(
        &app,
        Method::POST,
        "/api/v1/mcp",
        Some(auth),
        Some(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let tools = tools_resp["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 15);
    for tool in tools {
        let name = tool["name"].as_str().unwrap();
        assert_eq!(
            tool["inputSchema"]["additionalProperties"], false,
            "tool {name} must set additionalProperties=false"
        );
    }
    let update_game_tool = tools.iter().find(|t| t["name"] == "update_game").unwrap();
    assert!(
        update_game_tool["inputSchema"]["properties"]
            .get("selected_candidate_url")
            .is_some(),
        "update_game must declare selected_candidate_url"
    );
    let update_settings_tool = tools.iter().find(|t| t["name"] == "update_settings").unwrap();
    assert_eq!(
        update_settings_tool["inputSchema"]["properties"]["check_frequency"]["enum"],
        json!(["daily", "3days", "weekly", "biweekly", "manual"])
    );

    // Drain any setup SSE events before verifying rejected update_settings emits none
    while sse_rx.try_recv().is_ok() {}
    let before_settings = state.settings_repo.get_settings().await.unwrap();

    // Helper for expecting isError: true
    let cases = vec![
        ("list_games", json!({ "console": "unknown" })),
        ("list_games", json!({ "console": 123 })),
        ("list_games", json!({ "status": "unknown" })),
        ("list_games", json!({ "status": 123 })),
        ("list_games", json!({ "extra": 1 })),
        ("get_server_status", json!({ "extra": 1 })),
        ("get_server_status", json!("bad")),
        ("get_game_logs", json!({ "id": "g-mcp-valid", "limit": "bad" })),
        ("recompile_game", json!({ "id": "g-mcp-valid", "force": "yes" })),
        ("update_settings", json!({ "unknown_field": 123 })),
        ("update_settings", json!({ "cpu_assigned": "bad" })),
        ("update_settings", json!({ "opencode_model": "no-slash" })),
        ("update_settings", json!({ "opencode_model": "/foo" })),
        ("update_settings", json!({ "opencode_model": "foo/" })),
    ];
    for (idx, (tool, arguments)) in cases.into_iter().enumerate() {
        let (st, resp) = send_req(
            &app,
            Method::POST,
            "/api/v1/mcp",
            Some(auth),
            Some(json!({
                "jsonrpc": "2.0",
                "id": 100 + idx,
                "method": "tools/call",
                "params": { "name": tool, "arguments": arguments }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{tool}");
        assert_eq!(
            resp["result"]["isError"], true,
            "expected isError=true for {tool} with {arguments}, got {resp}"
        );
    }

    // Rejected calls must not change settings, emit SSE events, or enqueue the game
    let after_settings = state.settings_repo.get_settings().await.unwrap();
    assert_eq!(after_settings.cpu_assigned, before_settings.cpu_assigned);
    assert_eq!(after_settings.opencode_model, before_settings.opencode_model);
    assert!(sse_rx.try_recv().is_err(), "rejected MCP calls must not emit SSE events");
    let stored = state.game_repo.find_by_id("g-mcp-valid").await.unwrap().unwrap();
    assert_eq!(stored.status, GameStatus::Uncompiled);

    // Valid calls continue to succeed
    call_mcp_tool(&app, auth, 200, "get_server_status", Value::Null).await;
    call_mcp_tool(&app, auth, 201, "list_games", json!({ "console": "switch", "status": "working" })).await;
    call_mcp_tool(&app, auth, 202, "list_games", json!({ "status": "all" })).await;
    call_mcp_tool(&app, auth, 203, "list_games", json!({ "status": "ALL" })).await;
    call_mcp_tool(&app, auth, 204, "list_games", json!({ "status": "in_progress" })).await;
    call_mcp_tool(&app, auth, 205, "list_games", json!({ "status": "error" })).await;
    call_mcp_tool(&app, auth, 206, "list_games", json!({ "status": "update" })).await;
    call_mcp_tool(&app, auth, 207, "list_games", json!({ "console": null, "status": null })).await;
    let updated_model = call_mcp_tool(
        &app,
        auth,
        208,
        "update_settings",
        json!({ "opencode_model": "openrouter/anthropic/claude-sonnet-4.5" }),
    )
    .await;
    assert_eq!(updated_model["opencode_model"], "openrouter/anthropic/claude-sonnet-4.5");

    let selected = call_mcp_tool(
        &app,
        auth,
        209,
        "update_game",
        json!({
            "id": "g-mcp-valid",
            "selected_candidate_url": "https://github.com/example/game-recomp"
        }),
    )
    .await;
    assert_eq!(selected["repo"]["url"], "https://github.com/example/game-recomp");
}
