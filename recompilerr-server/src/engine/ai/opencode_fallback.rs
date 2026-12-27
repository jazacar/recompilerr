//! Shared OpenCode fallback model resolution, validation, and failure classification.
//! Used by discovery, error diagnosis, local/docker builds, and isolated worker builds.

use crate::data::model::app_settings::{DEFAULT_OPENCODE_FALLBACK_MODEL, DEFAULT_OPENCODE_MODEL};

pub const FALLBACK_AUTO: &str = "auto";
pub const FALLBACK_NONE: &str = "none";
pub const DEFAULT_FALLBACK_PRIMARY_ALT: &str = "opencode-go/deepseek-v4.1-flash";
pub const DEFAULT_FALLBACK_GENERAL: &str = DEFAULT_OPENCODE_MODEL;
const MAX_MODEL_ID_LEN: usize = 120;

/// Validates an OpenCode model identifier in `provider/model` format.
/// Nested model IDs such as `openrouter/anthropic/claude-sonnet-4.5` are allowed.
pub fn is_valid_opencode_model_id(value: &str) -> bool {
    if value.is_empty()
        || value.len() > MAX_MODEL_ID_LEN
        || value.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return false;
    }
    let Some((provider, model)) = value.split_once('/') else {
        return false;
    };
    !provider.is_empty() && !model.is_empty() && !model.starts_with('/') && !model.ends_with('/')
}

/// Normalizes and validates an `opencode_fallback_model` setting value.
/// - `""` or `"auto"` (case-insensitive) -> `"auto"`
/// - `"none"` (case-insensitive) -> `"none"`
/// - Trimmed `provider/model` identifier without spaces or control characters (matching
///   `opencode_model` validation) -> kept as-is
/// - Blank whitespace-only strings or invalid identifiers -> `Err`
pub fn normalize_fallback_setting(raw: &str) -> Result<String, &'static str> {
    if raw.is_empty() {
        return Ok(FALLBACK_AUTO.to_string());
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("opencode_fallback_model cannot be blank whitespace");
    }
    if trimmed.eq_ignore_ascii_case(FALLBACK_AUTO) {
        return Ok(FALLBACK_AUTO.to_string());
    }
    if trimmed.eq_ignore_ascii_case(FALLBACK_NONE) {
        return Ok(FALLBACK_NONE.to_string());
    }
    if !is_valid_opencode_model_id(trimmed) {
        return Err(
            "opencode_fallback_model must be \"auto\", \"none\", or a provider/model identifier without spaces",
        );
    }
    Ok(trimmed.to_string())
}

/// Resolves the fallback model to try after `main_model` fails.
/// - `"none"` -> `None` (disabled; never call another model)
/// - `"auto"` or empty -> `"opencode-go/deepseek-v4.1-flash"` when `main_model` is `"opencode/big-pickle"`, else `"opencode/big-pickle"`
/// - Any specific model -> `Some(model)`, unless it matches `main_model` (case-insensitive) -> `None`
pub fn resolve_fallback_model(main_model: &str, setting: &str) -> Option<String> {
    let main = main_model.trim();
    let trimmed = setting.trim();

    let candidate = if trimmed.eq_ignore_ascii_case(FALLBACK_NONE) {
        return None;
    } else if trimmed.is_empty() || trimmed.eq_ignore_ascii_case(FALLBACK_AUTO) {
        if main.eq_ignore_ascii_case(DEFAULT_OPENCODE_MODEL) {
            DEFAULT_FALLBACK_PRIMARY_ALT.to_string()
        } else {
            DEFAULT_FALLBACK_GENERAL.to_string()
        }
    } else {
        trimmed.to_string()
    };

    if candidate.eq_ignore_ascii_case(main) {
        None
    } else {
        Some(candidate)
    }
}

/// Returns the list of models a build job is allowed to call (used by `ModelGateway`).
/// When fallback is `"none"` or matches `main_model`, only `main_model` is returned.
pub fn allowed_job_models(main_model: &str, fallback_setting: &str) -> Vec<String> {
    let main = main_model.trim().to_string();
    let mut models = vec![main.clone()];
    if let Some(fallback) = resolve_fallback_model(&main, fallback_setting) {
        models.push(fallback);
    }
    models
}

