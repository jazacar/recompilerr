//! The process of the worker that runs one build or cleans one game. It is as trusted as the build
//! itself, because both have the same user.

use std::io::{BufRead, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tokio::io::AsyncWrite;
use tokio::sync::mpsc;

use crate::data::model::ai_provider_id::AiProviderId;
use crate::data::model::ai_transport_mode::AiTransportMode;
use crate::engine::builder::build_log::BuildLog;
use crate::engine::builder::build_runner::{
    BuildProgress, BuildRequest, BuildRunner, LocalSubprocessRunner,
};
use crate::engine::builder::work_cleaner::{
    clean_game_in, prepare_job_in, WorkRoot, CACHE_DIR, TMP_DIR,
};
use crate::engine::worker::egress_proxy::DEFAULT_EGRESS_SOCKET;
use crate::engine::worker::message_io::{cut_line, write_message, MAX_MESSAGE_BYTES};
use crate::engine::worker::model_gateway::PROVIDER_PATHS;
use crate::engine::worker::server_message::ServerMessage;
use crate::engine::worker::socket_bridge::bridge_to_socket;
use crate::engine::worker::worker_build::WorkerBuild;
use crate::engine::worker::worker_event::WorkerEvent;
use crate::engine::worker::worker_layout::WorkerLayout;
use crate::util::memory_usage::read_memory_limit;

/// OpenCode needs a key, and the gateway replaces it with the real token.
const PLACEHOLDER_TOKEN: &str = "added-by-the-server";
const SYSTEM_RUSTUP_HOME: &str = "/usr/local/rustup";

/// Main function of the process. Gets its work from the standard input and prints `WorkerEvent`s.
pub fn run(worker_dir: &Path) -> Result<(), String> {
    // Without memory, the kernel ends the build and not the main process of the worker
    let _ = std::fs::write("/proc/self/oom_score_adj", "500");
    let mut line = String::new();
    std::io::stdin()
        .lock()
        .take(MAX_MESSAGE_BYTES)
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    let message = serde_json::from_str(&line).map_err(|e| format!("invalid job: {}", e))?;
    let layout = WorkerLayout::new(worker_dir);
    let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
    let result = match message {
        ServerMessage::Build(build) => run_build(&runtime, &layout, *build),
        ServerMessage::Clean { game_id } => {
            clean_game_in(&work_root(&layout, &game_id), &game_id)
        }
        ServerMessage::Stop | ServerMessage::Ping => Err("invalid job".to_string()),
    };
    let event = WorkerEvent::Result { error: result.err() };
    runtime
        .block_on(write_message(&mut tokio::io::stdout(), &event))
        .map_err(|e| e.to_string())
}

fn work_root(layout: &WorkerLayout, game_id: &str) -> WorkRoot {
    WorkRoot { dir: layout.game_root(game_id), protected: Vec::new() }
}

fn run_build(
    runtime: &tokio::runtime::Runtime,
    layout: &WorkerLayout,
    build: WorkerBuild,
) -> Result<(), String> {
    let root = work_root(layout, &build.game_id);
    let job_dir = root.dir.join(&build.game_id);
    if build.is_first {
        prepare_job_in(&root, &build.game_id)?;
    }
    let proxy_port = open_bridge(runtime, Path::new(DEFAULT_EGRESS_SOCKET))?;
    let model_port = match &build.model_socket {
        Some(socket) => Some(open_bridge(runtime, socket)?),
        None => None,
    };
    let opencode_home = job_dir.join(TMP_DIR).join("home/opencode");
    prepare_environment(&job_dir, proxy_port)?;
    if let Some(port) = model_port {
        let config = opencode_config(port, &build.opencode_model);
        std::env::set_var("OPENCODE_CONFIG_CONTENT", config);
    }

    let (raw_tx, raw_rx) = mpsc::channel(256);
    let (step_tx, step_rx) = mpsc::channel(256);
    let request = BuildRequest {
        game_id: build.game_id,
        console_id: build.console_id,
        game_title: build.game_title,
        title_id: build.title_id,
        repo_url: build.repo_url,
        commit_hash: build.commit_hash,
        version: build.version,
        strategy: build.strategy,
        rom_path: build.rom_path,
        keys_dir: build.keys_dir,
        firmware_path: build.firmware_path,
        firmware_keys: build.firmware_keys,
        work_dir: root.dir,
        opencode_home,
        opencode_token: model_port.map(|_| PLACEHOLDER_TOKEN.to_string()),
        opencode_model: build.opencode_model,
        opencode_fallback_model: build.opencode_fallback_model,
        // WorkerRunner validates that only OpenCode (CLI) jobs are dispatched through ModelGateway.
        ai_provider: AiProviderId::Opencode,
        ai_transport: AiTransportMode::Cli,
        target_os: build.target_os,
        gpu_vendor: build.gpu_vendor,
        cpu_cores: build.cpu_cores,
        memory_limit_mb: read_memory_limit().map(|bytes| bytes / (1024 * 1024)),
        simulate: false,
        cancel: Default::default(),
        full_log: Arc::new(BuildLog::forwarding(raw_tx)),
        metrics_tx: None,
    };
    runtime.block_on(async {
        let printer = tokio::spawn(print_events(raw_rx, step_rx, tokio::io::stdout()));
        let result = LocalSubprocessRunner.run_build(request, step_tx).await;
        // Ends when the build has dropped both senders
        let _ = printer.await;
        result.map(|_| ())
    })
}

fn open_bridge(runtime: &tokio::runtime::Runtime, socket: &Path) -> Result<u16, String> {
    runtime.block_on(async {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .map_err(|e| format!("cannot open a local port: {}", e))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        tokio::spawn(bridge_to_socket(listener, socket.to_path_buf()));
        Ok(port)
    })
}

async fn print_events<W: AsyncWrite + Unpin>(
    mut raw_rx: mpsc::Receiver<String>,
    mut step_rx: mpsc::Receiver<BuildProgress>,
    mut out: W,
) {
    loop {
        let event = tokio::select! {
            biased;
            Some(step) = step_rx.recv() => WorkerEvent::Step(step),
            Some(line) = raw_rx.recv() => WorkerEvent::Output(cut_line(&line).to_string()),
            else => return,
        };
        if write_message(&mut out, &event).await.is_err() {
            return;
        }
    }
}

/// Every tool must write in the folder of the game, because the rest is read-only or in memory,
/// and must go out through the proxy.
fn prepare_environment(job_dir: &Path, proxy_port: u16) -> Result<(), String> {
    let tmp = job_dir.join(TMP_DIR);
    let cache = job_dir.join(CACHE_DIR);
    let home = tmp.join("home");
    std::fs::create_dir_all(&home).map_err(|e| format!("cannot create {:?}: {}", home, e))?;
    let rustup = cache.join("rustup");
    prepare_rustup(&rustup).map_err(|e| format!("cannot prepare {:?}: {}", rustup, e))?;

    let proxy = format!("http://127.0.0.1:{}", proxy_port);
    let folders: [(&str, PathBuf); 6] = [
        ("HOME", home),
        ("TMPDIR", tmp),
        ("CARGO_HOME", cache.join("cargo")),
        ("RUSTUP_HOME", rustup),
        ("PIP_CACHE_DIR", cache.join("pip")),
        ("npm_config_cache", cache.join("npm")),
    ];
    for (name, folder) in folders {
        std::env::set_var(name, folder);
    }
    for name in ["HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy"] {
        std::env::set_var(name, &proxy);
    }
    for name in ["NO_PROXY", "no_proxy"] {
        std::env::set_var(name, "127.0.0.1,localhost");
    }
    std::env::set_var("NODE_USE_ENV_PROXY", "1");
    // Other protocols do not work through the proxy, and submodules often use them
    let rewrites = ["git://github.com/", "ssh://git@github.com/", "git@github.com:"];
    std::env::set_var("GIT_CONFIG_COUNT", rewrites.len().to_string());
    for (i, address) in rewrites.iter().enumerate() {
        std::env::set_var(format!("GIT_CONFIG_KEY_{}", i), "url.https://github.com/.insteadOf");
        std::env::set_var(format!("GIT_CONFIG_VALUE_{}", i), address);
    }
    std::env::set_var("GIT_TERMINAL_PROMPT", "0");
    Ok(())
}

/// A place of the game to install other versions of Rust, which uses the installed one meanwhile.
fn prepare_rustup(home: &Path) -> std::io::Result<()> {
    let toolchains = home.join("toolchains");
    std::fs::create_dir_all(&toolchains)?;
    let system = Path::new(SYSTEM_RUSTUP_HOME);
    let settings = home.join("settings.toml");
    if !settings.exists() {
        std::fs::copy(system.join("settings.toml"), settings)?;
    }
    for entry in std::fs::read_dir(system.join("toolchains"))?.flatten() {
        let link = toolchains.join(entry.file_name());
        if std::fs::symlink_metadata(&link).is_err() {
            std::os::unix::fs::symlink(entry.path(), link)?;
        }
    }
    Ok(())
}

/// Sends the requests of every provider to the gateway. The small model, which gives a title to the
/// session, must be one of the job too.
pub fn opencode_config(gateway_port: u16, model: &str) -> String {
    let providers: serde_json::Map<String, serde_json::Value> = PROVIDER_PATHS
        .iter()
        .map(|(name, path)| {
            let url = format!("http://127.0.0.1:{}/{}", gateway_port, path);
            (name.to_string(), serde_json::json!({ "options": { "baseURL": url } }))
        })
        .collect();
    serde_json::json!({ "provider": providers, "small_model": model }).to_string()
}
