use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::api::auth_middleware::AdminUser;
use crate::api::error::ApiError;
use crate::api::handlers::games_handler;
use crate::api::handlers::settings_handler;
use crate::config::APP_VERSION;
use crate::data::model::ai_provider_id::AiProviderId;
use crate::data::model::build_cache_mode::BuildCacheMode;
use crate::data::model::check_frequency::CheckFrequency;
use crate::data::model::cloud_provider_id::CloudProviderId;
use crate::data::model::console_id::ConsoleId;
use crate::data::model::game_status::GameStatus;
use crate::data::model::target_os::TargetOs;
use crate::di::app_state::AppState;
use crate::engine::ai::opencode_fallback::is_valid_opencode_model_id;
use crate::engine::storage::cloud_folder::CloudFolder;
use crate::util::app_logger;

const MCP_PROTOCOL_VERSION: &str = "2025-03-26";
const ALLOWED_STATUS_FILTERS: &str = "all, uncompiled, searching, preparing, queued, recompiling, ready, update_available, no_project_found, failed, working, in_progress, error, update";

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
    let mut result = json!({
        "content": [{ "type": "text", "text": text }],
        "isError": false
    });
    if payload.is_object() {
        result["structuredContent"] = payload;
    }
    result
}

fn tool_err(message: impl Into<String>) -> Value {
    json!({
        "content": [{ "type": "text", "text": message.into() }],
        "isError": true
    })
}

fn validate_tool_args<'a>(
    args: &'a Value,
    allowed: &[&str],
) -> Result<Option<&'a serde_json::Map<String, Value>>, String> {
    if args.is_null() {
        return Ok(None);
    }
    let Some(map) = args.as_object() else {
        return Err("Tool arguments must be a JSON object".to_string());
    };
    let mut unknown: Vec<&str> = map
        .keys()
        .map(String::as_str)
        .filter(|k| !allowed.contains(k))
        .collect();
    if !unknown.is_empty() {
        unknown.sort_unstable();
        return if allowed.is_empty() {
            Err(format!(
                "Unknown argument(s): {}. This tool accepts no arguments.",
                unknown.join(", ")
            ))
        } else {
            Err(format!(
                "Unknown argument(s): {}. Allowed arguments: {}",
                unknown.join(", "),
                allowed.join(", ")
            ))
        };
    }
    Ok(Some(map))
}

fn tool_definitions(consoles: &[ConsoleId]) -> Value {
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
                },
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": true, "idempotentHint": true }
        },
        {
            "name": "get_game",
            "description": "Inspect full metadata, upstream repo, strategy, builds, and diagnosis for a game.",
            "inputSchema": {
                "type": "object",
                "required": ["id"],
                "properties": { "id": { "type": "string" } },
                "additionalProperties": false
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
                },
                "additionalProperties": false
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
            "description": "Browse the folders and .zip files of the connected cloud storage: the ROMs folder of Google Drive, the whole account of WebDAV, or the folder of folder_id.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "q": { "type": "string", "description": "Optional filename search filter" },
                    "folder_id": { "type": "string", "description": "Optional id of a folder of a previous answer" }
                },
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": true, "idempotentHint": true }
        },
        {
            "name": "search_game_projects",
            "description": "Trigger OpenCode upstream project discovery for a game.",
            "inputSchema": {
                "type": "object",
                "required": ["id"],
                "properties": { "id": { "type": "string" } },
                "additionalProperties": false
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
                },
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": false }
        },
        {
            "name": "update_game",
            "description": "Update a game's display title, clear its cover, select a project candidate, or move it to another console. A new console clears the projects of the game; search again with search_game_projects.",
            "inputSchema": {
                "type": "object",
                "required": ["id"],
                "properties": {
                    "id": { "type": "string" },
                    "title": { "type": "string" },
                    "clear_cover": { "type": "boolean" },
                    "selected_candidate_url": { "type": "string", "description": "Repository URL of a candidate in game.candidates to select as the active project" },
                    "console_id": { "type": "string", "enum": consoles, "description": "Console of the game. Builds made for the old console stay, but may not work. Not possible while the game is being searched or built" }
                },
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true }
        },
        {
            "name": "fetch_online_cover",
            "description": "Search and download official cover art for a game.",
            "inputSchema": {
                "type": "object",
                "required": ["id"],
                "properties": { "id": { "type": "string" } },
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": false }
        },
        {
            "name": "delete_game",
            "description": "Permanently delete a game and its artifacts from the library.",
            "inputSchema": {
                "type": "object",
                "required": ["id"],
                "properties": { "id": { "type": "string" } },
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": true }
        },
        {
            "name": "update_settings",
            "description": "Update operational settings (cpu_assigned, concurrency, check_frequency, auto_recompile, retention, build_cache_mode, quiet_enabled, opencode_model). build_cache_mode \"minimal\" deletes the build caches of every idle game, so their next builds start from zero and can take hours: tell the user how much storage.build_cache_bytes of get_server_status is, and ask for confirmation first.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "cpu_assigned": { "type": "integer", "minimum": 1 },
                    "concurrency": { "type": "integer", "minimum": 1, "maximum": 4 },
                    "check_frequency": { "type": "string", "enum": ["daily", "3days", "weekly", "biweekly", "manual"] },
                    "auto_recompile": { "type": "boolean" },
                    "retention": { "type": "string", "enum": ["last1", "last2", "last3", "all"] },
                    "build_cache_mode": { "type": "string", "enum": ["automatic", "minimal"] },
                    "quiet_enabled": { "type": "boolean" },
                    "opencode_model": { "type": "string" }
                },
                "additionalProperties": false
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
        "tools/list" => Ok(rpc_ok(id, json!({ "tools": tool_definitions(&state.console_registry.enabled_ids()) }))),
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
            let result = execute_tool(&state, &admin.id, tool_name, &args).await;
            Ok(rpc_ok(id, result))
        }
        other => Ok(rpc_err(id, -32601, format!("Method not found: {}", other))),
    }
}

