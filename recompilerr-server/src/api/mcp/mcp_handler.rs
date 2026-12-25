use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::api::auth_middleware::AdminUser;
use crate::api::error::ApiError;
use crate::config::APP_VERSION;
use crate::data::model::console_id::ConsoleId;
use crate::data::model::game::Game;
use crate::data::model::sse_event::SseEvent;
use crate::data::model::target_os::TargetOs;
use crate::di::app_state::AppState;
use crate::engine::cloud::cloud_storage_registry::CloudStorageRegistry;
use crate::engine::storage::cloud_folder::CloudFolder;
use crate::util::app_logger;

const MCP_PROTOCOL_VERSION: &str = "2025-03-26";

#[derive(Debug, Deserialize)]
pub struct JsonRpcRequest {
    #[allow(dead_code)]
    jsonrpc: Option<String>,
    #[serde(default)]
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Value,
}

fn rpc_ok(id: Value, result: Value) -> Response {
    (
        StatusCode::OK,
        Json(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": result,
        })),
    )
        .into_response()
}

fn rpc_err(id: Value, code: i64, message: impl Into<String>) -> Response {
    (
        StatusCode::OK,
        Json(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {
                "code": code,
                "message": message.into(),
            }
        })),
    )
        .into_response()
}

fn tool_ok(payload: Value) -> Value {
    let text = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| payload.to_string());
    json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": payload,
        "isError": false
    })
}

fn tool_err(message: impl Into<String>) -> Value {
    json!({
        "content": [{ "type": "text", "text": message.into() }],
        "isError": true
    })
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "get_server_status",
            "description": "Get Recompilerr server runtime status, CPU/queue state, and storage stats.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            "annotations": { "readOnlyHint": true, "idempotentHint": true }
        },
        {
            "name": "list_consoles",
            "description": "List configured console adapters, auxiliary key status, and game counts.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            "annotations": { "readOnlyHint": true, "idempotentHint": true }
        },
        {
            "name": "list_games",
            "description": "List games in the active storage library with optional console, status, and search filters.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "console": { "type": "string", "description": "Console ID filter (e.g. switch)" },
                    "status": { "type": "string", "description": "Status filter (e.g. ready, uncompiled, failed, working)" },
                    "q": { "type": "string", "description": "Search query matching title or TitleID" },
                    "sort": { "type": "string", "description": "Sort order (updated, alpha, status)" }
                }
            },
            "annotations": { "readOnlyHint": true, "idempotentHint": true }
        },
        {
            "name": "get_game",
            "description": "Inspect full metadata, upstream repo, strategy, builds, and diagnosis for a game.",
            "inputSchema": {
                "type": "object",
                "required": ["id"],
                "properties": { "id": { "type": "string" } }
            },
            "annotations": { "readOnlyHint": true, "idempotentHint": true }
        },
        {
            "name": "get_game_logs",
            "description": "Get recent bounded build and discovery log lines for a game.",
            "inputSchema": {
                "type": "object",
                "required": ["id"],
                "properties": {
                    "id": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 500 }
                }
            },
            "annotations": { "readOnlyHint": true, "idempotentHint": true }
        },
        {
            "name": "get_settings",
            "description": "Read operational server settings (all tokens and secrets are masked).",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            "annotations": { "readOnlyHint": true, "idempotentHint": true }
        },
        {
            "name": "list_opencode_models",
            "description": "List available OpenCode AI models.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            "annotations": { "readOnlyHint": true, "idempotentHint": true }
        },
        {
            "name": "get_opencode_usage",
            "description": "Fetch OpenCode quota windows and local usage stats.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            "annotations": { "readOnlyHint": true, "idempotentHint": true }
        },
        {
            "name": "list_cloud_files",
            "description": "Browse remote files in the connected cloud storage ROMs folder.",
            "inputSchema": {
                "type": "object",
                "properties": { "q": { "type": "string", "description": "Optional filename search filter" } }
            },
            "annotations": { "readOnlyHint": true, "idempotentHint": true }
        },
        {
            "name": "search_game_projects",
            "description": "Trigger OpenCode upstream project discovery for a game.",
            "inputSchema": {
                "type": "object",
                "required": ["id"],
                "properties": { "id": { "type": "string" } }
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": false }
        },
        {
            "name": "recompile_game",
            "description": "Enqueue a recompilation job for a game, optionally overriding quiet hours or target platforms.",
            "inputSchema": {
                "type": "object",
                "required": ["id"],
                "properties": {
                    "id": { "type": "string" },
                    "force": { "type": "boolean" },
                    "targets": { "type": "array", "items": { "type": "string", "enum": ["windows", "linux", "steamdeck", "macos"] } }
                }
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": false }
        },
        {
            "name": "update_game",
            "description": "Update a game's display title or clear its cover.",
            "inputSchema": {
                "type": "object",
                "required": ["id"],
                "properties": {
                    "id": { "type": "string" },
                    "title": { "type": "string" },
                    "clear_cover": { "type": "boolean" }
                }
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true }
        },
        {
            "name": "fetch_online_cover",
            "description": "Search and download official cover art for a game.",
            "inputSchema": {
                "type": "object",
                "required": ["id"],
                "properties": { "id": { "type": "string" } }
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": false }
        },
        {
            "name": "delete_game",
            "description": "Permanently delete a game and its artifacts from the library.",
            "inputSchema": {
                "type": "object",
                "required": ["id"],
                "properties": { "id": { "type": "string" } }
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": true }
        },
        {
            "name": "update_settings",
            "description": "Update operational settings (cpu_assigned, concurrency, check_frequency, auto_recompile, retention, quiet_enabled, opencode_model).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "cpu_assigned": { "type": "integer", "minimum": 1 },
                    "concurrency": { "type": "integer", "minimum": 1, "maximum": 4 },
                    "check_frequency": { "type": "string", "enum": ["daily", "weekly", "manual"] },
                    "auto_recompile": { "type": "boolean" },
                    "retention": { "type": "string", "enum": ["last1", "last2", "last3", "all"] },
                    "quiet_enabled": { "type": "boolean" },
                    "opencode_model": { "type": "string" }
                }
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true }
        }
    ])
}

