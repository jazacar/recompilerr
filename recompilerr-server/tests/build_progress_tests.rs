//! Level, progress and main steps of the output of a build.

#[allow(dead_code)]
mod fakes;

use std::sync::Arc;

use async_trait::async_trait;
use chrono::Utc;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::local::database::init_database;
use recompilerr_server::data::model::game::Game;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::model::job_log::{JobLog, MAX_GAME_LOGS};
use recompilerr_server::data::model::sse_event::SseEvent;
use recompilerr_server::data::repo::game_repository::GameRepository;
use recompilerr_server::data::repo::game_repository_impl::GameRepositoryImpl;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::builder::build_phase::{BuildPhase, PHASE_MARKERS_PROMPT};
use recompilerr_server::engine::builder::build_runner::{
    BuildOutput, BuildProgress, BuildRequest, BuildRunner, LocalSubprocessRunner,
};
use recompilerr_server::engine::builder::output_level::output_level;
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use serde_json::json;
use tempfile::TempDir;
use tokio::sync::mpsc;

use crate::fakes::fake_ai_provider::FakeAiProvider;
use crate::fakes::fake_artifact_repository::FakeArtifactRepository;
use crate::fakes::fake_build_runner::FakeBuildRunner;
use crate::fakes::fake_settings_repository::FakeSettingsRepository;
use crate::fakes::fake_user_repository::FakeUserRepository;

#[test]
fn test_normal_output_is_info() {
    for line in [
        "$ cmake -S . -B build-linux -DCMAKE_CXX_FLAGS=\"-Wall -Werror\"",
        "> build · some-model",
        "→ Read src/error.c",
        "✱ Grep \"error: \" in src · 12 matches",
        "$ grep -rn \"warning:\" build.log | head",
        "src/log.c:42:    fprintf(stderr, \"error: %s\\n\", message);",
        "src/log.c:40:  // error: the caller handles it",
        "drwxr-xr-x 2 root root 4096 Jan  1 10:00 errors",
        "-rw-r--r-- 1 root root  812 Jan  1 10:00 fatal_error.cpp",
        "[ 45%] Building C object CMakeFiles/game.dir/src/error.c.o",
        "[12/480] cc -Werror -Wno-error=format -c src/warning.c -o warning.o",
        "   Compiling thiserror v2.0.12",
        "-- Performing Test HAVE_WERROR_FLAG - Success",
        "Build finished: 0 errors, 0 warnings",
        "0 Error(s)",
        "errors: 0",
        "error: 0",
        "3 warnings generated.",
        "note: treating warnings as errors is disabled",
        "Cloning into 'repo'...",
        "remote: Enumerating objects: 100% (512/512), done.",
        "    Finished `release` profile [optimized] target(s) in 3m 12s",
        "ERROR = 3",
        "  ERROR,",
        "  error: string | null;",
        "src/types.ts:12:  error: string;",
        "src/types.ts:12: error: string;",
        "  onError: (reason) => stop(reason),",
        "{\"error\": null, \"warning\": false}",
        "std::error::Error: From<io::Error>",
        "I will now fix the error in the linker script.",
        "BUILD_FLAGS_CHANGED: none",
    ] {
        assert_eq!(output_level(line), "info", "{}", line);
    }
}

#[test]
fn test_real_problems_keep_their_level() {
    for line in [
        "error: could not compile `game` (bin \"game\") due to 2 previous errors",
        "src/error.c:10:5: error: expected ;",
        "error[E0425]: cannot find value `x` in this scope",
        "src/error.c:10:5: error: expected ';' before 'return'",
        "src/main.c:3:10: fatal error: SDL.h: No such file or directory",
        "src/main.cpp:9:1: error: unused variable 'x' [-Werror,-Wunused-variable]",
        "main.cpp(3): error C2065: 'x': undeclared identifier",
        "LINK : fatal error LNK1104: cannot open file 'game.lib'",
        "clang++: error: linker command failed with exit code 1 (use -v to see invocation)",
        "collect2: error: ld returned 1 exit status",
        "/usr/bin/ld: main.o: undefined reference to `SDL_Init'",
        "/usr/bin/ld: cannot find -lvulkan: No such file or directory",
        "make[2]: *** [Makefile:12: main.o] Error 1",
        "FAILED: CMakeFiles/game.dir/main.cpp.o",
        "ninja: build stopped: subcommand failed.",
        "CMake Error at CMakeLists.txt:4 (find_package):",
        "fatal: repository 'https://example.com/missing.git/' not found",
        "thread 'main' (42) panicked at src/main.rs:4:5:",
        "Traceback (most recent call last):",
        "ModuleNotFoundError: No module named 'lz4'",
        "java.lang.IllegalStateException: closed",
        "npm ERR! code ELIFECYCLE",
        "2026-01-01T10:00:00Z ERROR extractor: missing file",
        "2026-01-01 10:00:00,123 [ERROR] missing file",
        "[ERROR] missing file",
        "✗ Error: Model not found",
        "INCOMPATIBLE: it is for another console",
        "WRONG_DUMP: it needs another version of the game",
        "BUILD_BLOCKED: it needs a proprietary SDK",
    ] {
        assert_eq!(output_level(line), "error", "{}", line);
    }
    for line in [
        "warning: unused variable: `x`",
        "src/error.c:10:5: warning: implicit declaration of function 'f' [-Wimplicit]",
        "warning[E0133]: unsafe block",
        "CMake Warning (dev) at CMakeLists.txt:4 (project):",
        "SYSTEM_DATA_MISSING: the characters have no face",
        "START_NOT_CHECKED: the game does not accept a CPU device",
        "npm WARN deprecated rimraf@3.0.2",
        "[WARN] the file already exists",
        "script.py:3: DeprecationWarning: use another function",
        "DeprecationWarning: use another function",
    ] {
        assert_eq!(output_level(line), "warn", "{}", line);
    }
}

