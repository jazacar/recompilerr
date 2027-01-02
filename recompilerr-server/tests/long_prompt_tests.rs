//! Prompts that are too long for an argument of a process, which can have 128 KiB in Linux. The search is
//! in `discovery_fallback_tests.rs`. Only one test of this file changes `PATH`.
#![cfg(unix)]

#[allow(dead_code)]
mod fakes;

use std::path::Path;
use std::time::Duration;

use recompilerr_server::data::model::ai_provider_id::AiProviderId;
use recompilerr_server::data::model::ai_transport_mode::AiTransportMode;
use recompilerr_server::data::model::console_id::ConsoleId;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::engine::ai::ai_provider_registry::AiProviderRegistry;
use recompilerr_server::engine::ai::ai_runtime_config::AiRuntimeConfig;
use recompilerr_server::engine::builder::build_phase::PHASE_MARKERS_PROMPT;
use recompilerr_server::engine::builder::build_runner::{BuildRequest, LocalSubprocessRunner};
use recompilerr_server::util::prompt_input::output_with_prompt;
use tempfile::TempDir;
use tokio::process::Command;
use tokio::sync::mpsc;
use tokio::time::timeout;

use fakes::fake_script::write_fake_script;

const LIMIT: Duration = Duration::from_secs(20);

/// About `bytes` long, with characters of 1 to 4 bytes.
fn long_text(bytes: usize) -> String {
    let piece = "añ日🎮";
    piece.repeat(bytes / piece.len())
}

/// Its prompt has more than 220 KB, but each variable of its environment fits in Linux.
fn build_request(work_dir: &Path, provider: AiProviderId) -> BuildRequest {
    BuildRequest {
        game_id: "g-long".to_string(),
        console_id: ConsoleId::Switch,
        game_title: long_text(110_000),
        title_id: long_text(110_000),
        repo_url: None,
        commit_hash: "abc1234".to_string(),
        version: "v1.0.0".to_string(),
        strategy: None,
        rom_path: None,
        keys_dir: None,
        firmware_path: None,
        firmware_keys: Default::default(),
        work_dir: work_dir.to_path_buf(),
        opencode_home: work_dir.join("home"),
        opencode_token: Some("tok_test_123456".to_string()),
        opencode_model: "sample/model".to_string(),
        opencode_fallback_model: "none".to_string(),
        ai_provider: provider,
        ai_transport: AiTransportMode::Cli,
        target_os: TargetOs::Linux,
        gpu_vendor: None,
        cpu_cores: 1,
        memory_limit_mb: None,
        simulate: false,
        cancel: Default::default(),
        full_log: Default::default(),
        metrics_tx: None,
    }
}

/// An AI CLI that saves its arguments and its standard input in `dir`, and then builds a game or
/// answers.
fn write_fake_cli(path: &Path, dir: &Path) {
    let script = format!(
        r#"#!/bin/sh
[ "$1" = --version ] && exit 0
echo "$*" > '{dir}/args'
cat > '{dir}/prompt'
echo done
[ -n "$RECOMPILERR_OUT_DIR" ] || exit 0
printf '\177ELF\002\001\001\000\000\000\000\000\000\000\000\000\002\000\076\000' > "$RECOMPILERR_OUT_DIR/game"
dd if=/dev/zero bs=4096 count=1 >> "$RECOMPILERR_OUT_DIR/game" 2>/dev/null
"#,
        dir = dir.display()
    );
    write_fake_script(path, &script);
}

fn read(dir: &Path, name: &str) -> String {
    std::fs::read_to_string(dir.join(name)).unwrap()
}

async fn build(req: BuildRequest, opencode: &Path) -> Result<(), String> {
    let (tx, mut rx) = mpsc::channel(64);
    tokio::spawn(async move { while rx.recv().await.is_some() {} });
    LocalSubprocessRunner
        .run_build_with_opencode_bin(req, tx, opencode.to_str().unwrap())
        .await
        .map(|_| ())
}

fn assert_whole_build_prompt(dir: &Path) {
    let prompt = read(dir, "prompt");
    let text = long_text(110_000);
    assert!(prompt.contains(&format!("GAME: {text} (TitleID: {text})")));
    assert!(prompt.ends_with(PHASE_MARKERS_PROMPT));
}

#[tokio::test]
async fn opencode_gets_the_whole_prompt_of_a_build() {
    let tmp = TempDir::new().unwrap();
    let opencode = tmp.path().join("fake-opencode");
    write_fake_cli(&opencode, tmp.path());
    let req = build_request(&tmp.path().join("work"), AiProviderId::Opencode);
    build(req, &opencode).await.unwrap();
    assert_whole_build_prompt(tmp.path());
    assert_eq!(read(tmp.path(), "args"), "run --standalone --auto --model sample/model\n");
}

