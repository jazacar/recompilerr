use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{Duration, Instant};

use chrono::Utc;
use reqwest::Client;
use serde_json::{json, Value};
use tokio::process::Command;

use crate::data::model::ai_provider_id::AiProviderId;
use crate::data::model::ai_provider_info::AiProviderInfo;
use crate::data::model::ai_transport_mode::AiTransportMode;
use crate::data::model::ai_usage_response::AiUsageResponse;
use crate::engine::ai::ai_provider::AiConnectionTest;
use crate::engine::ai::ai_runtime_config::{validate_api_key_safety, AiRuntimeConfig};
use crate::engine::ai::opencode_provider::{
    curated_fallback_models as opencode_curated_models, OpenCodeProvider,
};
use crate::util::app_logger;
use crate::util::prompt_input::output_with_prompt;
use crate::util::terminal_text::command_text;

const OPENCODE_ZEN_BASE_URL: &str = "https://opencode.ai/zen/v1";
const OPENCODE_GO_BASE_URL: &str = "https://opencode.ai/inference/go";
const OPENCODE_INFERENCE_BASE_URL: &str = "https://opencode.ai/inference";
const ANTHROPIC_API_BASE_URL: &str = "https://api.anthropic.com/v1";
const OPENAI_API_BASE_URL: &str = "https://api.openai.com/v1";
const GEMINI_API_BASE_URL: &str = "https://generativelanguage.googleapis.com/v1beta";
const OPENROUTER_API_BASE_URL: &str = "https://openrouter.ai/api/v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenCodeWireProtocol {
    OpenAiChatCompletions,
    AnthropicMessages,
    GeminiGenerateContent,
    OpenAiResponses,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenCodeRoute {
    pub is_go: bool,
    pub raw_model: String,
    pub cache_key: String,
    pub protocol: OpenCodeWireProtocol,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenCodeCatalog {
    pub models: Vec<String>,
    pub protocols: Vec<(String, OpenCodeWireProtocol)>,
}

pub(crate) type OpenCodeProtocolCache = Arc<RwLock<HashMap<String, OpenCodeWireProtocol>>>;

/// Shared protocol cache used by `AiProviderRegistry::new` and the Direct API build agent so
/// builds resolve the same catalog-advertised protocols as `list_models` and `test_connection`.
pub(crate) fn shared_opencode_protocol_cache() -> OpenCodeProtocolCache {
    static CACHE: OnceLock<OpenCodeProtocolCache> = OnceLock::new();
    Arc::clone(CACHE.get_or_init(|| Arc::new(RwLock::new(HashMap::new()))))
}

fn update_opencode_protocols_in_cache(
    cache: &OpenCodeProtocolCache,
    prefix: &str,
    entries: Vec<(String, OpenCodeWireProtocol)>,
) {
    let mut guard = cache.write().unwrap_or_else(|e| e.into_inner());
    guard.retain(|k, _| !k.starts_with(prefix));
    for (model_id, protocol) in entries {
        guard.insert(model_id, protocol);
    }
}

fn cached_opencode_protocol_in_cache(
    cache: &OpenCodeProtocolCache,
    cache_key: &str,
) -> Option<OpenCodeWireProtocol> {
    cache
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(cache_key)
        .copied()
}

pub fn new_opencode_session_id() -> String {
    format!("ses_{}", uuid::Uuid::new_v4().simple())
}

pub fn parse_opencode_model(model: &str) -> Result<(bool, String, String), String> {
    let trimmed = model.trim();
    let (is_go, prefix, raw) = if let Some(rest) = trimmed.strip_prefix("opencode-go/") {
        (true, "opencode-go/", rest.trim())
    } else if let Some(rest) = trimmed.strip_prefix("opencode/") {
        (false, "opencode/", rest.trim())
    } else {
        (false, "opencode/", trimmed)
    };
    if raw.is_empty() {
        return Err("OpenCode model ID cannot be empty".to_string());
    }
    Ok((is_go, raw.to_string(), format!("{prefix}{raw}")))
}

pub fn infer_opencode_protocol(raw_model: &str) -> OpenCodeWireProtocol {
    let normalized = raw_model.trim().to_ascii_lowercase();
    let low = normalized.strip_prefix("models/").unwrap_or(&normalized);
    if low.starts_with("claude-")
        || low == "minimax-m3"
        || low.starts_with("minimax-m3-")
        || low.starts_with("minimax-m3.")
        || low.starts_with("qwen3.7-")
        || low.starts_with("qwen3.8-")
        || low.starts_with("qwen4-")
    {
        OpenCodeWireProtocol::AnthropicMessages
    } else if low.starts_with("gemini-") {
        OpenCodeWireProtocol::GeminiGenerateContent
    } else if low.starts_with("gpt-5")
        || low.starts_with("gpt-6")
        || low.starts_with("grok-")
        || low.starts_with("muse-")
        || low.starts_with("subq-")
        || low.starts_with("codex")
    {
        OpenCodeWireProtocol::OpenAiResponses
    } else {
        OpenCodeWireProtocol::OpenAiChatCompletions
    }
}

pub fn resolve_opencode_route(
    model: &str,
    base_urls: &AiApiBaseUrls,
    cached_protocol: Option<OpenCodeWireProtocol>,
) -> Result<OpenCodeRoute, String> {
    let (is_go, raw_model, cache_key) = parse_opencode_model(model)?;
    let protocol = cached_protocol.unwrap_or_else(|| infer_opencode_protocol(&raw_model));
    let clean_gemini_model = raw_model.trim_start_matches("models/");
    if protocol == OpenCodeWireProtocol::GeminiGenerateContent && clean_gemini_model.is_empty() {
        return Err("OpenCode Gemini model ID cannot be empty".to_string());
    }
    let url = if is_go {
        let base = base_urls.opencode_go.trim_end_matches('/');
        match protocol {
            OpenCodeWireProtocol::OpenAiChatCompletions => {
                format!("{base}/openai/v1/chat/completions")
            }
            OpenCodeWireProtocol::AnthropicMessages => format!("{base}/anthropic/v1/messages"),
            OpenCodeWireProtocol::GeminiGenerateContent => {
                format!("{base}/google/v1beta/models/{clean_gemini_model}:generateContent")
            }
            OpenCodeWireProtocol::OpenAiResponses => format!("{base}/openai/v1/responses"),
        }
    } else {
        match protocol {
            OpenCodeWireProtocol::OpenAiChatCompletions => {
                let base = base_urls.opencode_zen.trim_end_matches('/');
                format!("{base}/chat/completions")
            }
            OpenCodeWireProtocol::AnthropicMessages => {
                let base = base_urls.opencode_inference.trim_end_matches('/');
                format!("{base}/anthropic/v1/messages")
            }
            OpenCodeWireProtocol::GeminiGenerateContent => {
                let base = base_urls.opencode_inference.trim_end_matches('/');
                format!("{base}/google/v1beta/models/{clean_gemini_model}:generateContent")
            }
            OpenCodeWireProtocol::OpenAiResponses => {
                let base = base_urls.opencode_inference.trim_end_matches('/');
                format!("{base}/openai/v1/responses")
            }
        }
    };
    Ok(OpenCodeRoute {
        is_go,
        raw_model,
        cache_key,
        protocol,
        url,
    })
}

async fn fetch_opencode_models_with_client(
    http: &Client,
    url: &str,
    api_key: Option<&str>,
    is_go: bool,
    timeout: Option<Duration>,
) -> Option<OpenCodeCatalog> {
    let mut req = http.get(url);
    if let Some(t) = timeout {
        req = req.timeout(t);
    }
    if let Some(key) = api_key.map(str::trim).filter(|k| !k.is_empty()) {
        req = req.bearer_auth(key);
    }
    let resp = req.send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let val = resp.json::<Value>().await.ok()?;
    parse_opencode_models(&val, is_go)
}

/// Resolves an OpenCode route using the provided protocol cache, lazily fetching the matching
/// `/models` (Zen) or `/v1/models` (Go) catalog once on cache miss before falling back to
/// `infer_opencode_protocol`.
pub(crate) async fn resolve_opencode_route_with_cache(
    http: &Client,
    model: &str,
    base_urls: &AiApiBaseUrls,
    api_key: Option<&str>,
    cache: &OpenCodeProtocolCache,
) -> Result<OpenCodeRoute, String> {
    let (is_go, _, cache_key) = parse_opencode_model(model)?;
    let mut cached = cached_opencode_protocol_in_cache(cache, &cache_key);
    if cached.is_none() {
        let (catalog_url, prefix) = if is_go {
            (
                format!("{}/v1/models", base_urls.opencode_go.trim_end_matches('/')),
                "opencode-go/",
            )
        } else {
            (
                format!("{}/models", base_urls.opencode_zen.trim_end_matches('/')),
                "opencode/",
            )
        };
        if let Some(catalog) = fetch_opencode_models_with_client(
            http,
            &catalog_url,
            api_key,
            is_go,
            Some(Duration::from_secs(10)),
        )
        .await
        {
            update_opencode_protocols_in_cache(cache, prefix, catalog.protocols);
            cached = cached_opencode_protocol_in_cache(cache, &cache_key);
        }
    }
    resolve_opencode_route(model, base_urls, cached)
}

#[derive(Debug, Clone)]
pub struct AiApiBaseUrls {
    pub opencode_zen: String,
    pub opencode_go: String,
    pub opencode_inference: String,
    pub anthropic: String,
    pub openai: String,
    pub gemini: String,
    pub openrouter: String,
}

impl Default for AiApiBaseUrls {
    fn default() -> Self {
        Self {
            opencode_zen: OPENCODE_ZEN_BASE_URL.to_string(),
            opencode_go: OPENCODE_GO_BASE_URL.to_string(),
            opencode_inference: OPENCODE_INFERENCE_BASE_URL.to_string(),
            anthropic: ANTHROPIC_API_BASE_URL.to_string(),
            openai: OPENAI_API_BASE_URL.to_string(),
            gemini: GEMINI_API_BASE_URL.to_string(),
            openrouter: OPENROUTER_API_BASE_URL.to_string(),
        }
    }
}

pub struct AiProviderRegistry {
    http: Client,
    base_urls: AiApiBaseUrls,
    opencode_protocols: OpenCodeProtocolCache,
}

impl AiProviderRegistry {
    pub fn new(_opencode_home: PathBuf, _default_model: String, _simulate_mode: bool) -> Self {
        Self::build(AiApiBaseUrls::default(), shared_opencode_protocol_cache())
    }

    pub fn with_base_urls(
        _opencode_home: PathBuf,
        _default_model: String,
        _simulate_mode: bool,
        base_urls: AiApiBaseUrls,
    ) -> Self {
        Self::build(base_urls, Arc::new(RwLock::new(HashMap::new())))
    }

    fn build(base_urls: AiApiBaseUrls, opencode_protocols: OpenCodeProtocolCache) -> Self {
        let http = Client::builder()
            .timeout(Duration::from_secs(45))
            .user_agent("Recompilerr/1.0 (+https://github.com/jazacar/recompilerr)")
            .build()
            .unwrap_or_else(|_| Client::new());
        Self {
            http,
            base_urls,
            opencode_protocols,
        }
    }

    pub(crate) fn base_urls(&self) -> &AiApiBaseUrls {
        &self.base_urls
    }

    pub(crate) fn opencode_protocol_cache(&self) -> OpenCodeProtocolCache {
        Arc::clone(&self.opencode_protocols)
    }

    fn update_opencode_protocols(
        &self,
        prefix: &str,
        entries: Vec<(String, OpenCodeWireProtocol)>,
    ) {
        update_opencode_protocols_in_cache(&self.opencode_protocols, prefix, entries);
    }

    pub async fn detect_binary(binary: &str) -> bool {
        match tokio::time::timeout(
            Duration::from_secs(3),
            Command::new(binary).arg("--version").output(),
        )
        .await
        {
            Ok(Ok(out)) => out.status.success(),
            _ => false,
        }
    }

    pub async fn list_providers_info(&self) -> Vec<AiProviderInfo> {
        let (has_opencode, has_claude, has_codex, has_agy) = tokio::join!(
            Self::detect_binary("opencode"),
            Self::detect_binary("claude"),
            Self::detect_binary("codex"),
            Self::detect_binary("agy"),
        );

        AiProviderId::ALL
            .into_iter()
            .map(|id| {
                let cli_detected = match id {
                    AiProviderId::Opencode => has_opencode,
                    AiProviderId::Claude => has_claude,
                    AiProviderId::Openai => has_codex,
                    AiProviderId::Antigravity => has_agy,
                    AiProviderId::Openrouter => has_opencode || has_codex,
                };
                AiProviderInfo {
                    id,
                    name: id.display_name().to_string(),
                    supported_transports: vec![AiTransportMode::Cli, AiTransportMode::Api],
                    default_transport: id.default_transport(),
                    default_model: id.default_model().to_string(),
                    cli_binary: id.cli_binary().map(String::from),
                    cli_detected,
                    requires_api_key_in_api_mode: true,
                    supports_usage_quota: id.supports_usage_quota(),
                    has_subscription_tos_warning: id.has_subscription_tos_warning(),
                }
            })
            .collect()
    }

    pub fn curated_models(provider: AiProviderId) -> Vec<String> {
        match provider {
            AiProviderId::Opencode => opencode_curated_models(),
            AiProviderId::Claude => vec![
                "claude-sonnet-4-5",
                "claude-opus-4-1",
                "claude-haiku-4-5",
                "claude-3-7-sonnet-latest",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
            AiProviderId::Openai => vec![
                "gpt-5.2-codex",
                "gpt-5",
                "gpt-5-mini",
                "o4-mini",
                "gpt-4.1",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
            AiProviderId::Antigravity => vec![
                "gemini-2.5-pro",
                "gemini-2.5-flash",
                "gemini-2.0-flash",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
            AiProviderId::Openrouter => vec![
                "anthropic/claude-sonnet-4.5",
                "openai/gpt-5",
                "google/gemini-2.5-pro",
                "deepseek/deepseek-r1",
                "qwen/qwen3-coder",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
        }
    }

    pub async fn list_models(&self, cfg: &AiRuntimeConfig) -> (Vec<String>, String) {
        if cfg.simulate_mode {
            return (Self::curated_models(cfg.provider), "simulated".to_string());
        }

        match (cfg.provider, cfg.transport) {
            (AiProviderId::Opencode, AiTransportMode::Cli) => {
                use crate::engine::ai::ai_provider::AiProvider;
                let provider = OpenCodeProvider::with_config(
                    cfg.agent_home_dir.clone(),
                    cfg.model.clone(),
                    cfg.simulate_mode,
                );
                provider.list_models(cfg.api_key.as_deref()).await
            }
            (AiProviderId::Opencode, AiTransportMode::Api) => {
                let zen_url =
                    format!("{}/models", self.base_urls.opencode_zen.trim_end_matches('/'));
                let go_url =
                    format!("{}/v1/models", self.base_urls.opencode_go.trim_end_matches('/'));
                let (zen_res, go_res) = tokio::join!(
                    self.fetch_opencode_models(&zen_url, cfg.api_key.as_deref(), false),
                    self.fetch_opencode_models(&go_url, cfg.api_key.as_deref(), true),
                );
                let mut models = Vec::new();
                if let Some(zen) = zen_res {
                    self.update_opencode_protocols("opencode/", zen.protocols);
                    models.extend(zen.models);
                }
                if let Some(go) = go_res {
                    self.update_opencode_protocols("opencode-go/", go.protocols);
                    models.extend(go.models);
                }
                models.sort();
                models.dedup();
                if !models.is_empty() {
                    return (models, "api".to_string());
                }
                (Self::curated_models(AiProviderId::Opencode), "fallback".to_string())
            }
            (AiProviderId::Claude, AiTransportMode::Api) => {
                if let Some(key) = cfg.api_key.as_deref().filter(|k| !k.trim().is_empty()) {
                    if let Ok(resp) = self
                        .http
                        .get(format!("{}/models", self.base_urls.anthropic.trim_end_matches('/')))
                        .header("x-api-key", key.trim())
                        .header("anthropic-version", "2023-06-01")
                        .send()
                        .await
                    {
                        if resp.status().is_success() {
                            if let Ok(val) = resp.json::<Value>().await {
                                let models: Vec<String> = val
                                    .get("data")
                                    .and_then(|d| d.as_array())
                                    .map(|arr| {
                                        arr.iter()
                                            .filter_map(|m| m.get("id").and_then(|v| v.as_str()))
                                            .map(String::from)
                                            .collect()
                                    })
                                    .unwrap_or_default();
                                if !models.is_empty() {
                                    return (models, "api".to_string());
                                }
                            }
                        }
                    }
                }
                (Self::curated_models(AiProviderId::Claude), "fallback".to_string())
            }
            (AiProviderId::Openai, AiTransportMode::Api) => {
                if let Some(models) = self
                    .fetch_openai_compat_models(
                        &format!("{}/models", self.base_urls.openai.trim_end_matches('/')),
                        cfg.api_key.as_deref(),
                        Some(|id: &str| {
                            let low = id.to_ascii_lowercase();
                            (low.starts_with("gpt-")
                                || low.starts_with("o1")
                                || low.starts_with("o3")
                                || low.starts_with("o4")
                                || low.contains("codex"))
                                && !low.contains("realtime")
                                && !low.contains("audio")
                                && !low.contains("transcribe")
                                && !low.contains("tts")
                        }),
                    )
                    .await
                {
                    return (models, "api".to_string());
                }
                (Self::curated_models(AiProviderId::Openai), "fallback".to_string())
            }
            (AiProviderId::Antigravity, AiTransportMode::Api) => {
                if let Some(key) = cfg.api_key.as_deref().filter(|k| !k.trim().is_empty()) {
                    if let Ok(resp) = self
                        .http
                        .get(format!("{}/models", self.base_urls.gemini.trim_end_matches('/')))
                        .header("x-goog-api-key", key.trim())
                        .send()
                        .await
                    {
                        if resp.status().is_success() {
                            if let Ok(val) = resp.json::<Value>().await {
                                let models: Vec<String> = val
                                    .get("models")
                                    .and_then(|d| d.as_array())
                                    .map(|arr| {
                                        arr.iter()
                                            .filter_map(|m| m.get("name").and_then(|v| v.as_str()))
                                            .map(|n| n.trim_start_matches("models/").to_string())
                                            .filter(|n| n.starts_with("gemini-"))
                                            .take(30)
                                            .collect()
                                    })
                                    .unwrap_or_default();
                                if !models.is_empty() {
                                    return (models, "api".to_string());
                                }
                            }
                        }
                    }
                }
                (Self::curated_models(AiProviderId::Antigravity), "fallback".to_string())
            }
            (AiProviderId::Openrouter, AiTransportMode::Api) => {
                if let Some(models) = self
                    .fetch_openrouter_models(
                        &format!("{}/models", self.base_urls.openrouter.trim_end_matches('/')),
                        cfg.api_key.as_deref(),
                    )
                    .await
                {
                    return (models, "api".to_string());
                }
                (Self::curated_models(AiProviderId::Openrouter), "fallback".to_string())
            }
            (provider, AiTransportMode::Cli) => {
                (Self::curated_models(provider), "curated".to_string())
            }
        }
    }

    async fn fetch_openai_compat_models(
        &self,
        url: &str,
        api_key: Option<&str>,
        filter: Option<fn(&str) -> bool>,
    ) -> Option<Vec<String>> {
        let mut req = self.http.get(url);
        if let Some(key) = api_key.map(str::trim).filter(|k| !k.is_empty()) {
            req = req.bearer_auth(key);
        }
        let resp = req.send().await.ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let val = resp.json::<Value>().await.ok()?;
        let mut models: Vec<String> = val
            .get("data")
            .and_then(|d| d.as_array())?
            .iter()
            .filter_map(|m| m.get("id").and_then(|v| v.as_str()))
            .filter(|id| filter.is_none_or(|f| f(id)))
            .map(String::from)
            .collect();
        models.sort();
        if models.is_empty() {
            None
        } else {
            Some(models)
        }
    }

    async fn fetch_opencode_models(
        &self,
        url: &str,
        api_key: Option<&str>,
        is_go: bool,
    ) -> Option<OpenCodeCatalog> {
        fetch_opencode_models_with_client(&self.http, url, api_key, is_go, None).await
    }

    async fn fetch_openrouter_models(
        &self,
        url: &str,
        api_key: Option<&str>,
    ) -> Option<Vec<String>> {
        let mut req = self.http.get(url);
        if let Some(key) = api_key.map(str::trim).filter(|k| !k.is_empty()) {
            req = req.bearer_auth(key);
        }
        let resp = req.send().await.ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let val = resp.json::<Value>().await.ok()?;
        parse_openrouter_models(&val)
    }

    pub async fn get_usage(&self, cfg: &AiRuntimeConfig) -> AiUsageResponse {
        let fetched_at = Utc::now().to_rfc3339();
        match cfg.provider {
            AiProviderId::Opencode => {
                use crate::engine::ai::ai_provider::AiProvider;
                let provider = OpenCodeProvider::with_config(
                    cfg.agent_home_dir.clone(),
                    cfg.model.clone(),
                    cfg.simulate_mode,
                );
                let oc = provider.get_usage(cfg.api_key.as_deref()).await;
                AiUsageResponse::from_opencode(oc, cfg.transport)
            }
            AiProviderId::Openrouter => {
                if cfg.simulate_mode {
                    return AiUsageResponse {
                        provider: AiProviderId::Openrouter,
                        transport: cfg.transport,
                        quota_available: true,
                        quota_source: "simulated".to_string(),
                        quota_message: None,
                        rolling_5h: None,
                        weekly: None,
                        monthly: None,
                        key_usage_usd: Some(2.45),
                        key_limit_usd: Some(20.0),
                        key_remaining_usd: Some(17.55),
                        local_stats: None,
                        fetched_at,
                    };
                }
                let Some(key) = cfg.api_key.as_deref().map(str::trim).filter(|k| !k.is_empty()) else {
                    return AiUsageResponse {
                        provider: AiProviderId::Openrouter,
                        transport: cfg.transport,
                        quota_available: false,
                        quota_source: "unavailable".to_string(),
                        quota_message: Some(
                            "Configure an OpenRouter API key (sk-or-v1-...) to inspect key spend and remaining credit limit."
                                .to_string(),
                        ),
                        rolling_5h: None,
                        weekly: None,
                        monthly: None,
                        key_usage_usd: None,
                        key_limit_usd: None,
                        key_remaining_usd: None,
                        local_stats: None,
                        fetched_at,
                    };
                };
                match self
                    .http
                    .get(format!("{}/key", self.base_urls.openrouter.trim_end_matches('/')))
                    .bearer_auth(key)
                    .send()
                    .await
                {
                    Ok(resp) if resp.status().is_success() => {
                        if let Ok(val) = resp.json::<Value>().await {
                            let data = val.get("data").unwrap_or(&val);
                            let usage = data.get("usage").and_then(|v| v.as_f64());
                            let limit = data.get("limit").and_then(|v| v.as_f64());
                            let remaining = data
                                .get("limit_remaining")
                                .and_then(|v| v.as_f64())
                                .or_else(|| match (limit, usage) {
                                    (Some(l), Some(u)) => Some((l - u).max(0.0)),
                                    _ => None,
                                });
                            return AiUsageResponse {
                                provider: AiProviderId::Openrouter,
                                transport: cfg.transport,
                                quota_available: true,
                                quota_source: "openrouter-key".to_string(),
                                quota_message: None,
                                rolling_5h: None,
                                weekly: None,
                                monthly: None,
                                key_usage_usd: usage,
                                key_limit_usd: limit,
                                key_remaining_usd: remaining,
                                local_stats: None,
                                fetched_at,
                            };
                        }
                        AiUsageResponse {
                            provider: AiProviderId::Openrouter,
                            transport: cfg.transport,
                            quota_available: false,
                            quota_source: "unavailable".to_string(),
                            quota_message: Some("Unexpected response from OpenRouter /api/v1/key.".to_string()),
                            rolling_5h: None,
                            weekly: None,
                            monthly: None,
                            key_usage_usd: None,
                            key_limit_usd: None,
                            key_remaining_usd: None,
                            local_stats: None,
                            fetched_at,
                        }
                    }
                    Ok(resp) => AiUsageResponse {
                        provider: AiProviderId::Openrouter,
                        transport: cfg.transport,
                        quota_available: false,
                        quota_source: "unavailable".to_string(),
                        quota_message: Some(format!(
                            "OpenRouter key API returned HTTP {}.",
                            resp.status().as_u16()
                        )),
                        rolling_5h: None,
                        weekly: None,
                        monthly: None,
                        key_usage_usd: None,
                        key_limit_usd: None,
                        key_remaining_usd: None,
                        local_stats: None,
                        fetched_at,
                    },
                    Err(err) => AiUsageResponse {
                        provider: AiProviderId::Openrouter,
                        transport: cfg.transport,
                        quota_available: false,
                        quota_source: "unavailable".to_string(),
                        quota_message: Some(format!("Network error querying OpenRouter: {}", err)),
                        rolling_5h: None,
                        weekly: None,
                        monthly: None,
                        key_usage_usd: None,
                        key_limit_usd: None,
                        key_remaining_usd: None,
                        local_stats: None,
                        fetched_at,
                    },
                }
            }
            other => AiUsageResponse {
                provider: other,
                transport: cfg.transport,
                quota_available: false,
                quota_source: "unavailable".to_string(),
                quota_message: Some(format!(
                    "{} does not expose a key-scoped remote quota endpoint. Monitor usage and spend limits directly in the provider developer console.",
                    other.display_name()
                )),
                rolling_5h: None,
                weekly: None,
                monthly: None,
                key_usage_usd: None,
                key_limit_usd: None,
                key_remaining_usd: None,
                local_stats: None,
                fetched_at,
            },
        }
    }

    pub async fn test_connection(&self, cfg: &AiRuntimeConfig) -> AiConnectionTest {
        let start = Instant::now();
        let cli_detected = match cfg.provider.cli_binary() {
            Some(bin) => Self::detect_binary(bin).await,
            None => false,
        };

        if let Err(coded) = validate_api_key_safety(cfg.provider, cfg.transport, cfg.api_key.as_deref()) {
            return AiConnectionTest {
                ok: false,
                latency_ms: start.elapsed().as_millis() as u64,
                message: coded.message,
                cli_detected,
                provider: cfg.provider,
                transport: cfg.transport,
            };
        }

        if cfg.transport == AiTransportMode::Api {
            let key = cfg.api_key.as_deref().map(str::trim).unwrap_or("");
            if key.is_empty() {
                return AiConnectionTest {
                    ok: false,
                    latency_ms: start.elapsed().as_millis() as u64,
                    message: format!(
                        "Direct API mode for {} requires an official pay-as-you-go API key.",
                        cfg.provider.display_name()
                    ),
                    cli_detected,
                    provider: cfg.provider,
                    transport: cfg.transport,
                };
            }
        }

        if cfg.simulate_mode {
            return AiConnectionTest {
                ok: true,
                latency_ms: start.elapsed().as_millis().max(12) as u64,
                message: format!(
                    "{} ({} mode) verified with model {} (simulate mode).",
                    cfg.provider.display_name(),
                    cfg.transport.as_str(),
                    cfg.model
                ),
                cli_detected,
                provider: cfg.provider,
                transport: cfg.transport,
            };
        }

        if cfg.transport == AiTransportMode::Cli && !cli_detected {
            return AiConnectionTest {
                ok: false,
                latency_ms: start.elapsed().as_millis() as u64,
                message: format!(
                    "The official `{}` CLI binary is not installed on the server. Install or mount it, or switch to Direct API mode.",
                    cfg.provider.cli_binary().unwrap_or("cli")
                ),
                cli_detected: false,
                provider: cfg.provider,
                transport: cfg.transport,
            };
        }

        match self
            .run_text_completion(cfg, "Reply with ONLY valid JSON: {\"ok\": true}", 45)
            .await
        {
            Ok(_) => AiConnectionTest {
                ok: true,
                latency_ms: start.elapsed().as_millis().max(15) as u64,
                message: format!(
                    "{} ({} mode) connected and working (model {}).",
                    cfg.provider.display_name(),
                    cfg.transport.as_str(),
                    cfg.model
                ),
                cli_detected,
                provider: cfg.provider,
                transport: cfg.transport,
            },
            Err(err) => AiConnectionTest {
                ok: false,
                latency_ms: start.elapsed().as_millis() as u64,
                message: format!(
                    "{} ({} mode) rejected model {}: {}",
                    cfg.provider.display_name(),
                    cfg.transport.as_str(),
                    cfg.model,
                    err
                ),
                cli_detected,
                provider: cfg.provider,
                transport: cfg.transport,
            },
        }
    }

    pub async fn run_text_completion(
        &self,
        cfg: &AiRuntimeConfig,
        prompt: &str,
        timeout_secs: u64,
    ) -> Result<String, String> {
        validate_api_key_safety(cfg.provider, cfg.transport, cfg.api_key.as_deref())
            .map_err(|e| e.message)?;

        match cfg.transport {
            AiTransportMode::Api => self.run_api_text(cfg, prompt, timeout_secs).await,
            AiTransportMode::Cli => self.run_cli_text(cfg, prompt, timeout_secs).await,
        }
    }

    async fn run_api_text(
        &self,
        cfg: &AiRuntimeConfig,
        prompt: &str,
        timeout_secs: u64,
    ) -> Result<String, String> {
        let key = cfg
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .ok_or_else(|| {
                format!(
                    "{} Direct API mode requires an API key",
                    cfg.provider.display_name()
                )
            })?;

        let timeout = Duration::from_secs(timeout_secs);
        match cfg.provider {
            AiProviderId::Claude => {
                let url = format!("{}/messages", self.base_urls.anthropic.trim_end_matches('/'));
                self.run_anthropic_text(&url, &cfg.model, key, prompt, timeout, "Anthropic", &[])
                    .await
            }
            AiProviderId::Antigravity => {
                let model = cfg.model.trim_start_matches("models/");
                let url = format!(
                    "{}/models/{}:generateContent",
                    self.base_urls.gemini.trim_end_matches('/'),
                    model
                );
                self.run_gemini_text(&url, key, prompt, timeout, "Gemini", &[])
                    .await
            }
            AiProviderId::Opencode => {
                let route = resolve_opencode_route_with_cache(
                    &self.http,
                    &cfg.model,
                    &self.base_urls,
                    Some(key),
                    &self.opencode_protocols,
                )
                .await?;
                let session_id = new_opencode_session_id();
                let extra_headers = [("x-opencode-session", session_id.as_str())];
                match route.protocol {
                    OpenCodeWireProtocol::OpenAiChatCompletions => {
                        self.run_openai_chat_text(
                            &route.url,
                            &route.raw_model,
                            key,
                            prompt,
                            timeout,
                            "OpenCode",
                            &extra_headers,
                        )
                        .await
                    }
                    OpenCodeWireProtocol::AnthropicMessages => {
                        self.run_anthropic_text(
                            &route.url,
                            &route.raw_model,
                            key,
                            prompt,
                            timeout,
                            "OpenCode",
                            &extra_headers,
                        )
                        .await
                    }
                    OpenCodeWireProtocol::GeminiGenerateContent => {
                        self.run_gemini_text(
                            &route.url,
                            key,
                            prompt,
                            timeout,
                            "OpenCode",
                            &extra_headers,
                        )
                        .await
                    }
                    OpenCodeWireProtocol::OpenAiResponses => {
                        self.run_openai_responses_text(
                            &route.url,
                            &route.raw_model,
                            key,
                            prompt,
                            timeout,
                            "OpenCode",
                            &extra_headers,
                        )
                        .await
                    }
                }
            }
            AiProviderId::Openai | AiProviderId::Openrouter => {
                let base = match cfg.provider {
                    AiProviderId::Openai => self.base_urls.openai.trim_end_matches('/'),
                    AiProviderId::Openrouter => self.base_urls.openrouter.trim_end_matches('/'),
                    _ => unreachable!(),
                };
                let url = format!("{}/chat/completions", base);
                let extra_headers: &[(&str, &str)] = if cfg.provider == AiProviderId::Openrouter {
                    &[
                        ("HTTP-Referer", "https://github.com/jazacar/recompilerr"),
                        ("X-Title", "Recompilerr"),
                    ]
                } else {
                    &[]
                };
                self.run_openai_chat_text(
                    &url,
                    &cfg.model,
                    key,
                    prompt,
                    timeout,
                    cfg.provider.display_name(),
                    extra_headers,
                )
                .await
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_anthropic_text(
        &self,
        url: &str,
        model: &str,
        key: &str,
        prompt: &str,
        timeout: Duration,
        label: &str,
        extra_headers: &[(&str, &str)],
    ) -> Result<String, String> {
        let body = json!({
            "model": model,
            "max_tokens": 1024,
            "messages": [{ "role": "user", "content": prompt }]
        });
        let mut req = self
            .http
            .post(url)
            .timeout(timeout)
            .header("x-api-key", key)
            .header("anthropic-version", "2023-06-01")
            .json(&body);
        for (name, value) in extra_headers {
            req = req.header(*name, *value);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| format!("{} API request failed: {}", label, e))?;
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(format!("{} API HTTP {}: {}", label, status.as_u16(), text));
        }
        let val: Value =
            serde_json::from_str(&text).map_err(|e| format!("invalid JSON: {}", e))?;
        let out = val
            .get("content")
            .and_then(|c| c.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|b| b.get("text").and_then(|t| t.as_str()))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        if out.trim().is_empty() {
            Err(format!("{} API returned empty content", label))
        } else {
            Ok(out)
        }
    }

    async fn run_gemini_text(
        &self,
        url: &str,
        key: &str,
        prompt: &str,
        timeout: Duration,
        label: &str,
        extra_headers: &[(&str, &str)],
    ) -> Result<String, String> {
        let body = json!({
            "contents": [{ "parts": [{ "text": prompt }] }]
        });
        let mut req = self
            .http
            .post(url)
            .timeout(timeout)
            .header("x-goog-api-key", key)
            .json(&body);
        for (name, value) in extra_headers {
            req = req.header(*name, *value);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| format!("{} API request failed: {}", label, e))?;
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(format!("{} API HTTP {}: {}", label, status.as_u16(), text));
        }
        let val: Value =
            serde_json::from_str(&text).map_err(|e| format!("invalid JSON: {}", e))?;
        let out = val
            .pointer("/candidates/0/content/parts")
            .and_then(|p| p.as_array())
            .map(|parts| {
                parts
                    .iter()
                    .filter_map(|p| p.get("text").and_then(|t| t.as_str()))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        if out.trim().is_empty() {
            Err(format!("{} API returned empty content", label))
        } else {
            Ok(out)
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_openai_chat_text(
        &self,
        url: &str,
        model: &str,
        key: &str,
        prompt: &str,
        timeout: Duration,
        label: &str,
        extra_headers: &[(&str, &str)],
    ) -> Result<String, String> {
        let body = json!({
            "model": model,
            "messages": [{ "role": "user", "content": prompt }],
            "temperature": 0.1
        });
        let mut req = self.http.post(url).timeout(timeout).bearer_auth(key).json(&body);
        for (name, value) in extra_headers {
            req = req.header(*name, *value);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| format!("{} API request failed: {}", label, e))?;
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(format!("{} API HTTP {}: {}", label, status.as_u16(), text));
        }
        let val: Value =
            serde_json::from_str(&text).map_err(|e| format!("invalid JSON: {}", e))?;
        let out = val
            .pointer("/choices/0/message/content")
            .and_then(|c| c.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if out.is_empty() {
            Err(format!("{} API returned empty content", label))
        } else {
            Ok(out)
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_openai_responses_text(
        &self,
        url: &str,
        model: &str,
        key: &str,
        prompt: &str,
        timeout: Duration,
        label: &str,
        extra_headers: &[(&str, &str)],
    ) -> Result<String, String> {
        let body = json!({
            "model": model,
            "input": prompt
        });
        let mut req = self.http.post(url).timeout(timeout).bearer_auth(key).json(&body);
        for (name, value) in extra_headers {
            req = req.header(*name, *value);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| format!("{} API request failed: {}", label, e))?;
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(format!("{} API HTTP {}: {}", label, status.as_u16(), text));
        }
        let val: Value =
            serde_json::from_str(&text).map_err(|e| format!("invalid JSON: {}", e))?;
        let out = extract_responses_text(&val);
        if out.is_empty() {
            Err(format!("{} API returned empty content", label))
        } else {
            Ok(out)
        }
    }

    async fn run_cli_text(
        &self,
        cfg: &AiRuntimeConfig,
        prompt: &str,
        timeout_secs: u64,
    ) -> Result<String, String> {
        let bin = cfg
            .provider
            .cli_binary()
            .ok_or_else(|| format!("{} does not have a CLI binary", cfg.provider.display_name()))?;
        if !Self::detect_binary(bin).await {
            return Err(format!("`{}` CLI binary not found in PATH", bin));
        }

        let mut cmd = Command::new(bin);
        cmd.kill_on_drop(true);
        apply_isolated_cli_env(&mut cmd, cfg.provider, &cfg.agent_home_dir, cfg.api_key.as_deref());

        match cfg.provider {
            AiProviderId::Opencode | AiProviderId::Openrouter => {
                cmd.args(["run", "--standalone", "--auto", "--model", &cfg.model]);
            }
            AiProviderId::Claude => {
                cmd.args(["-p", "--model", &cfg.model]);
                if cfg.api_key.as_deref().is_some_and(|k| !k.trim().is_empty()) {
                    cmd.arg("--bare");
                }
            }
            AiProviderId::Openai => {
                cmd.args(["exec", "--model", &cfg.model, "-"]);
            }
            AiProviderId::Antigravity => {
                // `-p` needs the prompt as its value. Without it, `agy` reads its standard input
                cmd.args(["--model", &cfg.model]);
            }
        }

        let output = output_with_prompt(&mut cmd, prompt);
        match tokio::time::timeout(Duration::from_secs(timeout_secs), output).await {
            Ok(Ok(out)) if out.status.success() => {
                let stdout = command_text(&out.stdout);
                if stdout.is_empty() {
                    Err(format!("`{}` returned empty output", bin))
                } else {
                    Ok(stdout)
                }
            }
            Ok(Ok(out)) => {
                let stderr = command_text(&out.stderr);
                let stdout = command_text(&out.stdout);
                let detail = if !stderr.is_empty() { stderr } else { stdout };
                app_logger::warn("AiProviderRegistry::run_cli_text", &format!("{} failed: {}", bin, detail));
                Err(detail)
            }
            Ok(Err(e)) => Err(format!("failed to spawn `{}`: {}", bin, e)),
            Err(_) => Err(format!("`{}` timed out after {}s", bin, timeout_secs)),
        }
    }
}

pub fn parse_opencode_protocol_name(raw: &str) -> Option<OpenCodeWireProtocol> {
    let norm = raw.trim().to_ascii_lowercase().replace('_', "-");
    match norm.as_str() {
        "chat-completions"
        | "openai-chat"
        | "openai-chat-completions"
        | "openai"
        | "chat/completions"
        | "openai/chat/completions" => Some(OpenCodeWireProtocol::OpenAiChatCompletions),
        "messages" | "anthropic-messages" | "anthropic" | "anthropic/messages" => {
            Some(OpenCodeWireProtocol::AnthropicMessages)
        }
        "generate-content"
        | "google-generate-content"
        | "google"
        | "gemini"
        | "generatecontent"
        | "google/generatecontent" => Some(OpenCodeWireProtocol::GeminiGenerateContent),
        "responses" | "openai-responses" | "openai/responses" => {
            Some(OpenCodeWireProtocol::OpenAiResponses)
        }
        _ => None,
    }
}

pub fn select_opencode_protocol(entry: &Value) -> Option<OpenCodeWireProtocol> {
    let recommended = entry
        .get("recommended_api")
        .and_then(Value::as_str)
        .and_then(parse_opencode_protocol_name);

    let mut supported = Vec::new();
    match entry.get("api") {
        Some(Value::Object(map)) => {
            for (key, value) in map {
                if !matches!(value, Value::Bool(false) | Value::Null) {
                    if let Some(proto) = parse_opencode_protocol_name(key) {
                        if !supported.contains(&proto) {
                            supported.push(proto);
                        }
                    }
                }
            }
        }
        Some(Value::Array(items)) => {
            for item in items {
                if let Some(name) = item.as_str() {
                    if let Some(proto) = parse_opencode_protocol_name(name) {
                        if !supported.contains(&proto) {
                            supported.push(proto);
                        }
                    }
                }
            }
        }
        _ => {}
    }

    if let Some(proto) = recommended {
        if proto != OpenCodeWireProtocol::OpenAiResponses {
            return Some(proto);
        }
    }

    for preferred in [
        OpenCodeWireProtocol::OpenAiChatCompletions,
        OpenCodeWireProtocol::AnthropicMessages,
        OpenCodeWireProtocol::GeminiGenerateContent,
    ] {
        if supported.contains(&preferred) {
            return Some(preferred);
        }
    }

    recommended.or_else(|| {
        supported
            .contains(&OpenCodeWireProtocol::OpenAiResponses)
            .then_some(OpenCodeWireProtocol::OpenAiResponses)
    })
}

pub fn opencode_model_is_chat_with_tools(entry: &Value) -> bool {
    if let Some(model_type) = entry.get("type").and_then(Value::as_str) {
        if !model_type.eq_ignore_ascii_case("chat") {
            return false;
        }
    }
    entry
        .pointer("/capabilities/tools/supported")
        .and_then(Value::as_bool)
        != Some(false)
}

pub fn parse_opencode_models(val: &Value, is_go: bool) -> Option<OpenCodeCatalog> {
    let prefix = if is_go { "opencode-go/" } else { "opencode/" };
    let mut models = Vec::new();
    let mut protocols = Vec::new();

    for entry in val.get("data").and_then(Value::as_array)? {
        if !opencode_model_is_chat_with_tools(entry) {
            continue;
        }
        let Some(raw_id) = entry.get("id").and_then(Value::as_str) else {
            continue;
        };
        let stripped = raw_id
            .trim()
            .strip_prefix(prefix)
            .unwrap_or_else(|| raw_id.trim())
            .trim();
        if stripped.is_empty() {
            continue;
        }
        let prefixed = format!("{prefix}{stripped}");
        if let Some(proto) = select_opencode_protocol(entry) {
            protocols.push((prefixed.clone(), proto));
        }
        models.push(prefixed);
    }

    models.sort();
    models.dedup();
    if models.is_empty() {
        None
    } else {
        Some(OpenCodeCatalog { models, protocols })
    }
}

pub fn extract_responses_text(val: &Value) -> String {
    if let Some(text) = val.get("output_text").and_then(Value::as_str) {
        if !text.trim().is_empty() {
            return text.trim().to_string();
        }
    }
    let mut parts = Vec::new();
    if let Some(items) = val.get("output").and_then(Value::as_array) {
        for item in items {
            if item.get("type").and_then(Value::as_str) != Some("message") {
                continue;
            }
            if let Some(content) = item.get("content").and_then(Value::as_array) {
                for block in content {
                    if matches!(
                        block.get("type").and_then(Value::as_str),
                        Some("output_text") | Some("text")
                    ) {
                        if let Some(t) = block.get("text").and_then(Value::as_str) {
                            if !t.is_empty() {
                                parts.push(t);
                            }
                        }
                    }
                }
            }
        }
    }
    parts.join("\n").trim().to_string()
}

/// Keeps models that explicitly advertise `"tools"` support, or omit `supported_parameters`
/// (preserving compatibility with minimal responses/fixtures). Models with an explicit array
/// lacking `"tools"` are excluded because the Direct API build agent sends tool definitions
/// with `tool_choice: "auto"`.
fn openrouter_model_supports_tools(entry: &Value) -> bool {
    match entry.get("supported_parameters").and_then(Value::as_array) {
        Some(params) => params.iter().any(|p| p.as_str() == Some("tools")),
        None => true,
    }
}

fn parse_openrouter_models(val: &Value) -> Option<Vec<String>> {
    let mut models: Vec<String> = val
        .get("data")
        .and_then(Value::as_array)?
        .iter()
        .filter(|entry| openrouter_model_supports_tools(entry))
        .filter_map(|entry| entry.get("id").and_then(Value::as_str))
        .map(String::from)
        .collect();
    models.sort();
    models.dedup();
    if models.is_empty() {
        None
    } else {
        Some(models)
    }
}

/// Applies isolated XDG directories and provider-specific API key environment variables
/// without ever reading or scraping vendor CLI credential stores.
pub fn apply_isolated_cli_env(
    cmd: &mut Command,
    provider: AiProviderId,
    agent_home: &Path,
    api_key: Option<&str>,
) {
    let data = agent_home.join("data");
    let config = agent_home.join("config");
    let cache = agent_home.join("cache");
    let state = agent_home.join("state");
    let _ = std::fs::create_dir_all(&data);
    let _ = std::fs::create_dir_all(&config);
    let _ = std::fs::create_dir_all(&cache);
    let _ = std::fs::create_dir_all(&state);

    // Only override XDG dirs when an API key is supplied or for OpenCode (so pre-authenticated
    // official personal sessions for `claude`/`codex`/`agy` keep working when no API key is set).
    let has_key = api_key.map(str::trim).filter(|k| !k.is_empty());
    if provider == AiProviderId::Opencode || provider == AiProviderId::Openrouter || has_key.is_some()
    {
        cmd.env("XDG_DATA_HOME", data)
            .env("XDG_CONFIG_HOME", config)
            .env("XDG_CACHE_HOME", cache)
            .env("XDG_STATE_HOME", state);
    }

    if let Some(key) = has_key {
        match provider {
            AiProviderId::Opencode => {
                cmd.env("OPENCODE_API_KEY", key)
                    .env("OPENCODE_GO_API_KEY", key);
            }
            AiProviderId::Claude => {
                cmd.env("ANTHROPIC_API_KEY", key);
            }
            AiProviderId::Openai => {
                cmd.env("OPENAI_API_KEY", key);
            }
            AiProviderId::Antigravity => {
                cmd.env("GEMINI_API_KEY", key);
            }
            AiProviderId::Openrouter => {
                cmd.env("OPENROUTER_API_KEY", key)
                    .env("OPENCODE_API_KEY", key);
            }
        }
    }
}