#[test]
fn test_phase_markers() {
    let names = ["extract", "generate", "compile", "link", "package"];
    let phases: Vec<BuildPhase> = names
        .iter()
        .map(|name| BuildPhase::from_line(&format!("RECOMPILERR_PHASE: {}", name)).unwrap())
        .collect();
    assert!(phases.windows(2).all(|p| p[0].progress() < p[1].progress()));
    assert!(names.iter().all(|name| PHASE_MARKERS_PROMPT.contains(name)));

    assert_eq!(BuildPhase::from_line("**`RECOMPILERR_PHASE: Link`**"), Some(BuildPhase::Link));
    for line in [
        "$ echo \"RECOMPILERR_PHASE: compile\"",
        "RECOMPILERR_PHASE: compile and link",
        "RECOMPILERR_PHASE: <phase>",
        "RECOMPILERR_PHASE:",
        "compile",
    ] {
        assert_eq!(BuildPhase::from_line(line), None, "{}", line);
    }
    // The agent can print its prompt
    assert!(PHASE_MARKERS_PROMPT.lines().all(|l| BuildPhase::from_line(l).is_none()));
}

#[test]
fn test_raw_output_does_not_push_out_the_main_steps() {
    let mut logs = vec![JobLog::now("info", "first step")];
    for n in 0..2000 {
        JobLog::append_capped(&mut logs, [JobLog::output("info", format!("output {}", n))]);
        if n == 1000 {
            JobLog::append_capped(&mut logs, [JobLog::now("info", "second step")]);
        }
    }
    assert_eq!(logs.len(), MAX_GAME_LOGS);
    assert_eq!(logs[0].msg, "first step");
    assert_eq!(logs[1].msg, "second step");
    assert_eq!(logs[2].msg, "output 1502");
    assert_eq!(logs.last().unwrap().msg, "output 1999");

    // Many steps do not fill the log either
    let steps = (0..1000).map(|n| JobLog::now("info", format!("step {}", n)));
    JobLog::append_capped(&mut logs, steps);
    JobLog::append_capped(&mut logs, (0..400).map(|_| JobLog::output("info", "output")));
    assert_eq!(logs.len(), MAX_GAME_LOGS);
    assert_eq!(logs.iter().filter(|l| !l.detail).count(), 200);
}

fn sample_game() -> Game {
    let now = Utc::now().to_rfc3339();
    serde_json::from_value(json!({
        "id": "game", "console_id": "switch", "title": "Sample Game", "initials": "SG",
        "title_id": "0100000000010000", "rom_size_bytes": 0, "status": "queued", "progress": 0,
        "phase_index": 0, "has_build": false, "latest_build_size_bytes": 0,
        "os_ready": { "windows": false, "linux": false, "steamdeck": false, "macos": false },
        "repo": {
            "name": "sample/project", "url": "", "commit_hash": "abc1234", "version": "v1.0.0"
        },
        "strategy": { "deps": "", "command": "make", "packaging": "" },
        "improvements": [], "builds": [], "logs": [], "created_at": now, "updated_at": now
    }))
    .unwrap()
}

