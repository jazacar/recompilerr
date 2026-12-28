//! The output of the AI CLIs. The CLIs of the other providers are found through `PATH`, so only one test of this file runs them: changing
//! `PATH` would affect any other one of the same process.
#![cfg(unix)]

#[allow(dead_code)]
mod fakes;

use recompilerr_server::data::model::ai_provider_id::AiProviderId;
use recompilerr_server::data::model::ai_transport_mode::AiTransportMode;
use recompilerr_server::engine::ai::ai_provider::AiProvider;
use recompilerr_server::engine::ai::ai_provider_registry::AiProviderRegistry;
use recompilerr_server::engine::ai::ai_runtime_config::AiRuntimeConfig;
use recompilerr_server::engine::ai::opencode_provider::OpenCodeProvider;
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

#[tokio::test]
async fn the_models_and_statistics_of_opencode_are_read_without_terminal_codes() {
    let tmp = TempDir::new().unwrap();
    let cli = tmp.path().join("opencode");
    let script = r#"#!/bin/sh
case "$1" in
models) printf '\033[1mopencode-go/sample-model\033[0m\r\n' ;;
stats) printf '\033[2K{"sessions": \033[1m4\033[0m, "cost": 0.5}\n' ;;
esac
"#;
    write_fake_script(&cli, script);
    let provider =
        OpenCodeProvider::with_config(tmp.path().join("home"), "opencode/big-pickle".to_string(), false)
            .with_binary(cli.to_string_lossy());
    let (models, source) = provider.list_models(Some("tok_test_123456")).await;
    assert_eq!((models, source.as_str()), (vec!["opencode-go/sample-model".to_string()], "cli"));
    let stats = provider.get_usage(None).await.local_stats.unwrap();
    assert_eq!((stats.sessions, stats.cost_usd), (4, 0.5));
}