/// Resolves the effective fallback setting from persisted settings and server config.
pub fn effective_fallback_setting<'a>(saved: &'a str, config_default: &'a str) -> &'a str {
    let trimmed = saved.trim();
    if !trimmed.is_empty() {
        trimmed
    } else {
        let cfg = config_default.trim();
        if !cfg.is_empty() {
            cfg
        } else {
            DEFAULT_OPENCODE_FALLBACK_MODEL
        }
    }
}

/// Formats the log line recorded when switching from the primary model to the fallback model.
pub fn format_fallback_log(primary_model: &str, fallback_model: &str, reason: &str) -> String {
    format!(
        "[OpenCode] Model '{}' failed ({}); retrying with fallback model '{}'.",
        primary_model, reason, fallback_model
    )
}

/// Classifies an OpenCode error string to decide whether retrying with the fallback model is appropriate.
/// Returns `Some(reason)` ONLY for quota/rate-limit, authentication/API-key, missing/invalid model,
/// or provider/service errors. Returns `None` for project build errors, cancellations, or timeouts.
pub fn classify_fallback_reason(error_output: &str) -> Option<&'static str> {
    let low = error_output.to_ascii_lowercase();
    if low.trim().is_empty()
        || low.contains("build cancelled")
        || low.contains("incompatible:")
        || low.contains("build_blocked:")
    {
        return None;
    }

    if is_quota_or_rate_limit(&low) {
        return Some("quota or rate limit reached");
    }
    if is_auth_error(&low) {
        return Some("authentication or API key error");
    }
    if is_model_error(&low) {
        return Some("model unavailable");
    }
    if is_provider_error(&low) {
        return Some("provider error");
    }
    None
}

fn is_quota_or_rate_limit(low: &str) -> bool {
    const PHRASES: [&str; 22] = [
        "insufficient_quota",
        "insufficient quota",
        "rate limit",
        "rate_limit",
        "ratelimit",
        "too many requests",
        "limit exceeded",
        "usage limit",
        "plan limit",
        "monthly limit",
        "weekly limit",
        "spending limit",
        "billing limit",
        "insufficient credit",
        "insufficient_credit",
        "out of credit",
        "no credit",
        "credit balance",
        "credit limit",
        "credits exhausted",
        "credits remaining",
        "overloaded_error",
    ];
    let has_api_quota = low.contains("quota") && !low.contains("disk quota");
    has_api_quota || PHRASES.iter().any(|p| low.contains(p)) || has_http_status(low, "429")
}

fn is_auth_error(low: &str) -> bool {
    const PHRASES: [&str; 14] = [
        "api key",
        "api_key",
        "apikey",
        "invalid key",
        "invalid token",
        "invalid_api_key",
        "unauthorized",
        "unauthenticated",
        "authentication",
        "not authorized",
        "forbidden",
        "permission_error",
        "auth failed",
        "auth error",
    ];
    PHRASES.iter().any(|p| low.contains(p))
        || has_http_status(low, "401")
        || has_http_status(low, "403")
}

fn is_model_error(low: &str) -> bool {
    const PHRASES: [&str; 15] = [
        "model not found",
        "model_not_found",
        "modelnotfound",
        "unknown model",
        "invalid model",
        "unsupported model",
        "model unavailable",
        "model does not exist",
        "no such model",
        "model is not available",
        "model is not supported",
        "not a valid model",
        "model cannot be used",
        "this model is not the one of the build",
        "does not exist or you do not have access",
    ];
    if PHRASES.iter().any(|p| low.contains(p)) {
        return true;
    }
    (low.contains("not found") || low.contains("does not exist")) && contains_model_word(low)
}