/// Runs a job with a real database. Returns the finished game and every game sent to the clients.
async fn run_job(runner: Arc<dyn BuildRunner>, build_script: Option<&[u8]>) -> (Game, Vec<Game>) {
    let tmp = TempDir::new().unwrap();
    let config = ServerConfig::for_temp_dir(tmp.path(), false).unwrap();
    if let Some(script) = build_script {
        let dir = config.work_dir.join("game");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("build.sh"), script).unwrap();
        std::fs::write(dir.join("Makefile"), "all:\n\t@sh build.sh\n").unwrap();
    }
    let pool = init_database(&config.db_path()).await.unwrap();
    let game_repo = Arc::new(GameRepositoryImpl::new(pool));
    let state = AppState::from_parts(
        Arc::new(config),
        Arc::new(FakeUserRepository::new()),
        Arc::clone(&game_repo) as Arc<dyn GameRepository>,
        Arc::new(FakeArtifactRepository::new()),
        Arc::new(FakeSettingsRepository::default()),
        Arc::new(ConsoleRegistry::new_default()),
        Arc::new(FakeAiProvider::found()),
        runner,
    );
    game_repo.upsert(&sample_game()).await.unwrap();
    let mut events = state.sse_tx.subscribe();
    state.scheduler.execute_build_job("game".to_string()).await;
    let mut sent = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let SseEvent::GameUpdated(game) = event {
            sent.push(*game);
        }
    }
    (game_repo.find_by_id("game").await.unwrap().unwrap(), sent)
}

fn sent_with<'a>(sent: &'a [Game], text: &str) -> &'a Game {
    sent.iter()
        .find(|g| g.logs.last().is_some_and(|l| l.msg.contains(text)))
        .unwrap_or_else(|| panic!("no event with {}", text))
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_build_output_sets_levels_and_progress() {
    let script = b"echo 'reading the project' >&2\n\
        printf 'odd byte \\377 here\\n' >&2\nsleep 0.1\n\
        echo 'RECOMPILERR_PHASE: compile'\nsleep 0.1\n\
        echo '[1/2] cc -Werror error.c' >&2\n\
        echo 'main.c:1:1: warning: unused' >&2\n\
        echo 'main.c:2:1: error: broken' >&2\n\
        echo 'BUILD_FLAGS_CHANGED: game: -O3 -> -O2: miscompiled'\nsleep 0.1\n\
        echo 'cleaning up' >&2\nexit 1\n";
    let (game, sent) = run_job(Arc::new(LocalSubprocessRunner), Some(script)).await;

    let before = sent_with(&sent, "reading the project");
    let activity = before.build_activity.clone().unwrap();
    assert!(activity.indeterminate, "nothing tells the progress yet");
    assert!(activity.last_activity_at >= activity.started_at);
    let after = sent_with(&sent, "cleaning up");
    let last_activity = after.build_activity.clone().unwrap();
    assert!(!last_activity.indeterminate);
    assert!(last_activity.last_activity_at > activity.last_activity_at);
    assert_eq!(last_activity.started_at, activity.started_at);
    assert_eq!(after.progress, BuildPhase::Compile.progress());
    assert_eq!(after.progress_label.as_deref(), Some("Compiling..."));

    let level = |text: &str| game.logs.iter().find(|l| l.msg.contains(text)).unwrap().level.clone();
    assert_eq!(level("reading the project"), "info");
    assert_eq!(level("odd byte"), "info");
    assert_eq!(level("cc -Werror"), "info");
    assert_eq!(level("warning: unused"), "warn");
    assert_eq!(level("error: broken"), "error");
    assert!(game.logs.iter().any(|l| l.msg == "[Build] Compiling..." && !l.detail));
    assert!(game.logs.iter().any(|l| l.msg.starts_with("BUILD_FLAGS_CHANGED: game") && !l.detail));
    assert_eq!(game.status, GameStatus::Failed);
    assert_eq!(game.build_activity, None);
    assert!(sent.last().unwrap().build_activity.is_none());
}

/// Reports a step and then an earlier one, as after a retry.
struct RetryingRunner;

#[async_trait]
impl BuildRunner for RetryingRunner {
    fn mode_name(&self) -> &'static str {
        "local"
    }

    async fn run_build(
        &self,
        req: BuildRequest,
        progress_tx: mpsc::Sender<BuildProgress>,
    ) -> Result<BuildOutput, String> {
        for (progress, phase_index, label) in [(88, 4, "Packaging"), (55, 3, "Compiling again")] {
            let _ = progress_tx
                .send(BuildProgress {
                    progress,
                    phase_index,
                    label: label.to_string(),
                    indeterminate: false,
                    log: Some(JobLog::now("info", label)),
                })
                .await;
        }
        FakeBuildRunner::succeeding().run_build(req, progress_tx).await
    }
}

#[tokio::test]
async fn test_progress_never_goes_back() {
    let (game, sent) = run_job(Arc::new(RetryingRunner), None).await;
    let again = sent_with(&sent, "Compiling again");
    assert_eq!((again.progress, again.phase_index), (88, 4));
    assert_eq!(again.progress_label.as_deref(), Some("Compiling again"));
    assert_eq!((game.status, game.progress), (GameStatus::Ready, 100));
    assert_eq!(game.build_activity, None);
}
