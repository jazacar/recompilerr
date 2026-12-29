//! Bounded tool-use build agent loop for Direct API mode (`AiTransportMode::Api`).
//! Works without any vendor CLI binary installed by speaking directly to official developer
//! REST APIs (Anthropic Messages, OpenAI Chat Completions, OpenRouter, OpenCode Zen, Gemini).

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use reqwest::Client;
use serde_json::{json, Value};
use tokio::sync::mpsc;

use crate::data::model::ai_provider_id::AiProviderId;
use crate::data::model::job_log::JobLog;
use crate::engine::ai::ai_provider_registry::{
    new_opencode_session_id, resolve_opencode_route_with_cache, shared_opencode_protocol_cache,
    AiApiBaseUrls, AiProviderRegistry, OpenCodeProtocolCache, OpenCodeWireProtocol,
};
use crate::engine::builder::build_refusal::BuildRefusal;
use crate::engine::builder::build_runner::{
    apply_build_env, wrap_cpu_limited_command, BuildProgress, BuildRequest, BUILD_CANCELLED,
};
use crate::engine::builder::output_level::output_level;
use crate::engine::builder::system_data_check::system_data_line;

const MAX_AGENT_TURNS: usize = 20;
const MAX_TOOL_OUTPUT_CHARS: usize = 8_000;

pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub args: Value,
}

pub struct ToolResultEntry {
    pub tool_call_id: String,
    pub name: String,
    pub output: String,
}

pub enum AgentMessage {
    UserText(String),
    Assistant {
        text: String,
        tool_calls: Vec<ToolCall>,
    },
    ToolResults(Vec<ToolResultEntry>),
}

pub async fn run_api_build_agent(
    req: &BuildRequest,
    work_cwd: &Path,
    staged_dir: &Path,
    system_prompt: &str,
    progress_tx: &mpsc::Sender<BuildProgress>,
    logs: &mut Vec<JobLog>,
) -> Result<(), String> {
    run_api_build_agent_inner(
        req,
        work_cwd,
        staged_dir,
        system_prompt,
        progress_tx,
        logs,
        None,
        None,
        shared_opencode_protocol_cache(),
    )
    .await
}

pub async fn run_api_build_agent_with_base_url(
    req: &BuildRequest,
    work_cwd: &Path,
    staged_dir: &Path,
    system_prompt: &str,
    progress_tx: &mpsc::Sender<BuildProgress>,
    logs: &mut Vec<JobLog>,
    base_url_override: Option<&str>,
) -> Result<(), String> {
    let cache = match base_url_override {
        Some(_) => Arc::new(RwLock::new(HashMap::new())),
        None => shared_opencode_protocol_cache(),
    };
    run_api_build_agent_inner(
        req,
        work_cwd,
        staged_dir,
        system_prompt,
        progress_tx,
        logs,
        base_url_override,
        None,
        cache,
    )
    .await
}

