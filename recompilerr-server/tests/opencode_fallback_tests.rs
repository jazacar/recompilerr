//! Integration tests for configurable OpenCode fallback behavior in discovery,
//! error diagnosis, and local subprocess builds.
#![cfg(unix)]

#[allow(dead_code)]
mod fakes;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::routing::get;
use axum::{Json, Router};
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::model::app_settings::AppSettings;
use recompilerr_server::data::model::console_id::ConsoleId;
use recompilerr_server::data::model::game::Game;
use recompilerr_server::data::model::job_log::JobLog;
use recompilerr_server::data::model::project_candidate::ProjectCandidate;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::data::repo::game_repository::GameRepository;
use recompilerr_server::data::repo::upstream_metadata_repository_impl::InMemoryUpstreamMetadataRepository;
use recompilerr_server::engine::ai::ai_provider::AiProvider;
use recompilerr_server::engine::ai::discovery_service::{DiscoveryFollowUp, DiscoveryService};
use recompilerr_server::engine::ai::opencode_fallback::{
    format_fallback_log, is_valid_opencode_model_id, normalize_fallback_setting,
};
use recompilerr_server::engine::ai::opencode_provider::OpenCodeProvider;
use recompilerr_server::engine::ai::upstream_enrichment::UpstreamEnrichmentService;
use recompilerr_server::engine::builder::build_log::BuildLog;
use recompilerr_server::engine::builder::build_runner::{
    start_check_prompt, system_data_prompt, BuildOutput, BuildRequest, LocalSubprocessRunner,
};
use serde_json::json;
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::sync::{broadcast, mpsc};

use fakes::fake_ai_provider::FakeAiProvider;
use fakes::fake_game_repository::FakeGameRepository;
use fakes::fake_script::write_fake_script;
use fakes::fake_settings_repository::FakeSettingsRepository;
use fakes::sample_game::sample_game;

/// Creates an executable fake `opencode` script that records every `--model` argument
/// into `calls_file` and delegates execution logic to `body`.
fn write_fake_opencode_script(dir: &Path, calls_file: &Path, body: &str) -> PathBuf {
    let script_path = dir.join("fake-opencode.sh");
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"--version\" ]; then\n\
           echo \"opencode 2.0.0-test\"\n\
           exit 0\n\
         fi\n\
         MODEL=\"\"\n\
         prev=\"\"\n\
         for arg in \"$@\"; do\n\
           if [ \"$prev\" = \"--model\" ]; then\n\
             MODEL=\"$arg\"\n\
             break\n\
           fi\n\
           prev=\"$arg\"\n\
         done\n\
         echo \"$MODEL\" >> \"{}\"\n\
         {}\n",
        calls_file.display(),
        body,
    );
    write_fake_script(&script_path, &script);
    script_path
}

fn read_called_models(calls_file: &Path) -> Vec<String> {
    std::fs::read_to_string(calls_file)
        .unwrap_or_default()
        .lines()
        .map(String::from)
        .collect()
}

/// Writes a minimal valid 64-bit x86_64 ELF file (>= 4096 bytes) so `verify_staged_portable_output` accepts it.
fn fake_elf_writer_snippet() -> &'static str {
    "printf '\\177ELF\\002\\001\\001\\000\\000\\000\\000\\000\\000\\000\\000\\000\\002\\000\\076\\000' > \"$RECOMPILERR_OUT_DIR/game\"\n\
     dd if=/dev/zero bs=4096 count=1 >> \"$RECOMPILERR_OUT_DIR/game\" 2>/dev/null\n"
}