#[utoipa::path(
    delete,
    path = "/api/v1/mcp",
    tag = "MCP",
    responses((status = 204, description = "Stateless MCP session closed"))
)]
pub async fn mcp_delete(AdminUser(_admin): AdminUser) -> StatusCode {
    StatusCode::NO_CONTENT
}

#[utoipa::path(
    get,
    path = "/api/v1/mcp",
    tag = "MCP",
    responses((status = 405, description = "Server-initiated SSE streams are not used; send JSON-RPC requests via POST"))
)]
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
            .list_console_infos(
                &state.active_games,
                state.settings_repo.as_ref(),
                &state.config.firmware(),
            )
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

async fn execute_tool(state: &AppState, admin_user_id: &str, name: &str, args: &Value) -> Value {
    let allowed: &[&str] = match name {
        "get_server_status"
        | "list_consoles"
        | "get_settings"
        | "list_opencode_models"
        | "get_opencode_usage" => &[],
        "list_games" => &["console", "status", "q", "sort"],
        "get_game" | "search_game_projects" | "fetch_online_cover" | "delete_game" => &["id"],
        "get_game_logs" => &["id", "limit"],
        "list_cloud_files" => &["q", "folder_id"],
        "recompile_game" => &["id", "force", "targets"],
        "update_game" => &["id", "title", "clear_cover", "selected_candidate_url", "console_id"],
        "update_settings" => &[
            "cpu_assigned",
            "concurrency",
            "check_frequency",
            "auto_recompile",
            "retention",
            "build_cache_mode",
            "quiet_enabled",
            "opencode_model",
        ],
        unknown => return tool_err(format!("Unknown tool: {}", unknown)),
    };
    if let Err(msg) = validate_tool_args(args, allowed) {
        return tool_err(msg);
    }

    match name {
        "get_server_status" => match state.scheduler.server_status().await {
            Ok(status) => tool_ok(serde_json::to_value(status).unwrap_or_default()),
            Err(e) => tool_err(e.to_string()),
        },
        "list_consoles" => match state
            .console_registry
            .list_console_infos(
                &state.active_games,
                state.settings_repo.as_ref(),
                &state.config.firmware(),
            )
            .await
        {
            Ok(consoles) => tool_ok(json!({ "consoles": consoles })),
            Err(e) => tool_err(e.to_string()),
        },
        "list_games" => {
            let console = match args.get("console") {
                Some(v) if !v.is_null() => {
                    let Some(raw) = v.as_str() else {
                        return tool_err("console must be a string");
                    };
                    if raw.is_empty() {
                        None
                    } else {
                        match ConsoleId::from_storage_value(raw) {
                            Some(c) => Some(c),
                            None => {
                                let allowed = ConsoleId::ALL.map(|c| c.as_str()).join(", ");
                                return tool_err(format!(
                                    "Unknown console '{}'. Allowed values: {}",
                                    raw, allowed
                                ));
                            }
                        }
                    }
                }
                _ => None,
            };
            let status: Option<String> = match args.get("status") {
                Some(v) if !v.is_null() => {
                    let Some(raw) = v.as_str() else {
                        return tool_err("status must be a string");
                    };
                    if raw.is_empty() {
                        None
                    } else {
                        let low = raw.trim().to_lowercase();
                        if low == "all" {
                            None
                        } else if matches!(
                            low.as_str(),
                            "working" | "in_progress" | "error" | "update"
                        ) || GameStatus::from_filter_value(&low).is_some()
                        {
                            Some(low)
                        } else {
                            return tool_err(format!(
                                "Unknown status '{}'. Allowed values: {}",
                                raw, ALLOWED_STATUS_FILTERS
                            ));
                        }
                    }
                }
                _ => None,
            };
            let q = args.get("q").and_then(|v| v.as_str());
            let sort = args.get("sort").and_then(|v| v.as_str());
            match state
                .active_games
                .list(console, status.as_deref(), q, sort)
                .await
            {
                Ok(games) => tool_ok(json!({ "games": games })),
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
            let limit = match args.get("limit") {
                Some(v) if !v.is_null() => match v.as_u64() {
                    Some(n) => n.clamp(1, 500) as usize,
                    None => return tool_err("limit must be a positive integer"),
                },
                _ => 100,
            };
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
        "get_settings" => {
            if let Err(err) = state.scheduler.reconcile_cpu_cores().await {
                crate::util::app_logger::warn(
                    "mcp::get_settings",
                    &format!("CPU core reconciliation failed: {}", err),
                );
            }
            match state.settings_repo.get_settings().await {
                Ok(mut settings) => {
                    if settings.opencode_model.trim().is_empty() {
                        settings.opencode_model = state.config.opencode_model.clone();
                    }
                    settings_handler::enrich_api_access_settings(state, &mut settings).await;
                    tool_ok(serde_json::to_value(settings).unwrap_or_default())
                }
                Err(e) => tool_err(e.to_string()),
            }
        }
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
            let creds = match state.cloud_registry.credentials_for(&settings.cloud) {
                Ok(c) => c,
                Err(e) => return tool_err(e.message),
            };
            let requested = args.get("folder_id").and_then(|v| v.as_str()).map(String::from);
            let is_webdav = settings.cloud.active_provider == CloudProviderId::Webdav;
            let folder_id = if is_webdav || requested.is_some() {
                requested
            } else {
                let folder = CloudFolder::Roms.ensure(
                    provider.as_ref(),
                    &creds,
                    &settings.cloud,
                    state.settings_repo.as_ref(),
                );
                match folder.await {
                    Ok(id) => Some(id),
                    Err(e) => return tool_err(e.message),
                }
            };
            let query = args.get("q").and_then(|v| v.as_str());
            match provider.list_files(&creds, folder_id.as_deref(), query).await {
                Ok(files) => tool_ok(json!({ "files": files })),
                Err(e) => tool_err(e.message),
            }
        }
        "search_game_projects" => {
            let Some(id) = args.get("id").and_then(|v| v.as_str()) else {
                return tool_err("Missing required argument: id");
            };
            let settings = match state.settings_repo.get_settings().await {
                Ok(s) => s,
                Err(e) => return tool_err(e.to_string()),
            };
            if let Err(e) = crate::engine::ai::ai_runtime_config::AiRuntimeConfig::resolve_for_job(
                &settings,
                &state.config,
                state.user_ai_repo.as_ref(),
                Some(admin_user_id),
            )
            .await
            {
                return tool_err(e.message);
            }
            match state
                .scheduler
                .trigger_discovery_for_user(
                    id.to_string(),
                    false,
                    Some(admin_user_id.to_string()),
                )
                .await
            {
                Ok(game) => tool_ok(serde_json::to_value(game).unwrap_or_default()),
                Err(e) => tool_err(e.message),
            }
        }
        "recompile_game" => {
            let Some(id) = args.get("id").and_then(|v| v.as_str()) else {
                return tool_err("Missing required argument: id");
            };
            let settings = match state.settings_repo.get_settings().await {
                Ok(s) => s,
                Err(e) => return tool_err(e.to_string()),
            };
            if let Err(e) = crate::engine::ai::ai_runtime_config::AiRuntimeConfig::resolve_for_job(
                &settings,
                &state.config,
                state.user_ai_repo.as_ref(),
                Some(admin_user_id),
            )
            .await
            {
                return tool_err(e.message);
            }
            let force = match args.get("force") {
                Some(v) if !v.is_null() => match v.as_bool() {
                    Some(b) => b,
                    None => return tool_err("force must be a boolean"),
                },
                _ => false,
            };
            let res = match args.get("targets") {
                Some(raw_targets) if !raw_targets.is_null() => {
                    let parsed: Vec<TargetOs> = match serde_json::from_value(raw_targets.clone()) {
                        Ok(t) => t,
                        Err(e) => {
                            return tool_err(format!(
                                "Invalid targets argument: {}. Expected an array of: windows, linux, steamdeck, macos",
                                e
                            ));
                        }
                    };
                    if parsed.is_empty() {
                        return tool_err("targets must contain at least one platform when provided");
                    }
                    state
                        .scheduler
                        .enqueue_targets_for_user(
                            id.to_string(),
                            force,
                            parsed,
                            None,
                            Some(admin_user_id.to_string()),
                        )
                        .await
                }
                _ => {
                    state
                        .scheduler
                        .enqueue_recompile_for_user(
                            id.to_string(),
                            force,
                            None,
                            Some(admin_user_id.to_string()),
                        )
                        .await
                }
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
            let title = args.get("title").and_then(|v| v.as_str());
            let clear_cover = args.get("clear_cover").and_then(|v| v.as_bool()) == Some(true);
            let selected_candidate_url = args
                .get("selected_candidate_url")
                .and_then(|v| v.as_str());
            let console_id = match args.get("console_id").filter(|v| !v.is_null()) {
                None => None,
                Some(value) => match value.as_str().and_then(ConsoleId::from_storage_value) {
                    Some(console_id) => Some(console_id),
                    None => return tool_err("console_id must be a known console"),
                },
            };
            match games_handler::perform_update_game(
                state,
                id,
                title,
                clear_cover,
                selected_candidate_url,
                console_id,
            )
            .await
            {
                Ok(updated) => tool_ok(serde_json::to_value(updated).unwrap_or_default()),
                Err(e) => tool_err(e.message()),
            }
        }
        "fetch_online_cover" => {
            let Some(id) = args.get("id").and_then(|v| v.as_str()) else {
                return tool_err("Missing required argument: id");
            };
            let _work = state.storage_gate.enter().await.start_work();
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
            match games_handler::perform_delete_game(state, id).await {
                Ok(_) => tool_ok(json!({ "deleted": true, "id": id })),
                Err(e) => tool_err(e.message()),
            }
        }
        "update_settings" => {
            let cpu_total = state.scheduler.available_cpus().max(1);

            let cpu_assigned = match args.get("cpu_assigned") {
                Some(v) if !v.is_null() => match v.as_u64() {
                    Some(n) if n >= 1 => Some((n as u32).clamp(1, cpu_total)),
                    _ => return tool_err("cpu_assigned must be a positive integer"),
                },
                _ => None,
            };
            let concurrency = match args.get("concurrency") {
                Some(v) if !v.is_null() => match v.as_u64() {
                    Some(n) if (1..=4).contains(&n) => Some(n as u32),
                    _ => return tool_err("concurrency must be an integer between 1 and 4"),
                },
                _ => None,
            };
            let check_frequency = match args.get("check_frequency") {
                Some(v) if !v.is_null() => {
                    let Some(s) = v.as_str() else {
                        return tool_err("check_frequency must be a string");
                    };
                    let Some(parsed) = CheckFrequency::from_value(s) else {
                        let allowed = CheckFrequency::ALL.map(|f| f.as_str()).join(", ");
                        return tool_err(format!("check_frequency must be one of: {}", allowed));
                    };
                    Some(parsed.as_str().to_string())
                }
                _ => None,
            };
            let auto_recompile = match args.get("auto_recompile") {
                Some(v) if !v.is_null() => match v.as_bool() {
                    Some(b) => Some(b),
                    None => return tool_err("auto_recompile must be a boolean"),
                },
                _ => None,
            };
            let retention = match args.get("retention") {
                Some(v) if !v.is_null() => {
                    let Some(s) = v.as_str() else {
                        return tool_err("retention must be a string");
                    };
                    let low = s.trim().to_lowercase();
                    if !matches!(low.as_str(), "last1" | "last2" | "last3" | "all") {
                        return tool_err("retention must be one of: last1, last2, last3, all");
                    }
                    Some(low)
                }
                _ => None,
            };
            let build_cache_mode = match args.get("build_cache_mode") {
                Some(v) if !v.is_null() => {
                    match serde_json::from_value::<BuildCacheMode>(v.clone()) {
                        Ok(mode) => Some(mode),
                        Err(_) => {
                            return tool_err("build_cache_mode must be one of: automatic, minimal")
                        }
                    }
                }
                _ => None,
            };
            let quiet_enabled = match args.get("quiet_enabled") {
                Some(v) if !v.is_null() => match v.as_bool() {
                    Some(b) => Some(b),
                    None => return tool_err("quiet_enabled must be a boolean"),
                },
                _ => None,
            };
            let opencode_model = match args.get("opencode_model") {
                Some(v) if !v.is_null() => {
                    let Some(s) = v.as_str() else {
                        return tool_err("opencode_model must be a string");
                    };
                    let trimmed = s.trim().to_string();
                    if !is_valid_opencode_model_id(&trimmed) {
                        return tool_err(
                            "opencode_model must be a valid provider/model identifier without spaces",
                        );
                    }
                    Some(trimmed)
                }
                _ => None,
            };

            let res = state
                .settings_repo
                .update_settings(&mut |settings| {
                    if let Some(cpus) = cpu_assigned {
                        settings.cpu_assigned = cpus;
                    }
                    settings.cpu_assigned = settings.cpu_assigned.clamp(1, cpu_total);
                    if let Some(conc) = concurrency {
                        settings.concurrency = conc;
                    }
                    if let Some(ref freq) = check_frequency {
                        settings.check_frequency = freq.clone();
                    }
                    if let Some(auto) = auto_recompile {
                        settings.auto_recompile = auto;
                    }
                    if let Some(ref ret) = retention {
                        settings.retention = ret.clone();
                    }
                    if let Some(mode) = build_cache_mode {
                        settings.build_cache_mode = mode;
                    }
                    if let Some(quiet) = quiet_enabled {
                        settings.quiet_enabled = quiet;
                    }
                    if let Some(ref model) = opencode_model {
                        settings.opencode_model = model.clone();
                        settings
                            .ai
                            .provider_models
                            .insert(AiProviderId::Opencode.as_str().to_string(), model.clone());
                        if settings.ai.provider == AiProviderId::Opencode {
                            settings.ai.model = model.clone();
                        }
                    }
                    true
                })
                .await;
            match res {
                Ok(mut saved) => {
                    state.scheduler.broadcast_status_with(&saved).await;
                    state.scheduler.notify_settings_changed();
                    if let Some(mode) = build_cache_mode {
                        state.scheduler.apply_cache_mode(mode);
                    }
                    settings_handler::enrich_api_access_settings(state, &mut saved).await;
                    tool_ok(serde_json::to_value(saved).unwrap_or_default())
                }
                Err(e) => tool_err(e.to_string()),
            }
        }
        unknown => tool_err(format!("Unknown tool: {}", unknown)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_ok_emits_structured_content_only_for_objects() {
        let obj = json!({ "games": [{ "id": "g1" }] });
        let res = tool_ok(obj.clone());
        assert_eq!(res["isError"], false);
        assert_eq!(res["structuredContent"], obj);
        let parsed: Value =
            serde_json::from_str(res["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(parsed, obj);

        for non_object in [
            json!([1, 2, 3]),
            Value::Null,
            json!("plain text"),
            json!(42),
            json!(true),
        ] {
            let res = tool_ok(non_object.clone());
            assert_eq!(res["isError"], false);
            assert!(
                res.as_object().unwrap().get("structuredContent").is_none(),
                "expected structuredContent to be omitted for non-object payload {non_object}"
            );
            let parsed: Value =
                serde_json::from_str(res["content"][0]["text"].as_str().unwrap()).unwrap();
            assert_eq!(parsed, non_object);
        }
    }
}