fn resource_definitions() -> Value {
    json!([
        {
            "uri": "recompilerr://status",
            "name": "Server Status",
            "description": "Current Recompilerr runtime, CPU, queue, and storage status.",
            "mimeType": "application/json"
        },
        {
            "uri": "recompilerr://consoles",
            "name": "Consoles",
            "description": "Configured console adapters and auxiliary key status.",
            "mimeType": "application/json"
        },
        {
            "uri": "recompilerr://games",
            "name": "Game Library",
            "description": "All games in the active storage mode.",
            "mimeType": "application/json"
        }
    ])
}

#[utoipa::path(
    post,
    path = "/api/v1/mcp",
    tag = "MCP",
    request_body = Value,
    responses((status = 200, description = "MCP JSON-RPC 2.0 response", body = Value))
)]
pub async fn mcp_post(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Json(req): Json<JsonRpcRequest>,
) -> Result<Response, ApiError> {
    app_logger::debug(
        "mcp_handler::mcp_post",
        &format!("admin={} method={}", admin.username, req.method),
    );

    // JSON-RPC notifications (no id) return 202 Accepted with no body per Streamable HTTP spec.
    let Some(id) = req.id else {
        return Ok(StatusCode::ACCEPTED.into_response());
    };

    match req.method.as_str() {
        "initialize" => Ok(rpc_ok(
            id,
            json!({
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "capabilities": {
                    "tools": { "listChanged": false },
                    "resources": { "subscribe": false, "listChanged": false }
                },
                "serverInfo": {
                    "name": "recompilerr",
                    "version": APP_VERSION
                }
            }),
        )),
        "ping" => Ok(rpc_ok(id, json!({}))),
        "tools/list" => Ok(rpc_ok(id, json!({ "tools": tool_definitions() }))),
        "resources/list" => Ok(rpc_ok(id, json!({ "resources": resource_definitions() }))),
        "resources/read" => {
            let uri = req
                .params
                .get("uri")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            match read_resource(&state, uri).await {
                Ok(payload) => Ok(rpc_ok(
                    id,
                    json!({
                        "contents": [{
                            "uri": uri,
                            "mimeType": "application/json",
                            "text": serde_json::to_string_pretty(&payload).unwrap_or_else(|_| payload.to_string())
                        }]
                    }),
                )),
                Err(msg) => Ok(rpc_err(id, -32002, msg)),
            }
        }
        "tools/call" => {
            let tool_name = req
                .params
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let args = req
                .params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let result = execute_tool(&state, tool_name, &args).await;
            Ok(rpc_ok(id, result))
        }
        other => Ok(rpc_err(id, -32601, format!("Method not found: {}", other))),
    }
}