#[tokio::test]
async fn discovery_service_passes_fallback_setting_and_records_fallback_log() {
    let tmp = TempDir::new().unwrap();
    let config = Arc::new(ServerConfig::for_temp_dir(tmp.path(), false).unwrap());
    let game_repo = Arc::new(FakeGameRepository::new());
    game_repo.upsert(&sample_game("g1")).await.unwrap();
    let settings = AppSettings {
        opencode_model: "opencode/big-pickle".to_string(),
        opencode_fallback_model: "opencode-go/deepseek-v4-pro".to_string(),
        ..Default::default()
    };
    let settings_repo = Arc::new(FakeSettingsRepository::new(settings));
    let ai = Arc::new(FakeAiProvider::found());
    let expected_line = format_fallback_log(
        "opencode/big-pickle",
        "opencode-go/deepseek-v4-pro",
        "quota or rate limit reached",
    );
    ai.extra_discovery_logs
        .lock()
        .unwrap()
        .push(JobLog::now("warn", expected_line.clone()));

    let (sse_tx, _) = broadcast::channel(16);
    let enrichment = Arc::new(UpstreamEnrichmentService::new(
        Arc::new(InMemoryUpstreamMetadataRepository::default()),
        config.online_lookups,
    ));
    let service = DiscoveryService::new(
        config,
        game_repo.clone(),
        settings_repo,
        Arc::new(
            recompilerr_server::data::repo::in_memory_user_ai_settings_repository::InMemoryUserAiSettingsRepository::new(),
        ),
        ai.clone(),
        enrichment,
        sse_tx,
    );

    let outcome = service
        .run_discovery("g1", DiscoveryFollowUp::None)
        .await
        .unwrap();
    assert!(outcome.found);
    assert_eq!(
        *ai.last_discovery_models.lock().unwrap(),
        Some((
            Some("opencode/big-pickle".to_string()),
            Some("opencode-go/deepseek-v4-pro".to_string()),
        ))
    );

    let saved = game_repo.find_by_id("g1").await.unwrap().unwrap();
    assert!(
        saved.logs.iter().any(|l| l.level == "warn" && l.msg == expected_line),
        "expected fallback log in game.logs: {:?}",
        saved.logs
    );
}