#[tokio::test]
async fn the_cli_of_every_provider_gets_the_whole_prompt() {
    let bin = TempDir::new().unwrap();
    let path = std::env::var("PATH").unwrap_or_default();
    std::env::set_var("PATH", format!("{}:{path}", bin.path().display()));
    let prompt = long_text(300_000);

    // Arguments of an answer, and of a build. OpenCode builds are in another test
    for (provider, answer_args, build_args) in [
        (AiProviderId::Opencode, "run --standalone --auto --model sample/model", None),
        (AiProviderId::Openrouter, "run --standalone --auto --model sample/model", None),
        (
            AiProviderId::Claude,
            "-p --model sample/model --bare",
            Some("-p --model sample/model --bare"),
        ),
        (
            AiProviderId::Openai,
            "exec --model sample/model -",
            Some("exec --model sample/model --full-auto -"),
        ),
        (AiProviderId::Antigravity, "--model sample/model", Some("--model sample/model")),
    ] {
        let tmp = TempDir::new().unwrap();
        let cli = bin.path().join(provider.cli_binary().unwrap());
        write_fake_cli(&cli, tmp.path());
        let config = AiRuntimeConfig {
            provider,
            transport: AiTransportMode::Cli,
            model: "sample/model".to_string(),
            opencode_fallback_model: "none".to_string(),
            api_key: Some("key_test_123456".to_string()),
            agent_home_dir: tmp.path().join("home"),
            simulate_mode: false,
        };
        let registry = AiProviderRegistry::new(tmp.path().join("opencode"), String::new(), false);
        let answer = registry.run_text_completion(&config, &prompt, 20).await;
        assert_eq!(answer, Ok("done".to_string()), "{provider:?}");
        assert!(read(tmp.path(), "prompt") == prompt, "{provider:?}");
        assert_eq!(read(tmp.path(), "args").trim_end(), answer_args);

        if let Some(build_args) = build_args {
            build(build_request(&tmp.path().join("work"), provider), &cli).await.unwrap();
            assert_whole_build_prompt(tmp.path());
            assert_eq!(read(tmp.path(), "args").trim_end(), build_args);
        }
    }
}

#[tokio::test]
async fn a_build_whose_agent_never_reads_its_prompt_can_be_cancelled() {
    let tmp = TempDir::new().unwrap();
    let opencode = tmp.path().join("fake-opencode");
    let started = tmp.path().join("started");
    let script = format!(
        "#!/bin/sh\n[ \"$1\" = --version ] && exit 0\ntouch '{}'\nexec sleep 60\n",
        started.display()
    );
    write_fake_script(&opencode, &script);
    let req = build_request(&tmp.path().join("work"), AiProviderId::Opencode);
    let cancel = req.cancel.clone();
    let stop = async {
        while !started.exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        cancel.cancel();
    };
    let both = async { tokio::join!(build(req, &opencode), stop).0 };
    let error = timeout(LIMIT, both).await.expect("the build stops").unwrap_err();
    assert!(error.contains("cancelled"), "{error}");
}

async fn run_sh(script: &str, prompt: &str) -> (Option<i32>, Vec<u8>) {
    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-c", script]).kill_on_drop(true);
    let output = timeout(LIMIT, output_with_prompt(&mut cmd, prompt)).await;
    let output = output.expect("it does not block").unwrap();
    (output.status.code(), output.stdout)
}

#[tokio::test]
async fn a_process_can_answer_before_it_reads_everything() {
    // Much more than what fits in both pipes
    let prompt = long_text(2_000_000);
    assert!(run_sh("cat", &prompt).await == (Some(0), prompt.into_bytes()));
}

#[tokio::test]
async fn a_process_that_ends_without_reading_its_prompt_does_not_block() {
    let prompt = long_text(2_000_000);
    let ended = run_sh("echo early; exit 3", &prompt).await;
    assert_eq!(ended, (Some(3), b"early\n".to_vec()));
    // Another process keeps the pipe open, and never reads it
    let ended = run_sh("sleep 60 <&0 >/dev/null 2>&1 & echo $!", &prompt).await;
    let pid = String::from_utf8(ended.1).unwrap();
    std::process::Command::new("kill").arg(pid.trim()).status().unwrap();
    assert_eq!(ended.0, Some(0));
}

#[tokio::test]
async fn the_time_limit_holds_while_a_prompt_waits_to_be_read() {
    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-c", "exec sleep 60"]).kill_on_drop(true);
    let prompt = long_text(2_000_000);
    let output = output_with_prompt(&mut cmd, &prompt);
    assert!(timeout(Duration::from_millis(300), output).await.is_err());
}