pub async fn mcp_delete(AdminUser(_admin): AdminUser) -> StatusCode {
    StatusCode::NO_CONTENT
}

pub async fn mcp_get(AdminUser(_admin): AdminUser) -> StatusCode {
    StatusCode::METHOD_NOT_ALLOWED
}

async fn read_resource(state: &AppState, uri: &str) -> Result<Value, String> {
    if uri == "recompilerr://status" {
        let status = state
            .scheduler
            .server_status()
            .await
            .map_err(|e| e.to_string())?;
        return serde_json::to_value(status).map_err(|e| e.to_string());
    }
    if uri == "recompilerr://consoles" {
        let consoles = state
            .console_registry
            .list_console_infos(&state.active_games, state.settings_repo.as_ref())
            .await
            .map_err(|e| e.to_string())?;
        return serde_json::to_value(consoles).map_err(|e| e.to_string());
    }
    if uri == "recompilerr://games" {
        let games = state
            .active_games
            .list(None, None, None, None)
            .await
            .map_err(|e| e.to_string())?;
        return serde_json::to_value(games).map_err(|e| e.to_string());
    }
    if let Some(game_id) = uri.strip_prefix("recompilerr://games/") {
        let game = state
            .active_games
            .require(game_id)
            .await
            .map_err(|e| e.to_string())?;
        return serde_json::to_value(game).map_err(|e| e.to_string());
    }
    Err(format!("Unknown resource URI: {}", uri))
}