pub async fn run_api_build_agent_with_registry(
    req: &BuildRequest,
    work_cwd: &Path,
    staged_dir: &Path,
    system_prompt: &str,
    progress_tx: &mpsc::Sender<BuildProgress>,
    logs: &mut Vec<JobLog>,
    registry: &AiProviderRegistry,
) -> Result<(), String> {
    run_api_build_agent_inner(
        req,
        work_cwd,
        staged_dir,
        system_prompt,
        progress_tx,
        logs,
        None,
        Some(registry.base_urls()),
        registry.opencode_protocol_cache(),
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn run_api_build_agent_inner(
    req: &BuildRequest,
    work_cwd: &Path,
    staged_dir: &Path,
    system_prompt: &str,
    progress_tx: &mpsc::Sender<BuildProgress>,
    logs: &mut Vec<JobLog>,
    base_url_override: Option<&str>,
    opencode_base_urls: Option<&AiApiBaseUrls>,
    opencode_protocol_cache: OpenCodeProtocolCache,
) -> Result<(), String> {
    let api_key = req
        .opencode_token
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .ok_or_else(|| {
            format!(
                "{} Direct API mode requires a pay-as-you-go API key.",
                req.ai_provider.display_name()
            )
        })?;

    let http = Client::builder()
        .timeout(Duration::from_secs(120))
        .user_agent("Recompilerr/1.0 (+https://github.com/jazacar/recompilerr)")
        .build()
        .unwrap_or_else(|_| Client::new());

    let opencode_route = if req.ai_provider == AiProviderId::Opencode {
        let owned_base_urls;
        let base_urls = if let Some(urls) = opencode_base_urls {
            urls
        } else if let Some(override_url) = base_url_override {
            owned_base_urls = AiApiBaseUrls {
                opencode_zen: override_url.to_string(),
                opencode_go: override_url.to_string(),
                opencode_inference: override_url.to_string(),
                ..AiApiBaseUrls::default()
            };
            &owned_base_urls
        } else {
            owned_base_urls = AiApiBaseUrls::default();
            &owned_base_urls
        };
        Some(
            resolve_opencode_route_with_cache(
                &http,
                &req.opencode_model,
                base_urls,
                Some(api_key),
                &opencode_protocol_cache,
            )
            .await?,
        )
    } else {
        None
    };

    let start_log = JobLog::now(
        "info",
        format!(
            "[API Build Agent/{}] Starting bounded direct-API build loop (model {}, max {} turns).",
            req.ai_provider.display_name(),
            req.opencode_model,
            MAX_AGENT_TURNS
        ),
    );
    logs.push(start_log.clone());
    let _ = progress_tx
        .send(BuildProgress {
            progress: 40,
            phase_index: 3,
            label: format!("{} API building...", req.ai_provider.display_name()),
            indeterminate: true,
            log: Some(start_log),
        })
        .await;

    let opencode_session_id =
        (req.ai_provider == AiProviderId::Opencode).then(new_opencode_session_id);
    let mut history: Vec<AgentMessage> = vec![AgentMessage::UserText(system_prompt.to_string())];

    for turn in 1..=MAX_AGENT_TURNS {
        if req.cancel.is_cancelled() {
            return Err(BUILD_CANCELLED.to_string());
        }

        let (assistant_text, tool_calls) = match req.ai_provider {
            AiProviderId::Claude => {
                let url = format!(
                    "{}/messages",
                    base_url_override
                        .unwrap_or("https://api.anthropic.com/v1")
                        .trim_end_matches('/')
                );
                call_anthropic_turn(&http, &url, api_key, &req.opencode_model, &history, "Anthropic", &[])
                    .await?
            }
            AiProviderId::Antigravity => {
                let clean_model = req.opencode_model.trim_start_matches("models/");
                let url = format!(
                    "{}/models/{}:generateContent",
                    base_url_override
                        .unwrap_or("https://generativelanguage.googleapis.com/v1beta")
                        .trim_end_matches('/'),
                    clean_model
                );
                call_gemini_turn(&http, &url, api_key, &history, "Gemini", &[]).await?
            }
            AiProviderId::Opencode => {
                let route = opencode_route
                    .as_ref()
                    .expect("OpenCode route resolved before build loop");
                let session_headers = [(
                    "x-opencode-session",
                    opencode_session_id.as_deref().unwrap_or_default(),
                )];
                match route.protocol {
                    OpenCodeWireProtocol::OpenAiChatCompletions => {
                        call_openai_compat_turn(
                            &http,
                            req.ai_provider,
                            &route.url,
                            api_key,
                            &route.raw_model,
                            &history,
                            &session_headers,
                        )
                        .await?
                    }
                    OpenCodeWireProtocol::AnthropicMessages => {
                        call_anthropic_turn(
                            &http,
                            &route.url,
                            api_key,
                            &route.raw_model,
                            &history,
                            "OpenCode",
                            &session_headers,
                        )
                        .await?
                    }
                    OpenCodeWireProtocol::GeminiGenerateContent => {
                        call_gemini_turn(
                            &http,
                            &route.url,
                            api_key,
                            &history,
                            "OpenCode",
                            &session_headers,
                        )
                        .await?
                    }
                    OpenCodeWireProtocol::OpenAiResponses => {
                        call_openai_responses_turn(
                            &http,
                            &route.url,
                            api_key,
                            &route.raw_model,
                            &history,
                            "OpenCode",
                            &session_headers,
                        )
                        .await?
                    }
                }
            }
            AiProviderId::Openai | AiProviderId::Openrouter => {
                let default_base = match req.ai_provider {
                    AiProviderId::Openai => "https://api.openai.com/v1",
                    AiProviderId::Openrouter => "https://openrouter.ai/api/v1",
                    _ => unreachable!(),
                };
                let url = format!(
                    "{}/chat/completions",
                    base_url_override.unwrap_or(default_base).trim_end_matches('/')
                );
                call_openai_compat_turn(
                    &http,
                    req.ai_provider,
                    &url,
                    api_key,
                    &req.opencode_model,
                    &history,
                    &[],
                )
                .await?
            }
        };

        if !assistant_text.trim().is_empty() {
            let entry = JobLog::now(
                "info",
                format!(
                    "[API Agent turn {}] {}",
                    turn,
                    // Without secrets before the cut, which can leave half of one
                    req.full_log.redact(&assistant_text).chars().take(600).collect::<String>()
                ),
            );
            req.full_log.write("info", &entry.msg).await;
            // In lines of their own: the text above can be cut before them. Only what the agent says
            // counts, and not what its tools print
            let answers = assistant_text.lines().filter_map(system_data_line).map(|line| {
                let text = req.full_log.redact(line).chars().take(400).collect::<String>();
                JobLog::now(output_level(line), text)
            });
            for log in std::iter::once(entry).chain(answers) {
                logs.push(log.clone());
                let _ = progress_tx
                    .send(BuildProgress {
                        progress: (40 + (turn as u8 * 2)).min(88),
                        phase_index: 3,
                        label: format!("{} API building...", req.ai_provider.display_name()),
                        indeterminate: true,
                        log: Some(log),
                    })
                    .await;
            }

            for line in assistant_text.lines() {
                let t = line.trim();
                if BuildRefusal::from_error(t).is_some() {
                    return Err(req.full_log.redact(t));
                }
            }
        }

        if tool_calls.is_empty() {
            return Ok(());
        }

        let mut results = Vec::with_capacity(tool_calls.len());
        for call in &tool_calls {
            let output = execute_scoped_tool(call, work_cwd, staged_dir, req).await;
            let short = req.full_log.redact(&output).chars().take(400).collect::<String>();
            let log_entry = JobLog::now("info", format!("[Tool:{}] {}", call.name, short));
            req.full_log.write("info", &log_entry.msg).await;
            logs.push(log_entry);
            results.push(ToolResultEntry {
                tool_call_id: call.id.clone(),
                name: call.name.clone(),
                output: output.chars().take(MAX_TOOL_OUTPUT_CHARS).collect(),
            });
        }

        history.push(AgentMessage::Assistant {
            text: assistant_text,
            tool_calls,
        });
        history.push(AgentMessage::ToolResults(results));
    }

    Ok(())
}

fn serialize_messages_openai(history: &[AgentMessage]) -> Vec<Value> {
    let mut out = Vec::new();
    for msg in history {
        match msg {
            AgentMessage::UserText(text) => {
                out.push(json!({ "role": "user", "content": text }));
            }
            AgentMessage::Assistant { text, tool_calls } => {
                let content = if text.trim().is_empty() {
                    Value::Null
                } else {
                    json!(text)
                };
                if tool_calls.is_empty() {
                    out.push(json!({ "role": "assistant", "content": content }));
                } else {
                    let calls: Vec<Value> = tool_calls
                        .iter()
                        .map(|c| {
                            let arguments = serde_json::to_string(&c.args)
                                .unwrap_or_else(|_| "{}".to_string());
                            json!({
                                "id": c.id,
                                "type": "function",
                                "function": {
                                    "name": c.name,
                                    "arguments": arguments
                                }
                            })
                        })
                        .collect();
                    out.push(json!({
                        "role": "assistant",
                        "content": content,
                        "tool_calls": calls
                    }));
                }
            }
            AgentMessage::ToolResults(entries) => {
                for entry in entries {
                    out.push(json!({
                        "role": "tool",
                        "tool_call_id": entry.tool_call_id,
                        "content": entry.output
                    }));
                }
            }
        }
    }
    out
}

fn serialize_messages_anthropic(history: &[AgentMessage]) -> Vec<Value> {
    let mut out = Vec::new();
    for msg in history {
        match msg {
            AgentMessage::UserText(text) => {
                out.push(json!({ "role": "user", "content": text }));
            }
            AgentMessage::Assistant { text, tool_calls } => {
                let mut blocks = Vec::new();
                if !text.trim().is_empty() {
                    blocks.push(json!({ "type": "text", "text": text }));
                }
                for call in tool_calls {
                    blocks.push(json!({
                        "type": "tool_use",
                        "id": call.id,
                        "name": call.name,
                        "input": call.args
                    }));
                }
                if !blocks.is_empty() {
                    out.push(json!({ "role": "assistant", "content": blocks }));
                }
            }
            AgentMessage::ToolResults(entries) => {
                let blocks: Vec<Value> = entries
                    .iter()
                    .map(|e| {
                        json!({
                            "type": "tool_result",
                            "tool_use_id": e.tool_call_id,
                            "content": e.output
                        })
                    })
                    .collect();
                out.push(json!({ "role": "user", "content": blocks }));
            }
        }
    }
    out
}

fn serialize_contents_gemini(history: &[AgentMessage]) -> Vec<Value> {
    let mut out = Vec::new();
    for msg in history {
        match msg {
            AgentMessage::UserText(text) => {
                out.push(json!({ "role": "user", "parts": [{ "text": text }] }));
            }
            AgentMessage::Assistant { text, tool_calls } => {
                let mut parts = Vec::new();
                if !text.trim().is_empty() {
                    parts.push(json!({ "text": text }));
                }
                for call in tool_calls {
                    parts.push(json!({
                        "functionCall": {
                            "name": call.name,
                            "args": call.args
                        }
                    }));
                }
                if !parts.is_empty() {
                    out.push(json!({ "role": "model", "parts": parts }));
                }
            }
            AgentMessage::ToolResults(entries) => {
                let parts: Vec<Value> = entries
                    .iter()
                    .map(|e| {
                        json!({
                            "functionResponse": {
                                "name": e.name,
                                "response": { "output": e.output }
                            }
                        })
                    })
                    .collect();
                out.push(json!({ "role": "user", "parts": parts }));
            }
        }
    }
    out
}

fn tool_definitions_openai() -> Value {
    json!([
        {
            "type": "function",
            "function": {
                "name": "list_dir",
                "description": "List files and directories inside a relative path in the build workspace.",
                "parameters": {
                    "type": "object",
                    "properties": { "path": { "type": "string" } },
                    "required": ["path"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "read_file",
                "description": "Read up to 8000 characters of a text file inside the build workspace.",
                "parameters": {
                    "type": "object",
                    "properties": { "path": { "type": "string" } },
                    "required": ["path"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "write_file",
                "description": "Write a text file inside the build workspace or $RECOMPILERR_OUT_DIR.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string" },
                        "content": { "type": "string" }
                    },
                    "required": ["path", "content"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "run_command",
                "description": "Run a shell command inside the repository build workspace with CPU limits.",
                "parameters": {
                    "type": "object",
                    "properties": { "command": { "type": "string" } },
                    "required": ["command"]
                }
            }
        }
    ])
}

pub fn serialize_input_openai_responses(history: &[AgentMessage]) -> Vec<Value> {
    let mut out = Vec::new();
    for msg in history {
        match msg {
            AgentMessage::UserText(text) => {
                out.push(json!({ "role": "user", "content": text }));
            }
            AgentMessage::Assistant { text, tool_calls } => {
                if !text.trim().is_empty() {
                    out.push(json!({ "role": "assistant", "content": text }));
                }
                for call in tool_calls {
                    let arguments =
                        serde_json::to_string(&call.args).unwrap_or_else(|_| "{}".to_string());
                    out.push(json!({
                        "type": "function_call",
                        "call_id": call.id,
                        "name": call.name,
                        "arguments": arguments
                    }));
                }
            }
            AgentMessage::ToolResults(entries) => {
                for entry in entries {
                    out.push(json!({
                        "type": "function_call_output",
                        "call_id": entry.tool_call_id,
                        "output": entry.output
                    }));
                }
            }
        }
    }
    out
}

fn tool_definitions_openai_responses() -> Value {
    json!([
        {
            "type": "function",
            "name": "list_dir",
            "description": "List files and directories inside a relative path in the build workspace.",
            "parameters": {
                "type": "object",
                "properties": { "path": { "type": "string" } },
                "required": ["path"]
            }
        },
        {
            "type": "function",
            "name": "read_file",
            "description": "Read up to 8000 characters of a text file inside the build workspace.",
            "parameters": {
                "type": "object",
                "properties": { "path": { "type": "string" } },
                "required": ["path"]
            }
        },
        {
            "type": "function",
            "name": "write_file",
            "description": "Write a text file inside the build workspace or $RECOMPILERR_OUT_DIR.",
            "parameters": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "content": { "type": "string" }
                },
                "required": ["path", "content"]
            }
        },
        {
            "type": "function",
            "name": "run_command",
            "description": "Run a shell command inside the repository build workspace with CPU limits.",
            "parameters": {
                "type": "object",
                "properties": { "command": { "type": "string" } },
                "required": ["command"]
            }
        }
    ])
}

async fn call_openai_compat_turn(
    http: &Client,
    provider: AiProviderId,
    url: &str,
    api_key: &str,
    model: &str,
    history: &[AgentMessage],
    extra_headers: &[(&str, &str)],
) -> Result<(String, Vec<ToolCall>), String> {
    let body = json!({
        "model": model,
        "messages": serialize_messages_openai(history),
        "tools": tool_definitions_openai(),
        "tool_choice": "auto"
    });
    let mut req = http.post(url).bearer_auth(api_key).json(&body);
    if provider == AiProviderId::Openrouter {
        req = req
            .header("HTTP-Referer", "https://github.com/jazacar/recompilerr")
            .header("X-Title", "Recompilerr");
    }
    for (name, value) in extra_headers {
        req = req.header(*name, *value);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("{} API error: {}", provider.display_name(), e))?;
    let status = resp.status();
    let raw = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!(
            "{} API HTTP {}: {}",
            provider.display_name(),
            status.as_u16(),
            raw
        ));
    }
    let val: Value = serde_json::from_str(&raw).map_err(|e| format!("invalid JSON: {}", e))?;
    let msg = val
        .pointer("/choices/0/message")
        .ok_or_else(|| "missing assistant message".to_string())?;
    let text = msg
        .get("content")
        .and_then(|c| c.as_str())
        .unwrap_or("")
        .to_string();
    let calls = msg
        .get("tool_calls")
        .and_then(|t| t.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let id = item.get("id")?.as_str()?.to_string();
                    let name = item.pointer("/function/name")?.as_str()?.to_string();
                    let args_str = item
                        .pointer("/function/arguments")
                        .and_then(|v| v.as_str())
                        .unwrap_or("{}");
                    let args = serde_json::from_str(args_str).unwrap_or_else(|_| json!({}));
                    Some(ToolCall { id, name, args })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok((text, calls))
}

async fn call_openai_responses_turn(
    http: &Client,
    url: &str,
    api_key: &str,
    model: &str,
    history: &[AgentMessage],
    label: &str,
    extra_headers: &[(&str, &str)],
) -> Result<(String, Vec<ToolCall>), String> {
    let body = json!({
        "model": model,
        "input": serialize_input_openai_responses(history),
        "tools": tool_definitions_openai_responses(),
        "tool_choice": "auto"
    });
    let mut req = http.post(url).bearer_auth(api_key).json(&body);
    for (name, value) in extra_headers {
        req = req.header(*name, *value);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("{} API error: {}", label, e))?;
    let status = resp.status();
    let raw = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!("{} API HTTP {}: {}", label, status.as_u16(), raw));
    }
    let val: Value = serde_json::from_str(&raw).map_err(|e| format!("invalid JSON: {}", e))?;
    let mut text = String::new();
    let mut calls = Vec::new();
    if let Some(items) = val.get("output").and_then(Value::as_array) {
        for (idx, item) in items.iter().enumerate() {
            match item.get("type").and_then(Value::as_str) {
                Some("message") => {
                    if let Some(content) = item.get("content").and_then(Value::as_array) {
                        for block in content {
                            if matches!(
                                block.get("type").and_then(Value::as_str),
                                Some("output_text") | Some("text")
                            ) {
                                if let Some(t) = block.get("text").and_then(Value::as_str) {
                                    text.push_str(t);
                                    text.push('\n');
                                }
                            }
                        }
                    }
                }
                Some("function_call") => {
                    let Some(name) = item.get("name").and_then(Value::as_str) else {
                        continue;
                    };
                    let id = item
                        .get("call_id")
                        .or_else(|| item.get("id"))
                        .and_then(Value::as_str)
                        .map(String::from)
                        .unwrap_or_else(|| format!("resp-call-{idx}"));
                    let args = match item.get("arguments") {
                        Some(Value::String(s)) => serde_json::from_str(s).unwrap_or_else(|_| json!({})),
                        Some(other) => other.clone(),
                        None => json!({}),
                    };
                    calls.push(ToolCall {
                        id,
                        name: name.to_string(),
                        args,
                    });
                }
                _ => {}
            }
        }
    }
    if text.trim().is_empty() {
        if let Some(t) = val.get("output_text").and_then(Value::as_str) {
            text.push_str(t);
        }
    }
    Ok((text, calls))
}

