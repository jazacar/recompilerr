//! Admin-bound API tokens, optional unauthenticated admin fallback, and built-in MCP server tests.

#[allow(dead_code)]
mod fakes;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use recompilerr_server::api::router::build_router;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::di::app_state::AppState;
use serde_json::{json, Value};
use tempfile::TempDir;
use tower::ServiceExt;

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

    // Subsequent GET only returns masked prefix, never raw secret
    let (st, list) = send_req(&app, Method::GET, "/api/v1/api-tokens", Some(("authorization", &admin1_jwt)), None).await;
    assert_eq!(st, StatusCode::OK);
    let list_str = list.to_string();
    assert!(!list_str.contains(&raw_token));
    assert_eq!(list.as_array().unwrap().len(), 1);

    // Accepted via Authorization: Bearer, X-API-Key, and ?token=
    let bearer_api_tok = format!("Bearer {}", raw_token);
    let (st, _) = send_req(&app, Method::GET, "/api/v1/settings", Some(("authorization", &bearer_api_tok)), None).await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = send_req(&app, Method::GET, "/api/v1/settings", Some(("x-api-key", &raw_token)), None).await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = send_req(&app, Method::GET, &format!("/api/v1/settings?token={}", raw_token), None, None).await;
    assert_eq!(st, StatusCode::OK);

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
    assert_eq!(call_resp["result"]["structuredContent"][0]["id"], "zelda-mcp");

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

    // OpenAPI includes the new endpoints and schemas
    let (st, openapi) = send_req(&app, Method::GET, "/api/v1/openapi.json", None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(openapi["paths"]["/api/v1/api-tokens"]["post"].is_object());
    assert!(openapi["paths"]["/api/v1/mcp"]["post"].is_object());
    assert!(openapi["components"]["schemas"]["ApiToken"].is_object());

    // Verify RECOMPILERR_FORCE_AUTH=true refuses disabling api_auth_required (409)
    let tmp_forced = TempDir::new().unwrap();
    let mut cfg_forced = ServerConfig::for_temp_dir(tmp_forced.path(), true).unwrap();
    cfg_forced.force_auth = true;
    let forced_app = build_router(AppState::from_config(cfg_forced).await.unwrap());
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
}