async fn execute_tool(state: &AppState, name: &str, args: &Value) -> Value {
    match name {
        "get_server_status" => match state.scheduler.server_status().await {
            Ok(status) => tool_ok(serde_json::to_value(status).unwrap_or_default()),
            Err(e) => tool_err(e.to_string()),
        },
        "list_consoles" => match state
            .console_registry
            .list_console_infos(&state.active_games, state.settings_repo.as_ref())
            .await
        {
            Ok(consoles) => tool_ok(serde_json::to_value(consoles).unwrap_or_default()),
            Err(e) => tool_err(e.to_string()),
        },
        "list_games" => {
            let console = args
                .get("console")
                .and_then(|v| v.as_str())
                .and_then(ConsoleId::from_storage_value);
            let status = args.get("status").and_then(|v| v.as_str());
            let q = args.get("q").and_then(|v| v.as_str());
            let sort = args.get("sort").and_then(|v| v.as_str());
            match state.active_games.list(console, status, q, sort).await {
                Ok(games) => tool_ok(serde_json::to_value(games).unwrap_or_default()),
                Err(e) => tool_err(e.to_string()),
            }
        }
        "get_game" => {
            let Some(id) = args.get("id").and_then(|v| v.as_str()) else {
                return tool_err("Missing required argument: id");
            };
            match state.active_games.require(id).await {
                Ok(game) => tool_ok(serde_json::to_value(game).unwrap_or_default()),
                Err(e) => tool_err(e.to_string()),
            }
        }
        "get_game_logs" => {
            let Some(id) = args.get("id").and_then(|v| v.as_str()) else {
                return tool_err("Missing required argument: id");
            };
            let limit = args
                .get("limit")
                .and_then(|v| v.as_u64())
                .map(|n| n.clamp(1, 500) as usize)
                .unwrap_or(100);
            match state.active_games.require(id).await {
                Ok(game) => {
                    let start = game.logs.len().saturating_sub(limit);
                    tool_ok(json!({
                        "game_id": game.id,
                        "total_lines": game.logs.len(),
                        "logs": &game.logs[start..]
                    }))
                }
                Err(e) => tool_err(e.to_string()),
            }
        }
        "get_settings" => match state.settings_repo.get_settings().await {
            Ok(mut settings) => {
                if settings.opencode_model.trim().is_empty() {
                    settings.opencode_model = state.config.opencode_model.clone();
                }
                settings.api_auth_forced_by_env = state.config.force_auth;
                tool_ok(serde_json::to_value(settings).unwrap_or_default())
            }
            Err(e) => tool_err(e.to_string()),
        },
        "list_opencode_models" => {
            let settings = state.settings_repo.get_settings().await.unwrap_or_default();
            let (models, source) = state
                .ai_provider
                .list_models(settings.opencode_token_raw.as_deref())
                .await;
            tool_ok(json!({
                "models": models,
                "source": source,
                "active_model": settings.opencode_model
            }))
        }
        "get_opencode_usage" => {
            let settings = state.settings_repo.get_settings().await.unwrap_or_default();
            let usage = state
                .ai_provider
                .get_usage(settings.opencode_token_raw.as_deref())
                .await;
            tool_ok(serde_json::to_value(usage).unwrap_or_default())
        }
        "list_cloud_files" => {
            let settings = match state.settings_repo.get_settings().await {
                Ok(s) => s,
                Err(e) => return tool_err(e.to_string()),
            };
            let Some(provider) = state.cloud_registry.get(settings.cloud.active_provider) else {
                return tool_err("Cloud provider is not available");
            };
            let creds = match CloudStorageRegistry::credentials_from_config(&settings.cloud) {
                Ok(c) => c,
                Err(e) => return tool_err(e.message),
            };
            let folder_id = match CloudFolder::Roms
                .ensure(
                    provider.as_ref(),
                    &creds,
                    &settings.cloud,
                    state.settings_repo.as_ref(),
                )
                .await
            {
                Ok(fid) => fid,
                Err(e) => return tool_err(e),
            };
            let query = args.get("q").and_then(|v| v.as_str());
            match provider.list_files(&creds, Some(&folder_id), query).await {
                Ok(files) => tool_ok(serde_json::to_value(files).unwrap_or_default()),
                Err(e) => tool_err(e),
            }
        }
        "search_game_projects" => {
            let Some(id) = args.get("id").and_then(|v| v.as_str()) else {
                return tool_err("Missing required argument: id");
            };
            match state.scheduler.trigger_discovery(id.to_string(), false).await {
                Ok(game) => tool_ok(serde_json::to_value(game).unwrap_or_default()),
                Err(e) => tool_err(e.message),
            }
        }
        "recompile_game" => {
            let Some(id) = args.get("id").and_then(|v| v.as_str()) else {
                return tool_err("Missing required argument: id");
            };
            let force = args.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
            let targets: Option<Vec<TargetOs>> = args
                .get("targets")
                .and_then(|v| serde_json::from_value(v.clone()).ok());
            let res = match targets {
                Some(t) if !t.is_empty() => {
                    state.scheduler.enqueue_targets(id.to_string(), force, t).await
                }
                _ => state.scheduler.enqueue_recompile(id.to_string(), force).await,
            };
            match res {
                Ok(game) => tool_ok(serde_json::to_value(game).unwrap_or_default()),
                Err(e) => tool_err(e.message),
            }
        }
        "update_game" => {
            let Some(id) = args.get("id").and_then(|v| v.as_str()) else {
                return tool_err("Missing required argument: id");
            };
            let title = args.get("title").and_then(|v| v.as_str()).map(str::trim);
            if title == Some("") {
                return tool_err("title cannot be empty");
            }
            let clear_cover = args.get("clear_cover").and_then(|v| v.as_bool()) == Some(true);
            let _entry = state.storage_gate.enter().await;
            if let Err(e) = state.active_games.require(id).await {
                return tool_err(e.to_string());
            }
            match state
                .game_repo
                .update(id, &mut |game| {
                    if let Some(t) = title {
                        game.title = t.to_string();
                        game.initials = Game::compute_initials(t);
                    }
                    if clear_cover {
                        game.cover_path = None;
                    }
                    true
                })
                .await
            {
                Ok(Some(updated)) => {
                    let _ = state
                        .sse_tx
                        .send(SseEvent::GameUpdated(Box::new(updated.clone())));
                    tool_ok(serde_json::to_value(updated).unwrap_or_default())
                }
                Ok(None) => tool_err(format!("game '{}' not found", id)),
                Err(e) => tool_err(e.to_string()),
            }
        }
        "fetch_online_cover" => {
            let Some(id) = args.get("id").and_then(|v| v.as_str()) else {
                return tool_err("Missing required argument: id");
            };
            match state.cover_fetcher.fetch_and_save_cover(id, true).await {
                Ok(Some(game)) => tool_ok(serde_json::to_value(game).unwrap_or_default()),
                Ok(None) => tool_err("No cover art found online"),
                Err(e) => tool_err(e.message),
            }
        }
        "delete_game" => {
            let Some(id) = args.get("id").and_then(|v| v.as_str()) else {
                return tool_err("Missing required argument: id");
            };
            let _entry = state.storage_gate.enter().await;
            if let Err(e) = state.active_games.require(id).await {
                return tool_err(e.to_string());
            }
            match state.game_repo.delete(id).await {
                Ok(Some(deleted_game)) => {
                    let _ = state.sse_tx.send(SseEvent::GameDeleted(Box::new(deleted_game)));
                    tool_ok(json!({ "deleted": true, "id": id }))
                }
                Ok(None) => tool_err(format!("game '{}' not found", id)),
                Err(e) => tool_err(e.to_string()),
            }
        }
        "update_settings" => {
            let cpu_total = std::thread::available_parallelism()
                .map(|n| n.get() as u32)
                .unwrap_or(4);
            let res = state
                .settings_repo
                .update_settings(&mut |settings| {
                    if let Some(cpus) = args.get("cpu_assigned").and_then(|v| v.as_u64()) {
                        settings.cpu_assigned = (cpus as u32).clamp(1, cpu_total);
                    }
                    if let Some(conc) = args.get("concurrency").and_then(|v| v.as_u64()) {
                        settings.concurrency = (conc as u32).clamp(1, 4);
                    }
                    if let Some(freq) = args.get("check_frequency").and_then(|v| v.as_str()) {
                        if matches!(freq, "daily" | "weekly" | "manual") {
                            settings.check_frequency = freq.to_string();
                        }
                    }
                    if let Some(auto) = args.get("auto_recompile").and_then(|v| v.as_bool()) {
                        settings.auto_recompile = auto;
                    }
                    if let Some(ret) = args.get("retention").and_then(|v| v.as_str()) {
                        if matches!(ret, "last1" | "last2" | "last3" | "all") {
                            settings.retention = ret.to_string();
                        }
                    }
                    if let Some(quiet) = args.get("quiet_enabled").and_then(|v| v.as_bool()) {
                        settings.quiet_enabled = quiet;
                    }
                    if let Some(model) = args.get("opencode_model").and_then(|v| v.as_str()) {
                        let trimmed = model.trim();
                        if !trimmed.is_empty() && !trimmed.chars().any(char::is_whitespace) {
                            settings.opencode_model = trimmed.to_string();
                        }
                    }
                    true
                })
                .await;
            match res {
                Ok(saved) => tool_ok(serde_json::to_value(saved).unwrap_or_default()),
                Err(e) => tool_err(e.to_string()),
            }
        }
        unknown => tool_err(format!("Unknown tool: {}", unknown)),
    }
}