async fn call_anthropic_turn(
    http: &Client,
    url: &str,
    api_key: &str,
    model: &str,
    history: &[AgentMessage],
    label: &str,
    extra_headers: &[(&str, &str)],
) -> Result<(String, Vec<ToolCall>), String> {
    let tools = json!([
        {
            "name": "list_dir",
            "description": "List files inside a workspace directory.",
            "input_schema": { "type": "object", "properties": { "path": { "type": "string" } }, "required": ["path"] }
        },
        {
            "name": "read_file",
            "description": "Read a text file in the workspace.",
            "input_schema": { "type": "object", "properties": { "path": { "type": "string" } }, "required": ["path"] }
        },
        {
            "name": "write_file",
            "description": "Write a text file in the workspace or output dir.",
            "input_schema": { "type": "object", "properties": { "path": { "type": "string" }, "content": { "type": "string" } }, "required": ["path", "content"] }
        },
        {
            "name": "run_command",
            "description": "Run a shell build command in the repository.",
            "input_schema": { "type": "object", "properties": { "command": { "type": "string" } }, "required": ["command"] }
        }
    ]);
    let body = json!({
        "model": model,
        "max_tokens": 4096,
        "tools": tools,
        "messages": serialize_messages_anthropic(history)
    });
    let mut req = http
        .post(url)
        .header("x-api-key", api_key)
        .header("anthropic-version", "2023-06-01")
        .json(&body);
    for (name, value) in extra_headers {
        req = req.header(*name, *value);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("{} API error: {}", label, e))?;
    let status = resp.status();
    let raw = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!("{} API HTTP {}: {}", label, status.as_u16(), raw));
    }
    let val: Value = serde_json::from_str(&raw).map_err(|e| format!("invalid JSON: {}", e))?;
    let mut text = String::new();
    let mut calls = Vec::new();
    if let Some(arr) = val.get("content").and_then(|c| c.as_array()) {
        for block in arr {
            match block.get("type").and_then(|t| t.as_str()) {
                Some("text") => {
                    if let Some(t) = block.get("text").and_then(|v| v.as_str()) {
                        text.push_str(t);
                        text.push('\n');
                    }
                }
                Some("tool_use") => {
                    if let (Some(id), Some(name)) = (
                        block.get("id").and_then(|v| v.as_str()),
                        block.get("name").and_then(|v| v.as_str()),
                    ) {
                        calls.push(ToolCall {
                            id: id.to_string(),
                            name: name.to_string(),
                            args: block.get("input").cloned().unwrap_or_else(|| json!({})),
                        });
                    }
                }
                _ => {}
            }
        }
    }
    Ok((text, calls))
}