/// A GitHub whose searches return one project. Everything else answers 404.
async fn start_fake_github() -> String {
    let results = json!({ "items": [{
        "full_name": "owner/sample-recomp",
        "html_url": "https://github.com/owner/sample-recomp",
        "description": "Static recompilation of Sample Game",
        "language": "Rust",
        "stargazers_count": 10,
        "default_branch": "main",
        "pushed_at": null,
    }] });
    let app = Router::new().route(
        "/search/repositories",
        get(move || async move { Json(results) }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    base_url
}

/// The real provider with a fake CLI, and without access to the real GitHub.
async fn discovery_provider(tmp: &TempDir, script: &Path) -> OpenCodeProvider {
    let github = start_fake_github().await;
    OpenCodeProvider::with_config(
        tmp.path().join("opencode-home"),
        "opencode/big-pickle".to_string(),
        false,
    )
    .with_binary(script.to_string_lossy().to_string())
    .with_github_endpoints(github.clone(), github.clone(), format!("{github}/catalog"))
}

fn verdict(name: &str, feasible: bool, reason: &str) -> serde_json::Value {
    json!({
        "repo_full_name": name,
        "repo_url": format!("https://github.com/{name}"),
        "commit_hash": "abc1234",
        "feasible": feasible,
        "feasibility_reason": reason,
    })
}

/// Shell command that prints the answer of a model about `owner/sample-recomp`.
fn print_verdict(feasible: bool, reason: &str) -> String {
    let answer = json!({
        "found": true,
        "candidates": [verdict("owner/sample-recomp", feasible, reason)],
    });
    format!("echo '{answer}'")
}

#[tokio::test]
async fn discovery_retries_with_the_fallback_model_and_returns_its_verdict_and_the_warning() {
    for (error, reason) in [
        ("Error: HTTP 429 quota exceeded", "quota or rate limit reached"),
        ("Error: HTTP 401 invalid API key", "authentication or API key error"),
    ] {
        let tmp = TempDir::new().unwrap();
        let calls_file = tmp.path().join("calls.txt");
        let body = format!(
            "if [ \"$MODEL\" = \"opencode/big-pickle\" ]; then\n\
               echo '{error}' >&2\n\
               exit 1\n\
             fi\n\
             {}",
            print_verdict(true, "Verdict of the fallback model")
        );
        let script = write_fake_opencode_script(tmp.path(), &calls_file, &body);
        let provider = discovery_provider(&tmp, &script).await;

        let result = provider
            .discover_project(
                &sample_game("g-discovery"),
                &[TargetOs::Linux],
                Some("tok_test_123456"),
                Some("opencode/big-pickle"),
                Some("opencode-go/deepseek-v4-pro"),
                None,
                false,
                None,
            )
            .await
            .unwrap();

        assert_eq!(
            read_called_models(&calls_file),
            vec!["opencode/big-pickle", "opencode-go/deepseek-v4-pro"]
        );
        let expected =
            format_fallback_log("opencode/big-pickle", "opencode-go/deepseek-v4-pro", reason);
        let warnings = result.logs.iter().filter(|l| l.level == "warn" && l.msg == expected);
        assert_eq!(warnings.count(), 1, "{:?}", result.logs);
        // Not the deterministic filter, which also accepts this project
        assert!(result.found);
        assert_eq!(
            result.candidates[0].feasibility_reason.as_deref(),
            Some("Verdict of the fallback model")
        );
    }
}

#[tokio::test]
async fn discovery_keeps_the_verdict_of_each_platform() {
    let tmp = TempDir::new().unwrap();
    // The prompt of each platform names it. macOS does not list the project at all.
    let body = format!(
        "case \"$(cat)\" in\n\
           *'Target OS: Windows x64'*) {} ;;\n\
           *'Target OS: Native Linux'*) {} ;;\n\
           *) echo '{{\"found\":false,\"candidates\":[]}}' ;;\n\
         esac",
        print_verdict(true, "Builds with MinGW"),
        print_verdict(false, "Only runs on Windows"),
    );
    let script = write_fake_opencode_script(tmp.path(), &tmp.path().join("calls.txt"), &body);
    let provider = discovery_provider(&tmp, &script).await;
    let result = provider
        .discover_project(
            &sample_game("g-verdicts"),
            &[TargetOs::Linux, TargetOs::Windows, TargetOs::Macos],
            Some("tok_test_123456"),
            None,
            None,
            None,
            false,
            None,
        )
        .await
        .unwrap();

    assert_eq!(result.candidates.len(), 1);
    let candidate = &result.candidates[0];
    assert!(candidate.feasible);
    assert_eq!(candidate.feasibility_reason.as_deref(), Some("Builds with MinGW"));
    assert!(candidate.verdict_for(TargetOs::Windows).is_viable());
    let linux = candidate.verdict_for(TargetOs::Linux);
    assert!(!linux.feasible);
    assert_eq!(linux.feasibility_reason.as_deref(), Some("Only runs on Windows"));
    let macos = candidate.verdict_for(TargetOs::Macos);
    assert!(!macos.feasible);
    assert_eq!(
        macos.feasibility_source.as_deref(),
        Some(ProjectCandidate::FEASIBILITY_SOURCE_NOT_MATCHED)
    );
}

#[tokio::test]
async fn discovery_does_not_choose_again_the_commit_that_was_blocked_for_a_platform() {
    let tmp = TempDir::new().unwrap();
    let answer = json!({ "found": true, "candidates": [
        verdict("owner/sample-recomp", true, "Best"),
        verdict("owner/other-recomp", true, "Second"),
    ] });
    let script = write_fake_opencode_script(
        tmp.path(),
        &tmp.path().join("calls.txt"),
        &format!("echo '{answer}'"),
    );
    let provider = discovery_provider(&tmp, &script).await;
    let targets = [TargetOs::Windows, TargetOs::Linux];
    let mut game = sample_game("g-blocked");
    let token = Some("tok_test_123456");
    let first = provider
        .discover_project(&game, &targets, token, None, None, None, false, None)
        .await
        .unwrap();
    game.candidates = first.candidates;
    game.candidates[0].discard_for(TargetOs::Linux, "needs an SDK", &targets);

    let second = provider
        .discover_project(&game, &targets, token, None, None, None, false, None)
        .await
        .unwrap();
    let chosen: Vec<_> = second
        .platform_repos
        .iter()
        .map(|p| (p.target_os, p.repo.as_ref().unwrap().name.as_str()))
        .collect();
    assert_eq!(
        chosen,
        [
            (TargetOs::Windows, "owner/sample-recomp"),
            (TargetOs::Linux, "owner/other-recomp"),
        ]
    );
}

#[tokio::test]
async fn diagnosis_with_disabled_fallback_never_calls_another_model() {
    let tmp = TempDir::new().unwrap();
    let calls_file = tmp.path().join("calls.txt");
    let script = write_fake_opencode_script(
        tmp.path(),
        &calls_file,
        "echo 'Error: HTTP 429 Too Many Requests' >&2; exit 1",
    );
    let provider = OpenCodeProvider::with_config(
        tmp.path().join("opencode-home"),
        "opencode/big-pickle".to_string(),
        false,
    )
    .with_binary(script.to_string_lossy().to_string());

    let game = sample_game("g-diag-none");
    let res = provider
        .diagnose_error(
            &game,
            &[JobLog::now("error", "link failed")],
            Some("tok_test_123456"),
            Some("opencode/big-pickle"),
            Some("none"),
        )
        .await;

    assert_eq!(read_called_models(&calls_file), vec!["opencode/big-pickle"]);
    assert!(res.logs.is_empty(), "no fallback log expected when disabled");
}

#[tokio::test]
async fn diagnosis_with_custom_fallback_retries_and_logs_models_and_reason() {
    let tmp = TempDir::new().unwrap();
    let calls_file = tmp.path().join("calls.txt");
    let script = write_fake_opencode_script(
        tmp.path(),
        &calls_file,
        "if [ \"$MODEL\" = \"opencode/big-pickle\" ]; then\n\
           echo 'Error: HTTP 429 rate limit exceeded' >&2\n\
           exit 1\n\
         fi\n\
         echo 'Fallback model diagnosed a missing library.'\n\
         exit 0",
    );
    let provider = OpenCodeProvider::with_config(
        tmp.path().join("opencode-home"),
        "opencode/big-pickle".to_string(),
        false,
    )
    .with_binary(script.to_string_lossy().to_string());

    let game = sample_game("g-diag-custom");
    let res = provider
        .diagnose_error(
            &game,
            &[JobLog::now("error", "link failed")],
            Some("tok_test_123456"),
            Some("opencode/big-pickle"),
            Some("opencode-go/deepseek-v4-pro"),
        )
        .await;

    assert_eq!(
        read_called_models(&calls_file),
        vec!["opencode/big-pickle", "opencode-go/deepseek-v4-pro"]
    );
    assert_eq!(res.message, "Fallback model diagnosed a missing library.");
    assert_eq!(res.logs.len(), 1);
    assert_eq!(res.logs[0].level, "warn");
    assert!(res.logs[0].msg.contains("opencode/big-pickle"));
    assert!(res.logs[0].msg.contains("opencode-go/deepseek-v4-pro"));
    assert!(res.logs[0].msg.contains("quota or rate limit reached"));
}

#[tokio::test]
async fn diagnosis_non_model_error_does_not_trigger_fallback() {
    let tmp = TempDir::new().unwrap();
    let calls_file = tmp.path().join("calls.txt");
    let script = write_fake_opencode_script(
        tmp.path(),
        &calls_file,
        "echo 'Error: unexpected local crash' >&2; exit 1",
    );
    let provider = OpenCodeProvider::with_config(
        tmp.path().join("opencode-home"),
        "opencode/big-pickle".to_string(),
        false,
    )
    .with_binary(script.to_string_lossy().to_string());

    let game = sample_game("g-diag-non-model");
    let res = provider
        .diagnose_error(
            &game,
            &[JobLog::now("error", "link failed")],
            Some("tok_test_123456"),
            Some("opencode/big-pickle"),
            Some("auto"),
        )
        .await;

    assert_eq!(read_called_models(&calls_file), vec!["opencode/big-pickle"]);
    assert!(res.logs.is_empty());
}

#[tokio::test]
async fn a_diagnosis_with_a_whole_sentence_has_one_period() {
    let tmp = TempDir::new().unwrap();
    let home = tmp.path().join("opencode-home");
    let provider = OpenCodeProvider::with_config(home, "opencode/big-pickle".to_string(), false);
    for has_build in [false, true] {
        let game = Game { has_build, ..sample_game("g-sentence") };
        let logs = [JobLog::now("error", "The sample failed.")];
        let message = provider.diagnose_error(&game, &logs, None, None, None).await.message;
        assert!(message.contains("The sample failed. "), "{message}");
    }
}

fn build_request(work_dir: &Path, main_model: &str, fallback_model: &str) -> BuildRequest {
    BuildRequest {
        game_id: "g-build".to_string(),
        console_id: ConsoleId::Switch,
        game_title: "Sample Game".to_string(),
        title_id: "0100000000010000".to_string(),
        repo_url: None,
        commit_hash: "abc1234".to_string(),
        version: "v1.0.0".to_string(),
        strategy: None,
        rom_path: None,
        keys_dir: None,
        firmware_path: None,
        work_dir: work_dir.to_path_buf(),
        opencode_home: work_dir.join("opencode-home"),
        opencode_token: Some("tok_test_123456".to_string()),
        opencode_model: main_model.to_string(),
        opencode_fallback_model: fallback_model.to_string(),
        ai_provider: Default::default(),
        ai_transport: Default::default(),
        target_os: TargetOs::Linux,
        cpu_cores: 1,
        simulate: false,
        cancel: Default::default(),
        full_log: Default::default(),
        metrics_tx: None,
    }
}

#[tokio::test]
async fn local_build_uses_custom_fallback_on_quota_error_and_logs_reason() {
    let tmp = TempDir::new().unwrap();
    let calls_file = tmp.path().join("calls.txt");
    let body = format!(
        "if [ \"$MODEL\" = \"opencode/big-pickle\" ]; then\n\
           echo 'Error: HTTP 429 quota exceeded' >&2\n\
           exit 1\n\
         fi\n\
         {}\n\
         exit 0",
        fake_elf_writer_snippet()
    );
    let script = write_fake_opencode_script(tmp.path(), &calls_file, &body);

    let (tx, mut rx) = mpsc::channel(128);
    let req = build_request(
        &tmp.path().join("work"),
        "opencode/big-pickle",
        "opencode-go/deepseek-v4-pro",
    );
    let result = LocalSubprocessRunner
        .run_build_with_opencode_bin(req, tx, script.to_str().unwrap())
        .await;
    assert!(result.is_ok(), "build should succeed via fallback: {:?}", result);

    assert_eq!(
        read_called_models(&calls_file),
        vec!["opencode/big-pickle", "opencode-go/deepseek-v4-pro"]
    );

    let mut progress_logs = Vec::new();
    while let Ok(ev) = rx.try_recv() {
        if let Some(log) = ev.log {
            progress_logs.push(log);
        }
    }
    assert!(
        progress_logs.iter().any(|l| {
            l.level == "warn"
                && !l.detail
                && l.msg.contains("opencode/big-pickle")
                && l.msg.contains("opencode-go/deepseek-v4-pro")
                && l.msg.contains("quota or rate limit reached")
        }),
        "expected visible fallback warning in progress logs: {:?}",
        progress_logs
    );
}

/// Runs a build whose agent leaves a valid package and ends well after it writes `output`.
async fn build_that_says(output: &str) -> (Result<BuildOutput, String>, String, Vec<JobLog>) {
    let tmp = TempDir::new().unwrap();
    let body = format!(
        "echo \"$RECOMPILERR_FIRMWARE_PATH\" > {}\n{}\necho '{}'\nexit 0",
        tmp.path().join("firmware.txt").display(),
        fake_elf_writer_snippet(),
        output
    );
    let script = write_fake_opencode_script(tmp.path(), &tmp.path().join("calls.txt"), &body);
    let (tx, mut rx) = mpsc::channel(128);
    let mut req = build_request(&tmp.path().join("work"), "opencode/big-pickle", "none");
    req.firmware_path = Some(PathBuf::from("/saved/firmware.zip"));
    let result = LocalSubprocessRunner
        .run_build_with_opencode_bin(req, tx, script.to_str().unwrap())
        .await;
    let mut logs = Vec::new();
    while let Ok(step) = rx.try_recv() {
        logs.extend(step.log);
    }
    let firmware = std::fs::read_to_string(tmp.path().join("firmware.txt")).unwrap();
    (result, firmware.trim().to_string(), logs)
}

/// Only the server knows what to hide, and half of a value would look like something else.
#[tokio::test]
async fn the_worker_does_not_cut_the_values_that_the_server_hides() {
    const KEY: &str = "0f1e2d3c4b5a69788796a5b4c3d2e1f0";
    let tmp = TempDir::new().unwrap();
    let line = format!("ERROR {}{KEY}", "x ".repeat(190));
    let body = format!("echo '{line}'; exit 1");
    let script = write_fake_opencode_script(tmp.path(), &tmp.path().join("calls.txt"), &body);
    let (tx, _rx) = mpsc::channel(128);
    let (raw_tx, _raw_rx) = mpsc::channel(128);
    let mut req = build_request(&tmp.path().join("work"), "opencode/big-pickle", "none");
    req.full_log = Arc::new(BuildLog::forwarding(raw_tx));
    let error = LocalSubprocessRunner
        .run_build_with_opencode_bin(req, tx, script.to_str().unwrap())
        .await
        .unwrap_err();
    assert!(error.ends_with(KEY), "{error}");
}

/// An executable that cannot start looks like any other one.
#[tokio::test]
async fn a_package_that_cannot_start_without_system_data_is_not_ready() {
    let refusal = "BUILD_BLOCKED: SYSTEM_DATA: upload the firmware";
    let (result, firmware, _) = build_that_says(refusal).await;
    assert_eq!(result.unwrap_err(), refusal);
    assert_eq!(firmware, "/saved/firmware.zip");
}

/// The agent saw it fail in the virtual display and could not correct it.
#[tokio::test]
async fn a_game_that_cannot_work_on_any_computer_is_not_ready() {
    let refusal = "BUILD_BLOCKED: DOES_NOT_START: no shader compiles";
    assert_eq!(build_that_says(refusal).await.0.unwrap_err(), refusal);
}

/// Some games do not accept a device without a graphics card, and that is not a fault.
#[tokio::test]
async fn a_game_that_could_not_be_checked_is_ready_and_says_why() {
    let warning = "START_NOT_CHECKED: it does not accept a CPU device";
    let (result, _, logs) = build_that_says(warning).await;
    assert!(result.is_ok(), "{result:?}");
    let log = logs.iter().find(|log| log.msg.contains(warning)).unwrap();
    assert_eq!((log.level.as_str(), log.detail), ("warn", false));
}

/// The agent can print its own prompt, which must not count as a refusal.
#[tokio::test]
async fn the_prompt_says_how_to_start_the_finished_game() {
    for target in [TargetOs::Linux, TargetOs::Steamdeck] {
        let prompt = start_check_prompt(target);
        for text in [
            "recompilerr-try-start --seconds",
            "START_NOT_CHECKED:",
            "BUILD_BLOCKED: DOES_NOT_START:",
            "NO fault",
        ] {
            assert!(prompt.contains(text), "{target:?}: {text}");
        }
    }
    let windows = start_check_prompt(TargetOs::Windows);
    assert!(windows.contains("DLL Name") && !windows.contains("try-start"), "{windows}");
    let (result, ..) = build_that_says(&start_check_prompt(TargetOs::Linux).replace('\'', "")).await;
    assert!(result.is_ok(), "{result:?}");
}

#[tokio::test]
async fn a_game_that_starts_without_system_data_is_ready_and_says_what_is_missing() {
    let warning = "SYSTEM_DATA_MISSING: the characters have no face";
    let (result, _, logs) = build_that_says(warning).await;
    assert!(result.is_ok(), "{result:?}");
    let log = logs.iter().find(|log| log.msg.contains(warning)).unwrap();
    assert_eq!((log.level.as_str(), log.detail), ("warn", false));
}

#[test]
fn the_prompt_says_what_to_do_with_system_data() {
    let mut req = build_request(Path::new("/work"), "opencode/big-pickle", "none");
    let without = system_data_prompt(&req);
    assert!(without.contains("No Nintendo Switch firmware is configured"), "{without}");
    req.firmware_path = Some(PathBuf::from("/saved/firmware.zip"));
    let with = system_data_prompt(&req);
    assert!(with.contains("/saved/firmware.zip") && !with.contains("is configured,"), "{with}");
    for prompt in [without, with] {
        for text in [
            "BUILD_BLOCKED: SYSTEM_DATA:",
            "SYSTEM_DATA_MISSING:",
            "matching versions",
            "Never download firmware",
        ] {
            assert!(prompt.contains(text), "{text}");
        }
    }
}

#[tokio::test]
async fn local_build_with_disabled_fallback_never_calls_second_model() {
    let tmp = TempDir::new().unwrap();
    let calls_file = tmp.path().join("calls.txt");
    let script = write_fake_opencode_script(
        tmp.path(),
        &calls_file,
        "echo 'Error: HTTP 429 quota exceeded' >&2; exit 1",
    );

    let (tx, _rx) = mpsc::channel(128);
    let req = build_request(&tmp.path().join("work"), "opencode/big-pickle", "none");
    let result = LocalSubprocessRunner
        .run_build_with_opencode_bin(req, tx, script.to_str().unwrap())
        .await;
    assert!(result.is_err());
    assert_eq!(read_called_models(&calls_file), vec!["opencode/big-pickle"]);
}

#[tokio::test]
async fn local_build_project_error_does_not_trigger_fallback() {
    let tmp = TempDir::new().unwrap();
    let calls_file = tmp.path().join("calls.txt");
    let script = write_fake_opencode_script(
        tmp.path(),
        &calls_file,
        "echo 'CMake Error at CMakeLists.txt:503: Could NOT find SDL3' >&2; exit 1",
    );

    let (tx, _rx) = mpsc::channel(128);
    let req = build_request(&tmp.path().join("work"), "opencode/big-pickle", "auto");
    let result = LocalSubprocessRunner
        .run_build_with_opencode_bin(req, tx, script.to_str().unwrap())
        .await;
    assert!(result.is_err());
    assert_eq!(read_called_models(&calls_file), vec!["opencode/big-pickle"]);
}

#[tokio::test]
async fn config_fallback_default_applies_to_fresh_and_upgraded_databases_until_overridden() {
    use recompilerr_server::data::local::database::init_database;
    use recompilerr_server::data::repo::settings_repository::SettingsRepository;
    use recompilerr_server::data::repo::settings_repository_impl::SettingsRepositoryImpl;

    let tmp = TempDir::new().unwrap();
    let mut config = ServerConfig::for_temp_dir(tmp.path(), false).unwrap();
    config.opencode_fallback_model = "none".to_string();

    let pool = init_database(&config.db_path()).await.unwrap();
    let repo = SettingsRepositoryImpl::with_defaults(
        pool.clone(),
        config.opencode_model.clone(),
        config.opencode_fallback_model.clone(),
    );

    // 1. Fresh DB (no persisted row): honors config default ("none")
    let fresh = repo.get_settings().await.unwrap();
    assert_eq!(fresh.opencode_fallback_model, "none");

    // 2. Upgraded DB (persisted row without `opencode_fallback_model`): still honors config default
    sqlx::query(
        "INSERT OR REPLACE INTO settings (key, value) VALUES ('app_settings', ?)",
    )
    .bind(
        r#"{"opencode_connected":true,"opencode_model":"opencode/big-pickle","cpu_assigned":2,"concurrency":1,"check_frequency":"weekly","auto_recompile":false,"retention":"last2","quiet_enabled":false,"quiet_rules":[],"target_os":{"windows":true,"linux":false,"steamdeck":false,"macos":false}}"#,
    )
    .execute(&pool)
    .await
    .unwrap();
    let upgraded = repo.get_settings().await.unwrap();
    assert_eq!(upgraded.opencode_fallback_model, "none");

    // 3. Explicit admin override persists and takes precedence over config default
    let mut updated = upgraded;
    updated.opencode_fallback_model = "auto".to_string();
    repo.save_settings(&updated).await.unwrap();
    let overridden = repo.get_settings().await.unwrap();
    assert_eq!(overridden.opencode_fallback_model, "auto");
}

#[test]
fn opencode_model_id_and_fallback_require_provider_slash_format() {
    for valid in [
        "opencode/big-pickle",
        "openrouter/anthropic/claude-sonnet-4.5",
        "a/b",
    ] {
        assert!(is_valid_opencode_model_id(valid), "expected valid: {valid}");
        assert_eq!(normalize_fallback_setting(valid).unwrap(), valid);
    }
    for invalid in [
        "",
        "no-slash",
        "/foo",
        "foo/",
        "foo//bar",
        "foo/bar/",
        "provider / model",
        "opencode/bad\nmodel",
    ] {
        assert!(!is_valid_opencode_model_id(invalid), "expected invalid: {invalid}");
        if !invalid.is_empty() {
            assert!(
                normalize_fallback_setting(invalid).is_err(),
                "expected normalize_fallback_setting error for {invalid:?}"
            );
        }
    }
    assert_eq!(normalize_fallback_setting("").unwrap(), "auto");
    assert_eq!(normalize_fallback_setting("AUTO").unwrap(), "auto");
    assert_eq!(normalize_fallback_setting("NONE").unwrap(), "none");
}

#[tokio::test]
async fn a_cli_that_is_slow_to_start_is_not_taken_for_a_missing_one() {
    let tmp = TempDir::new().unwrap();
    let slow = tmp.path().join("slow-opencode.sh");
    write_fake_script(&slow, "#!/bin/sh\nsleep 4\necho 'opencode 2.0.0-test'\n");
    assert!(OpenCodeProvider::detect_opencode_cli_at(&slow.to_string_lossy()).await);

    let missing = tmp.path().join("missing-opencode");
    assert!(!OpenCodeProvider::detect_opencode_cli_at(&missing.to_string_lossy()).await);
}
