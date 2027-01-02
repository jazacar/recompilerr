//! Builds must follow the project's own compiler flags on every platform.

use std::path::Path;

use recompilerr_server::data::model::console_id::ConsoleId;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::engine::builder::build_runner::{
    apply_build_env, build_opencode_target_prompt, detect_deterministic_fallback_command,
    BuildRequest,
};
use tempfile::TempDir;
use tokio::process::Command;

const TARGETS: [TargetOs; 4] =
    [TargetOs::Windows, TargetOs::Linux, TargetOs::Steamdeck, TargetOs::Macos];

const NATIVE_CPU_FLAGS: &str =
    "f the project uses `-march=native` or `target-cpu=native`, replace only that flag";
const OPTIONAL_ZEN2_FLAGS: &str = "You may add `-march=znver2 -mtune=znver2` (Rust: `-C target-cpu=znver2`) to the project's flags, but only if that does not conflict";

fn request(target_os: TargetOs, work_dir: &Path) -> BuildRequest {
    BuildRequest {
        game_id: "sample-game".to_string(),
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
        firmware_keys: Default::default(),
        work_dir: work_dir.to_path_buf(),
        opencode_home: work_dir.join("opencode"),
        opencode_token: None,
        opencode_model: "sample/model".to_string(),
        opencode_fallback_model: "auto".to_string(),
        ai_provider: Default::default(),
        ai_transport: Default::default(),
        target_os,
        gpu_vendor: None,
        cpu_cores: 2,
        memory_limit_mb: None,
        simulate: false,
        cancel: Default::default(),
        full_log: Default::default(),
        metrics_tx: None,
    }
}

fn assert_no_forced_flags(context: &str, text: &str) {
    for flag in ["-O1", "-O2", "-O3", "-Ofast", "-flto", "-march", "-mtune", "target-cpu", "FLAGS="] {
        assert!(!text.contains(flag), "{} contains {}: {}", context, flag, text);
    }
}

#[test]
fn test_prompts_follow_the_flags_of_the_project() {
    let tmp = TempDir::new().unwrap();
    for target in TARGETS {
        let prompt =
            build_opencode_target_prompt(&request(target, tmp.path()), "rom.zip", "keys", tmp.path());
        assert!(prompt.contains("Follow the project's own build recommendations"), "{:?}", target);
        assert!(prompt.contains("no LTO unless the project uses it"), "{:?}", target);
        assert!(prompt.contains("ONLY for a single file that fails to compile or takes too long"));
        assert!(prompt.contains("BUILD_FLAGS_CHANGED:") && prompt.contains("<reason>"));
        for forced in ["enable LTO", "-fomit-frame-pointer", "{flags_rule}"] {
            assert!(!prompt.contains(forced), "{:?} contains {}", target, forced);
        }

        // CPU flags may only appear in these conditional sentences
        let conditional: &[&str] = match target {
            TargetOs::Linux => &[NATIVE_CPU_FLAGS],
            TargetOs::Steamdeck => &[OPTIONAL_ZEN2_FLAGS, NATIVE_CPU_FLAGS],
            _ => &[],
        };
        let mut rest = prompt;
        for sentence in conditional {
            assert!(rest.contains(sentence), "{:?} lacks: {}", target, sentence);
            rest = rest.replacen(sentence, "", 1);
        }
        assert_no_forced_flags(&format!("{:?} prompt", target), &rest);
    }

    let deck = build_opencode_target_prompt(
        &request(TargetOs::Steamdeck, tmp.path()),
        "rom.zip",
        "keys",
        tmp.path(),
    );
    assert!(deck.contains("Otherwise use its normal Linux build"));
}

#[test]
fn test_build_environment_sets_no_compiler_flags() {
    let tmp = TempDir::new().unwrap();
    for target in TARGETS {
        let mut cmd = Command::new("true");
        apply_build_env(&mut cmd, &request(target, tmp.path()), tmp.path());
        for (key, value) in cmd.as_std().get_envs() {
            let key = key.to_string_lossy();
            // MAKEFLAGS only carries the number of parallel jobs
            assert!(key == "MAKEFLAGS" || !key.ends_with("FLAGS"), "{:?} sets {}", target, key);
            assert_no_forced_flags(&key, &value.unwrap_or_default().to_string_lossy());
        }
    }
}

#[test]
fn test_fallback_commands_only_ask_for_a_release_build() {
    for build_file in ["Cargo.toml", "CMakeLists.txt", "Makefile"] {
        let repo = TempDir::new().unwrap();
        std::fs::write(repo.path().join(build_file), "").unwrap();
        for target in TARGETS {
            let command = detect_deterministic_fallback_command(repo.path(), target).unwrap();
            assert_no_forced_flags(build_file, &command);
            match build_file {
                "Cargo.toml" => assert!(command.contains("cargo build --release")),
                "CMakeLists.txt" => assert!(command.contains("-DCMAKE_BUILD_TYPE=Release")),
                _ => assert_eq!(command, "make"),
            }
        }
    }
}

#[test]
fn test_linux_prompts_ask_for_what_the_packager_needs() {
    let tmp = TempDir::new().unwrap();
    for target in [TargetOs::Linux, TargetOs::Steamdeck] {
        let prompt =
            build_opencode_target_prompt(&request(target, tmp.path()), "rom.zip", "keys", tmp.path());
        assert!(prompt.contains("Include `libstdc++.so.6`, `libgcc_s.so.1`, `libX11*`"), "{prompt}");
        assert!(prompt.contains("keeps the previous value of `LD_LIBRARY_PATH`"), "{prompt}");
        assert!(prompt.contains("LD_LIBRARY_PATH=\"$SCRIPT_DIR/lib:${LD_LIBRARY_PATH:-}\""), "{prompt}");
    }
}

#[test]
fn test_the_agent_and_the_tools_know_the_memory_limit() {
    let tmp = TempDir::new().unwrap();
    for target in [TargetOs::Windows, TargetOs::Linux, TargetOs::Steamdeck] {
        let mut req = request(target, tmp.path());
        let read = |req: &BuildRequest| {
            let mut cmd = Command::new("true");
            apply_build_env(&mut cmd, req, tmp.path());
            let env = |name: &str| {
                let found = cmd.as_std().get_envs().find(|(key, _)| *key == name);
                found.and_then(|(_, value)| value).map(|v| v.to_string_lossy().to_string())
            };
            let prompt = build_opencode_target_prompt(req, "rom.zip", "keys", tmp.path());
            assert_eq!(env("CARGO_BUILD_JOBS").as_deref(), Some("2"));
            assert_eq!(env("CMAKE_BUILD_PARALLEL_LEVEL").as_deref(), Some("2"));
            (env("RECOMPILERR_MEMORY_LIMIT_MB"), prompt)
        };

        let (limit, prompt) = read(&req);
        assert_eq!(limit, None);
        assert!(!prompt.contains("MEMORY") && !prompt.contains("{memory_limit}"), "{:?}", target);

        req.memory_limit_mb = Some(12288);
        let (limit, prompt) = read(&req);
        assert_eq!(limit.as_deref(), Some("12288"));
        let line = prompt.lines().find(|line| line.starts_with("MEMORY LIMIT: 12288 MB")).unwrap();
        for text in ["$RECOMPILERR_MEMORY_LIMIT_MB", "no swap", "137", "fewer jobs"] {
            assert!(line.contains(text), "{:?} lacks {}", target, text);
        }
    }
}
