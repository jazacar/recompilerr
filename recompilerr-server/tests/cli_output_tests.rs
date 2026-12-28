//! The CLIs of the other providers are found through `PATH`, so this file has only one test: changing
//! `PATH` would affect any other one of the same process.
#![cfg(unix)]

#[allow(dead_code)]
mod fakes;

use recompilerr_server::data::model::ai_provider_id::AiProviderId;
use recompilerr_server::data::model::ai_transport_mode::AiTransportMode;
use recompilerr_server::engine::ai::ai_provider_registry::AiProviderRegistry;
use recompilerr_server::engine::ai::ai_runtime_config::AiRuntimeConfig;
use tempfile::TempDir;

use fakes::fake_script::write_fake_script;

#[test]
fn the_errors_and_answers_of_a_cli_have_no_terminal_codes() {
    let tmp = TempDir::new().unwrap();
    let path = std::env::var("PATH").unwrap_or_default();
    std::env::set_var("PATH", format!("{}:{path}", tmp.path().display()));
    let config = AiRuntimeConfig {
        provider: AiProviderId::Claude,
        transport: AiTransportMode::Cli,
        model: "claude-sonnet-4-5".to_string(),
        opencode_fallback_model: "none".to_string(),
        api_key: None,
        agent_home_dir: tmp.path().join("home"),
        simulate_mode: false,
    };
    let run = |body: &str| {
        let script = format!("#!/bin/sh\n[ \"$1\" = --version ] && exit 0\n{body}\n");
        write_fake_script(&tmp.path().join("claude"), &script);
        let registry = AiProviderRegistry::new(tmp.path().join("opencode"), String::new(), false);
        tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(registry.run_text_completion(&config, "hello", 20))
    };

    let failed = run("printf '\\033[91m\\033[1mError: \\033[0mno key\\n' >&2; exit 1");
    assert_eq!(failed, Err("Error: no key".to_string()));
    let failed = run("printf '\\033[91mError: \\033[0mno key\\n'; exit 1");
    assert_eq!(failed, Err("Error: no key".to_string()));
    let answered = run("printf '\\033[1mfirst\\033[0m\\nsecond\\n'");
    assert_eq!(answered, Ok("first\nsecond".to_string()));
}