async fn call_gemini_turn(
    http: &Client,
    url: &str,
    api_key: &str,
    history: &[AgentMessage],
    label: &str,
    extra_headers: &[(&str, &str)],
) -> Result<(String, Vec<ToolCall>), String> {
    let body = json!({
        "contents": serialize_contents_gemini(history),
        "tools": [{
            "functionDeclarations": [
                { "name": "list_dir", "description": "List workspace directory", "parameters": { "type": "OBJECT", "properties": { "path": { "type": "STRING" } }, "required": ["path"] } },
                { "name": "read_file", "description": "Read workspace text file", "parameters": { "type": "OBJECT", "properties": { "path": { "type": "STRING" } }, "required": ["path"] } },
                { "name": "write_file", "description": "Write file in workspace or output dir", "parameters": { "type": "OBJECT", "properties": { "path": { "type": "STRING" }, "content": { "type": "STRING" } }, "required": ["path", "content"] } },
                { "name": "run_command", "description": "Run shell command in workspace", "parameters": { "type": "OBJECT", "properties": { "command": { "type": "STRING" } }, "required": ["command"] } }
            ]
        }]
    });
    let mut req = http.post(url).header("x-goog-api-key", api_key).json(&body);
    for (name, value) in extra_headers {
        req = req.header(*name, *value);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("{} API error: {}", label, e))?;
    let status = resp.status();
    let raw = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!("{} API HTTP {}: {}", label, status.as_u16(), raw));
    }
    let val: Value = serde_json::from_str(&raw).map_err(|e| format!("invalid JSON: {}", e))?;
    let mut text = String::new();
    let mut calls = Vec::new();
    if let Some(parts) = val
        .pointer("/candidates/0/content/parts")
        .and_then(|p| p.as_array())
    {
        for (idx, part) in parts.iter().enumerate() {
            if let Some(t) = part.get("text").and_then(|v| v.as_str()) {
                text.push_str(t);
                text.push('\n');
            }
            if let Some(fc) = part.get("functionCall") {
                if let Some(name) = fc.get("name").and_then(|v| v.as_str()) {
                    calls.push(ToolCall {
                        id: format!("gemini-{}", idx),
                        name: name.to_string(),
                        args: fc.get("args").cloned().unwrap_or_else(|| json!({})),
                    });
                }
            }
        }
    }
    Ok((text, calls))
}