fn is_provider_error(low: &str) -> bool {
    const PHRASES: [&str; 21] = [
        "bad gateway",
        "service unavailable",
        "gateway timeout",
        "upstream error",
        "the model service did not answer",
        "provider error",
        "provider_error",
        "providerinit",
        "provider not found",
        "unknown provider",
        "invalid provider",
        "unsupported provider",
        "provider unavailable",
        "provider failed",
        "no provider",
        "model provider",
        "ai provider",
        "provider rejected",
        "provider returned",
        "provider:",
        "service_unavailable",
    ];
    if PHRASES.iter().any(|p| low.contains(p)) {
        return true;
    }
    if low.contains("provider")
        && (low.contains("not found")
            || low.contains("failed")
            || low.contains("error")
            || low.contains("unavailable")
            || low.contains("opencode"))
    {
        return true;
    }
    has_http_status(low, "502") || has_http_status(low, "503")
}

/// Checks for the standalone word `model` without matching source/object filenames like `model.o`.
fn contains_model_word(low: &str) -> bool {
    let bytes = low.as_bytes();
    let needle = "model";
    let mut offset = 0;
    while let Some(pos) = low[offset..].find(needle) {
        let start = offset + pos;
        let end = start + needle.len();
        offset = end;

        let prev = start.checked_sub(1).map(|i| bytes[i]);
        let next = bytes.get(end).copied();
        let left_ok = prev.is_none_or(|b| !b.is_ascii_alphanumeric() && b != b'_' && b != b'/');
        let right_ok = next.is_none_or(|b| !b.is_ascii_alphanumeric() && b != b'_' && b != b'.');
        if left_ok && right_ok {
            return true;
        }
    }
    false
}

/// Matches an HTTP status code token while ignoring compiler line numbers, error codes, and quantities.
fn has_http_status(low: &str, code: &str) -> bool {
    let bytes = low.as_bytes();
    let mut offset = 0;
    while let Some(pos) = low[offset..].find(code) {
        let start = offset + pos;
        let end = start + code.len();
        offset = end;

        let prev = start.checked_sub(1).map(|i| bytes[i]);
        let next = bytes.get(end).copied();

        if prev.is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
            || next.is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
        {
            continue;
        }

        // Ignore file:line patterns like `main.cpp:401:12` or `CMakeLists.txt:503:`
        if prev == Some(b':') {
            let before_colon = start.checked_sub(2).map(|i| bytes[i]);
            if before_colon.is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_') {
                continue;
            }
        }

        let after = low[end..].trim_start();
        if after.starts_with("bytes")
            || after.starts_with("byte")
            || after.starts_with("files")
            || after.starts_with("file")
            || after.starts_with("lines")
            || after.starts_with("line")
            || after.starts_with("warnings")
            || after.starts_with("errors")
            || after.starts_with("ms")
            || after.starts_with("kb")
            || after.starts_with("mb")
            || after.starts_with("gb")
        {
            continue;
        }

        let before = low[..start].trim_end_matches(|c: char| {
            c.is_whitespace() || matches!(c, ':' | '=' | '(' | '[' | '"')
        });

        if before.ends_with("line")
            || before.ends_with("port")
            || before.ends_with("exit status")
            || before.ends_with("exit code")
        {
            continue;
        }

        let http_prefix = before.is_empty()
            || before.ends_with("http")
            || before.ends_with("http/1.0")
            || before.ends_with("http/1.1")
            || before.ends_with("http/2")
            || before.ends_with("status")
            || before.ends_with("status_code")
            || before.ends_with("statuscode")
            || before.ends_with("status code")
            || before.ends_with("code")
            || before.ends_with("error")
            || before.ends_with("returned")
            || before.ends_with("response")
            || before.ends_with("with")
            || before.ends_with("received");
        let http_suffix = after.starts_with("unauthorized")
            || after.starts_with("forbidden")
            || after.starts_with("too many")
            || after.starts_with("bad gateway")
            || after.starts_with("service unavailable")
            || after.starts_with("unavailable")
            || after.starts_with("overloaded")
            || after.starts_with("rate limit")
            || after.starts_with("quota");

        if http_prefix || http_suffix {
            return true;
        }
    }
    false
}