fn is_within_roots(path: &Path, canon_work: &Path, canon_out: &Path) -> bool {
    path.starts_with(canon_work) || path.starts_with(canon_out)
}

/// Resolves a tool-supplied path strictly within the canonicalized `work_cwd` or `staged_dir`.
/// Prevents both `..` path traversal and symlink escapes (including dangling symlinks on writes
/// and symlinks pointing outside the workspace on reads or intermediate path segments).
pub fn resolve_scoped_path(
    raw: &str,
    work_cwd: &Path,
    staged_dir: &Path,
    for_write: bool,
) -> Result<PathBuf, String> {
    if raw.trim().is_empty() {
        return Err("path cannot be empty".to_string());
    }

    let canon_work = std::fs::canonicalize(work_cwd)
        .map_err(|e| format!("cannot canonicalize workspace root: {}", e))?;
    let canon_out = std::fs::canonicalize(staged_dir)
        .map_err(|e| format!("cannot canonicalize output root: {}", e))?;

    let candidate = if Path::new(raw).is_absolute() {
        PathBuf::from(raw)
    } else {
        canon_work.join(raw)
    };

    if let Ok(meta) = std::fs::symlink_metadata(&candidate) {
        if for_write && meta.file_type().is_symlink() {
            return Err("refusing to write through a symlink".to_string());
        }
        let canon_target = std::fs::canonicalize(&candidate)
            .map_err(|_| "path escapes build workspace or is a dangling symlink".to_string())?;
        if is_within_roots(&canon_target, &canon_work, &canon_out) {
            return Ok(canon_target);
        }
        return Err("path escapes build workspace and output directory".to_string());
    }

    // Target does not exist yet: walk up to the nearest existing ancestor, ensure no `..`
    // appears in the non-existent tail, and verify the canonicalized ancestor stays within roots.
    let mut existing = candidate.as_path();
    let mut tail_parts: Vec<std::ffi::OsString> = Vec::new();
    while std::fs::symlink_metadata(existing).is_err() {
        let Some(name) = existing.file_name() else {
            return Err("path escapes build workspace and output directory".to_string());
        };
        let Some(parent) = existing.parent() else {
            return Err("path escapes build workspace and output directory".to_string());
        };
        if name == ".." {
            return Err("path escapes build workspace and output directory".to_string());
        }
        if name != "." {
            tail_parts.push(name.to_os_string());
        }
        existing = parent;
    }

    let existing_meta = std::fs::symlink_metadata(existing)
        .map_err(|_| "path escapes build workspace and output directory".to_string())?;
    if for_write && existing_meta.file_type().is_symlink() {
        return Err("refusing to write through a symlinked directory".to_string());
    }

    let canon_ancestor = std::fs::canonicalize(existing)
        .map_err(|_| "path escapes build workspace and output directory".to_string())?;
    if !is_within_roots(&canon_ancestor, &canon_work, &canon_out) {
        return Err("path escapes build workspace and output directory".to_string());
    }

    let mut resolved = canon_ancestor;
    for part in tail_parts.into_iter().rev() {
        let comp = Path::new(&part);
        if comp.components().any(|c| !matches!(c, Component::Normal(_))) {
            return Err("path escapes build workspace and output directory".to_string());
        }
        resolved.push(part);
    }

    if is_within_roots(&resolved, &canon_work, &canon_out) {
        Ok(resolved)
    } else {
        Err("path escapes build workspace and output directory".to_string())
    }
}

async fn execute_scoped_tool(
    call: &ToolCall,
    work_cwd: &Path,
    staged_dir: &Path,
    req: &BuildRequest,
) -> String {
    match call.name.as_str() {
        "list_dir" => {
            let p = call.args.get("path").and_then(|v| v.as_str()).unwrap_or(".");
            match resolve_scoped_path(p, work_cwd, staged_dir, false) {
                Ok(dir) => match std::fs::read_dir(&dir) {
                    Ok(rd) => rd
                        .filter_map(|e| e.ok())
                        .map(|e| e.file_name().to_string_lossy().to_string())
                        .take(200)
                        .collect::<Vec<_>>()
                        .join("\n"),
                    Err(e) => format!("error: {}", e),
                },
                Err(e) => format!("error: {}", e),
            }
        }
        "read_file" => {
            let p = call.args.get("path").and_then(|v| v.as_str()).unwrap_or("");
            match resolve_scoped_path(p, work_cwd, staged_dir, false) {
                Ok(path) => match std::fs::read_to_string(&path) {
                    Ok(content) => content.chars().take(MAX_TOOL_OUTPUT_CHARS).collect(),
                    Err(e) => format!("error: {}", e),
                },
                Err(e) => format!("error: {}", e),
            }
        }
        "write_file" => {
            let p = call.args.get("path").and_then(|v| v.as_str()).unwrap_or("");
            let content = call.args.get("content").and_then(|v| v.as_str()).unwrap_or("");
            match resolve_scoped_path(p, work_cwd, staged_dir, true) {
                Ok(path) => {
                    if let Some(parent) = path.parent() {
                        if let Err(e) = std::fs::create_dir_all(parent) {
                            return format!("error: {}", e);
                        }
                    }
                    match std::fs::write(&path, content) {
                        Ok(()) => format!("wrote {} bytes to {}", content.len(), path.display()),
                        Err(e) => format!("error: {}", e),
                    }
                }
                Err(e) => format!("error: {}", e),
            }
        }
        "run_command" => {
            let command = call.args.get("command").and_then(|v| v.as_str()).unwrap_or("");
            if command.trim().is_empty() {
                return "error: empty command".to_string();
            }
            let args = vec!["-c".to_string(), command.to_string()];
            let mut cmd = wrap_cpu_limited_command(req.cpu_cores, "sh", &args);
            cmd.current_dir(work_cwd);
            apply_build_env(&mut cmd, req, staged_dir);
            match tokio::time::timeout(Duration::from_secs(600), cmd.output()).await {
                Ok(Ok(out)) => {
                    let stdout = String::from_utf8_lossy(&out.stdout);
                    let stderr = String::from_utf8_lossy(&out.stderr);
                    format!("exit={}\nSTDOUT:\n{}\nSTDERR:\n{}", out.status, stdout, stderr)
                }
                Ok(Err(e)) => format!("error spawning command: {}", e),
                Err(_) => "error: command timed out after 600s".to_string(),
            }
        }
        other => format!("error: unknown tool '{}'", other),
    }
}
