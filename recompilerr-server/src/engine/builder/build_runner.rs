use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::process::Command;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::config::DEFAULT_WORKER_DIR;
use crate::data::model::ai_provider_id::AiProviderId;
use crate::data::model::ai_transport_mode::AiTransportMode;
use crate::data::model::build_metrics::BuildMetrics;
use crate::data::model::build_strategy::BuildStrategy;
use crate::data::model::console_id::ConsoleId;
use crate::data::model::firmware_keys_check::FirmwareKeysCheck;
use crate::data::model::firmware_keys_status::FirmwareKeysStatus;
use crate::data::model::game::Game;
use crate::data::model::gpu_vendor::GpuVendor;
use crate::data::model::job_log::JobLog;
use crate::data::model::target_os::TargetOs;
use crate::engine::ai::ai_provider_registry::{apply_isolated_cli_env, AiProviderRegistry};
use crate::engine::ai::opencode_fallback::{
    classify_fallback_reason, format_fallback_log, resolve_fallback_model,
};
use crate::engine::ai::opencode_provider::OpenCodeProvider;
use crate::engine::builder::api_build_agent::run_api_build_agent;
use crate::engine::builder::build_log::BuildLog;
use crate::engine::builder::build_output_reader::BuildOutputReader;
use crate::engine::builder::build_phase::PHASE_MARKERS_PROMPT;
use crate::engine::builder::build_refusal::{strip_leading_tags, BuildRefusal, REFUSAL_RULE};
use crate::engine::builder::container_cpu_sampler::spawn_container_cpu_sampler;
use crate::engine::builder::docker_containers::{
    container_label, create_container, has_image, load_or_create_server_id, remove_container,
    remove_leftover_containers,
};
use crate::engine::builder::staged_files::{create_staged_dir, describe_skipped, list_staged_files};
use crate::engine::builder::system_data_check::SystemDataCheck;
use crate::engine::builder::work_cleaner::{self, CACHE_DIR, REPO_DIR, REPOS_DIR, TMP_DIR};
use crate::engine::builder::process_tree::ProcessTree;
use crate::util::app_logger;
use crate::util::cpu_usage::{compute_cpu_cores_used, read_pids_cpu_usage_usec};
use crate::util::prompt_input::write_while;
use crate::util::system_cpu_count::detect_available_cpus;

#[derive(Debug, Clone)]
pub struct BuildRequest {
    pub game_id: String,
    pub console_id: ConsoleId,
    pub game_title: String,
    pub title_id: String,
    pub repo_url: Option<String>,
    pub commit_hash: String,
    pub version: String,
    pub strategy: Option<BuildStrategy>,
    pub rom_path: Option<PathBuf>,
    pub keys_dir: Option<PathBuf>,
    /// `.zip` with the firmware of the console. Builds only read it.
    pub firmware_path: Option<PathBuf>,
    /// Whether the keys open that firmware
    pub firmware_keys: FirmwareKeysCheck,
    pub work_dir: PathBuf,
    pub opencode_home: PathBuf,
    pub opencode_token: Option<String>,
    pub opencode_model: String,
    pub opencode_fallback_model: String,
    pub ai_provider: AiProviderId,
    pub ai_transport: AiTransportMode,
    pub target_os: TargetOs,
    pub gpu_vendor: Option<GpuVendor>,
    pub cpu_cores: u32,
    /// Of all the processes of the build together. Only known in the build worker.
    pub memory_limit_mb: Option<u64>,
    pub simulate: bool,
    /// Stops the build with all its processes.
    pub cancel: CancellationToken,
    pub full_log: Arc<BuildLog>,
    /// Optional ephemeral channel for real-time CPU usage telemetry (never persisted to SQLite).
    pub metrics_tx: Option<mpsc::Sender<BuildMetrics>>,
}

/// `phase_index` of a running build, after the preparation
const BUILDING_PHASE: u8 = 3;

pub const BUILD_CANCELLED: &str = "build cancelled";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildProgress {
    pub progress: u8,
    pub phase_index: u8,
    pub label: String,
    /// Nothing tells how far this step is
    pub indeterminate: bool,
    pub log: Option<JobLog>,
}

#[derive(Debug, Clone)]
pub struct BuildOutput {
    pub staged_dir: Option<PathBuf>,
    pub logs: Vec<JobLog>,
}

#[async_trait]
pub trait BuildRunner: Send + Sync {
    fn mode_name(&self) -> &'static str;

    /// Whether builds are kept apart from the data of the server and from each other.
    fn isolates_builds(&self) -> bool {
        false
    }

    /// `None` if this runner does not use a worker.
    fn worker_online(&self) -> Option<bool> {
        None
    }

    /// `None` if the settings decide it.
    fn max_parallel_builds(&self) -> Option<usize> {
        None
    }

    /// Waits until a build can start. The game stays queued meanwhile.
    async fn wait_until_ready(&self) -> Result<(), String> {
        Ok(())
    }

    /// Called once when the job of a game ends, after its last build.
    async fn finish_job(&self, _game_id: &str) {}

    /// Deletes what this runner keeps of a game: it was deleted, or its cache has to go. No job of
    /// the game is running.
    async fn remove_game(&self, _game_id: &str) {}

    /// Where this runner builds a game, if it is not the work folder of the game.
    fn own_build_dir(&self, _game_id: &str) -> Option<PathBuf> {
        None
    }

    /// Bytes of the files that this runner has copied for the running job of a game, on the disk of
    /// `own_build_dir`.
    fn input_bytes(&self, _game_id: &str) -> u64 {
        0
    }

    /// Whether this runner still has to clean what an interrupted build of a game left, so its
    /// folder must not be deleted now.
    fn is_cleaning(&self, _game_id: &str) -> bool {
        false
    }

    /// Stops what the builds of a previous run of the server left running. Call it before any
    /// build starts.
    async fn remove_leftovers(&self) {}

    async fn run_build(
        &self,
        req: BuildRequest,
        progress_tx: mpsc::Sender<BuildProgress>,
    ) -> Result<BuildOutput, String>;
}

pub struct LocalSubprocessRunner;

pub struct DockerRunner {
    image: String,
    /// `None` if it cannot be stored: then no container is ever recognised as a leftover.
    server_id: Option<String>,
    /// The `docker` client
    docker: String,
    cpu_sample_interval: Duration,
}

impl DockerRunner {
    pub fn new(data_dir: &Path) -> Self {
        let image = std::env::var("RECOMPILERR_DOCKER_BUILD_IMAGE")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "debian:bookworm-slim".to_string());
        let server_id = load_or_create_server_id(data_dir)
            .map_err(|e| {
                app_logger::warn("DockerRunner::new", &format!("cannot store server ID: {}", e))
            })
            .ok();
        Self {
            image,
            server_id,
            docker: "docker".to_string(),
            cpu_sample_interval: CPU_SAMPLE_INTERVAL,
        }
    }

    /// Replaces the `docker` client and how often it is asked for the CPU use (tests).
    pub fn with_docker_client(mut self, docker: impl Into<String>, interval: Duration) -> Self {
        self.docker = docker.into();
        self.cpu_sample_interval = interval;
        self
    }
}

/// `worker_dir` is the folder shared with the build worker, if there is one. With a worker, builds
/// never run without isolation: if it does not work, they fail.
pub fn create_build_runner(
    mode: &str,
    data_dir: &Path,
    worker_dir: Option<&Path>,
) -> Arc<dyn BuildRunner> {
    let docker_sock_exists = Path::new("/var/run/docker.sock").exists();
    let mode = mode.trim().to_lowercase();
    let log = |msg: &str| app_logger::info("create_build_runner", msg);
    match (mode.as_str(), worker_dir) {
        ("worker", dir) => {
            log("using WorkerRunner");
            return create_worker_runner(dir.unwrap_or(Path::new(DEFAULT_WORKER_DIR)));
        }
        ("local" | "docker", _) | (_, None) => {}
        (_, Some(dir)) => {
            log("RECOMPILERR_WORKER_DIR is set -> WorkerRunner");
            return create_worker_runner(dir);
        }
    }
    app_logger::warn(
        "create_build_runner",
        "BUILDS ARE NOT ISOLATED: the code of the projects can read the data of this server. \
         Add the build worker of the current docker-compose.yml to isolate them (see SECURITY.md).",
    );
    match mode.as_str() {
        "docker" if !docker_sock_exists => {
            app_logger::warn(
                "create_build_runner",
                "RECOMPILERR_BUILD_RUNNER=docker requested, but /var/run/docker.sock not found; falling back to LocalSubprocessRunner",
            );
            Arc::new(LocalSubprocessRunner)
        }
        "local" => {
            log("using LocalSubprocessRunner");
            Arc::new(LocalSubprocessRunner)
        }
        _ if docker_sock_exists => {
            log("/var/run/docker.sock detected -> DockerRunner");
            Arc::new(DockerRunner::new(data_dir))
        }
        _ => {
            log("docker socket not available -> LocalSubprocessRunner fallback");
            Arc::new(LocalSubprocessRunner)
        }
    }
}

#[cfg(target_os = "linux")]
fn create_worker_runner(dir: &Path) -> Arc<dyn BuildRunner> {
    use crate::engine::worker::worker_layout::WorkerLayout;
    use crate::engine::worker::worker_runner::WorkerRunner;

    Arc::new(WorkerRunner::new(WorkerLayout::new(dir), Default::default()))
}

#[cfg(not(target_os = "linux"))]
fn create_worker_runner(_dir: &Path) -> Arc<dyn BuildRunner> {
    Arc::new(RefusingRunner)
}

/// Where the worker does not exist: it was asked for, so nothing is built without it.
#[cfg(not(target_os = "linux"))]
struct RefusingRunner;

#[cfg(not(target_os = "linux"))]
#[async_trait]
impl BuildRunner for RefusingRunner {
    fn mode_name(&self) -> &'static str {
        "worker"
    }

    async fn run_build(
        &self,
        _req: BuildRequest,
        _progress_tx: mpsc::Sender<BuildProgress>,
    ) -> Result<BuildOutput, String> {
        Err("The build worker only works on Linux.".to_string())
    }
}

pub async fn run_simulated_pipeline(
    runner_label: &str,
    req: &BuildRequest,
    progress_tx: &mpsc::Sender<BuildProgress>,
) -> Result<BuildOutput, String> {
    let staged_dir = req
        .work_dir
        .join(&req.game_id)
        .join(format!("staged-{}", req.target_os.as_str()));
    create_staged_dir(&staged_dir)?;

    let mut logs = Vec::new();
    let steps = [
        (
            20u8,
            2u8,
            0.48_f32,
            format!("Preparing {} workspace...", req.target_os.short_label()),
            format!(
                "[{}] Allocated {} CPU core(s) in isolated workspace for {} ({}) [{}].",
                runner_label,
                req.cpu_cores,
                req.game_title,
                req.title_id,
                req.target_os.display_name()
            ),
        ),
        (
            45u8,
            3u8,
            0.78_f32,
            format!("Compiling {} · 45%", req.target_os.short_label()),
            format!(
                "[Recomp] Lifting AArch64 NSO symbols -> C++20 IR ({} threads)...",
                req.cpu_cores
            ),
        ),
        (
            72u8,
            3u8,
            0.90_f32,
            format!("Compiling {} · 72%", req.target_os.short_label()),
            format!(
                "[Clang] Compiling static object batches for {} target (project build flags)...",
                req.target_os.short_label()
            ),
        ),
        (
            90u8,
            4u8,
            0.62_f32,
            format!("Packaging {} portable .zip...", req.target_os.short_label()),
            "[Linker] Linked portable Vulkan + SDL runtime (0 warnings).".to_string(),
        ),
    ];

    for (pct, phase, cpu_fraction, label, msg) in steps {
        tokio::select! {
            _ = req.cancel.cancelled() => return Err(BUILD_CANCELLED.to_string()),
            _ = tokio::time::sleep(Duration::from_millis(250)) => {}
        }
        if let Some(metrics_tx) = &req.metrics_tx {
            let cores_used = req.cpu_cores.max(1) as f32 * cpu_fraction;
            let _ = metrics_tx.try_send(BuildMetrics::from_cores(
                &req.game_id,
                cores_used,
                req.cpu_cores,
            ));
        }
        let entry = JobLog::now("info", msg);
        logs.push(entry.clone());
        let _ = progress_tx
            .send(BuildProgress {
                progress: pct,
                phase_index: phase,
                label,
                indeterminate: false,
                log: Some(entry),
            })
            .await;
    }

    let slug = Game::slugify(&req.game_title);
    let exe_name = match req.target_os {
        TargetOs::Windows => format!("{}.exe", slug),
        TargetOs::Linux => format!("{}.sh", slug),
        TargetOs::Steamdeck => format!("{}-SteamDeck.sh", slug),
        TargetOs::Macos => format!("{}.command", slug),
    };

    let exe_content = match req.target_os {
        TargetOs::Windows => format!(
            "MZ-RECOMPILERR-PORTABLE\nTitle={}\nTitleID={}\nVersion={}\nCommit={}\nRunner={}\nTarget={}\n",
            req.game_title,
            req.title_id,
            req.version,
            req.commit_hash,
            runner_label,
            req.target_os.as_str()
        ),
        TargetOs::Steamdeck => format!(
            "#!/usr/bin/env bash\nset -euo pipefail\nSCRIPT_DIR=\"$(cd \"$(dirname \"$0\")\" && pwd)\"\nmkdir -p \"$SCRIPT_DIR/recompilerr-saves/shaders\"\nexport XDG_DATA_HOME=\"$SCRIPT_DIR/recompilerr-saves\"\nexport XDG_CONFIG_HOME=\"$SCRIPT_DIR/recompilerr-saves\"\nexport XDG_CACHE_HOME=\"$SCRIPT_DIR/recompilerr-saves/shaders\"\nexport LD_LIBRARY_PATH=\"$SCRIPT_DIR/lib:${{LD_LIBRARY_PATH:-}}\"\necho \"Launching {} [Steam Deck Zen 2 · {} @ {}]\"\n",
            req.game_title, req.version, req.commit_hash
        ),
        TargetOs::Linux => format!(
            "#!/usr/bin/env bash\nset -euo pipefail\nSCRIPT_DIR=\"$(cd \"$(dirname \"$0\")\" && pwd)\"\nmkdir -p \"$SCRIPT_DIR/recompilerr-saves\"\nexport XDG_DATA_HOME=\"$SCRIPT_DIR/recompilerr-saves\"\nexport XDG_CONFIG_HOME=\"$SCRIPT_DIR/recompilerr-saves\"\nexport LD_LIBRARY_PATH=\"$SCRIPT_DIR/lib:${{LD_LIBRARY_PATH:-}}\"\necho \"Launching {} [Linux x86_64 · {} @ {}]\"\n",
            req.game_title, req.version, req.commit_hash
        ),
        TargetOs::Macos => format!(
            "#!/usr/bin/env sh\necho \"Launching {} [macOS · {} @ {}]\"\n",
            req.game_title, req.version, req.commit_hash
        ),
    };
    std::fs::write(staged_dir.join(&exe_name), exe_content)
        .map_err(|e| format!("write staged launcher failed: {}", e))?;

    let readme = format!(
        "{} ({})\nVersion: {} ({})\nTarget: {}\nPortable package built by Recompilerr ({}).\nUnzip and run {} directly — no installation required.\nSaved games live in ./recompilerr-saves/.\n",
        req.game_title,
        req.title_id,
        req.version,
        req.commit_hash,
        req.target_os.display_name(),
        runner_label,
        exe_name
    );
    std::fs::write(staged_dir.join("README.txt"), readme)
        .map_err(|e| format!("write staged readme failed: {}", e))?;

    let ok_log = JobLog::now(
        "ok",
        format!(
            "[{}] Staged {} portable payload ({}) ready for zip packaging.",
            runner_label,
            req.target_os.short_label(),
            exe_name
        ),
    );
    logs.push(ok_log.clone());
    let _ = progress_tx
        .send(BuildProgress {
            progress: 95,
            phase_index: 4,
            label: "Finalizing portable archive...".to_string(),
            indeterminate: false,
            log: Some(ok_log),
        })
        .await;

    Ok(BuildOutput {
        staged_dir: Some(staged_dir),
        logs,
    })
}

pub fn configured_build_timeout() -> Option<u64> {
    std::env::var("RECOMPILERR_BUILD_TIMEOUT_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|&secs| secs > 0)
}

fn normalize_git_url(url: &str) -> String {
    url.trim()
        .trim_end_matches('/')
        .trim_end_matches(".git")
        .to_ascii_lowercase()
}

/// Stable, filesystem-safe slug for a git repository URL (e.g., `owner--repo`).
pub fn repo_workspace_slug(repo_url: &str) -> String {
    let norm = normalize_git_url(repo_url);
    let tail = norm
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(&norm);
    let segments: Vec<&str> = tail
        .split(['/', ':'])
        .filter(|s| !s.is_empty())
        .collect();
    let raw = if segments.len() >= 2 {
        format!(
            "{}--{}",
            segments[segments.len() - 2],
            segments[segments.len() - 1]
        )
    } else {
        segments.last().copied().unwrap_or("repo").to_string()
    };
    let mut slug = String::with_capacity(raw.len().min(80));
    for ch in raw.chars() {
        if slug.len() >= 80 {
            break;
        }
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            slug.push(ch.to_ascii_lowercase());
        } else {
            slug.push('_');
        }
    }
    let trimmed = slug.trim_matches(|c| c == '-' || c == '_').to_string();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        "repo".to_string()
    } else {
        trimmed
    }
}

/// Returns the repo-keyed checkout directory (`<job_dir>/repos/<owner--repo>`) so platforms
/// sharing one repository reuse the same shallow clone & incremental caches, while divergent
/// repositories never collide.
pub fn repo_checkout_dir(job_dir: &Path, repo_url: Option<&str>) -> PathBuf {
    match repo_url.map(str::trim).filter(|s| !s.is_empty()) {
        Some(url) => job_dir.join(REPOS_DIR).join(repo_workspace_slug(url)),
        None => job_dir.join(REPO_DIR),
    }
}

/// Checks whether `repo_dir` has an `origin` remote matching `expected_url` by reading
/// `.git/config` in pure Rust without invoking `git` or following symlinks.
pub fn is_same_git_repo(game_dir: &Path, repo_dir: &Path, expected_url: &str) -> bool {
    work_cleaner::read_safe_git_origin_url(game_dir, repo_dir)
        .is_some_and(|actual| normalize_git_url(&actual) == normalize_git_url(expected_url))
}

const CPU_SAMPLE_INTERVAL: Duration = Duration::from_secs(2);

async fn sample_tree_cpu_usec(tree: &Arc<ProcessTree>) -> Option<u64> {
    let tree = Arc::clone(tree);
    tokio::task::spawn_blocking(move || {
        let pids = tree.pids();
        read_pids_cpu_usage_usec(&pids)
    })
    .await
    .ok()
    .flatten()
}

fn spawn_process_tree_cpu_sampler(
    tree: Arc<ProcessTree>,
    game_id: String,
    cpu_cores: u32,
    metrics_tx: mpsc::Sender<BuildMetrics>,
    stop: CancellationToken,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(CPU_SAMPLE_INTERVAL);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut prev = sample_tree_cpu_usec(&tree)
            .await
            .map(|usec| (usec, std::time::Instant::now()));
        // Consume the immediate first tick so the first emitted sample waits one full interval.
        interval.tick().await;
        loop {
            tokio::select! {
                biased;
                _ = stop.cancelled() => break,
                _ = interval.tick() => {
                    let Some(curr_usec) = sample_tree_cpu_usec(&tree).await else {
                        continue;
                    };
                    if stop.is_cancelled() {
                        break;
                    }
                    let now = std::time::Instant::now();
                    if let Some((prev_usec, prev_at)) = prev {
                        let elapsed = now.saturating_duration_since(prev_at).as_secs_f64();
                        let cores = compute_cpu_cores_used(prev_usec, curr_usec, elapsed);
                        let metrics = BuildMetrics::from_cores(&game_id, cores, cpu_cores);
                        let _ = metrics_tx.try_send(metrics);
                    }
                    prev = Some((curr_usec, now));
                }
            }
        }
    })
}

/// `prompt` goes to the standard input of the command.
#[allow(clippy::too_many_arguments)]
async fn execute_logged_command(
    mut cmd: Command,
    prompt: Option<&str>,
    req: &BuildRequest,
    progress_tx: &mpsc::Sender<BuildProgress>,
    metrics_tx: Option<&mpsc::Sender<BuildMetrics>>,
    logs: &mut Vec<JobLog>,
    progress_pct: u8,
    phase_index: u8,
    stage_label: &str,
    timeout_secs: Option<u64>,
) -> Result<(), String> {
    cmd.stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    if prompt.is_some() {
        cmd.stdin(std::process::Stdio::piped());
    }

    if req.cancel.is_cancelled() {
        return Err(BUILD_CANCELLED.to_string());
    }
    let (mut child, tree) = ProcessTree::spawn(&mut cmd)
        .map_err(|e| format!("failed to spawn build process: {}", e))?;
    let tree = Arc::new(tree);

    let sampler_stop = req.cancel.child_token();
    let _sampler_stop_guard = sampler_stop.clone().drop_guard();
    let sampler_task = metrics_tx.map(|tx| {
        spawn_process_tree_cpu_sampler(
            Arc::clone(&tree),
            req.game_id.clone(),
            req.cpu_cores,
            tx.clone(),
            sampler_stop.clone(),
        )
    });

    let stdin_pipe = child.stdin.take();
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let reader = BuildOutputReader::new(
        BuildProgress {
            progress: progress_pct,
            phase_index,
            label: stage_label.to_string(),
            // Only the phase markers tell how a build goes
            indeterminate: phase_index == BUILDING_PHASE,
            log: None,
        },
        progress_tx.clone(),
        Arc::clone(&req.full_log),
    );
    let out_task = tokio::spawn(reader.clone().read(stdout_pipe));
    let err_task = tokio::spawn(reader.read(stderr_pipe));

    let timeout = async {
        match timeout_secs {
            Some(secs) => tokio::time::sleep(Duration::from_secs(secs)).await,
            None => std::future::pending().await,
        }
    };
    let result = tokio::select! {
        result = write_while(stdin_pipe, prompt.unwrap_or_default(), child.wait()) => {
            Ok(result.map_err(|e| format!("failed waiting for build process: {}", e))?)
        }
        _ = req.cancel.cancelled() => Err(BUILD_CANCELLED.to_string()),
        _ = timeout => {
            Err(format!("build process timed out after {}s", timeout_secs.unwrap_or_default()))
        }
    };
    sampler_stop.cancel();
    if let Some(task) = sampler_task {
        let _ = task.await;
    }
    let status = match result {
        Ok(status) => status,
        Err(reason) => {
            tree.stop().await;
            let _ = child.kill().await;
            return Err(reason);
        }
    };

    let out_logs = out_task.await.unwrap_or_default();
    let err_logs = err_task.await.unwrap_or_default();
    let detail = if !status.success() {
        let find_detail = |source: &std::collections::VecDeque<JobLog>| {
            source
                .iter()
                .rev()
                .find(|l| l.level == "error")
                .or_else(|| {
                    // Not a clear error, but better than the last line
                    source.iter().rev().find(|l| {
                        let msg = l.msg.to_ascii_lowercase();
                        msg.contains("error") || msg.contains("fatal")
                    })
                })
                .or_else(|| source.back())
                .map(|l| l.msg.clone())
        };
        find_detail(&err_logs)
            .or_else(|| find_detail(&out_logs))
            .unwrap_or_else(|| format!("exit status: {}", status))
    } else {
        String::new()
    };

    JobLog::append_capped(logs, out_logs.into_iter().chain(err_logs));

    if !status.success() {
        return Err(format!("build failed ({}): {}", status, detail));
    }

    Ok(())
}

pub fn wrap_cpu_limited_command(cores: u32, program: &str, args: &[String]) -> Command {
    wrap_cpu_limited_command_with_max(cores, detect_available_cpus(), program, args)
}

/// Wraps a command with `nice`, `ionice`, and `taskset`, clamping `cores` to `1..=max_cores.max(1)`
/// so `taskset` never receives out-of-range CPU indices.
pub fn wrap_cpu_limited_command_with_max(
    cores: u32,
    max_cores: u32,
    program: &str,
    args: &[String],
) -> Command {
    let clamped_cores = cores.clamp(1, max_cores.max(1));
    let ionice = (cfg!(target_os = "linux") && Path::new("/usr/bin/ionice").exists())
        .then_some(Path::new("/usr/bin/ionice"));
    let taskset = (cfg!(target_os = "linux") && Path::new("/usr/bin/taskset").exists())
        .then_some(Path::new("/usr/bin/taskset"));
    wrap_cpu_limited_command_with(clamped_cores, program, args, ionice, taskset)
}

pub fn wrap_cpu_limited_command_with(
    cores: u32,
    program: &str,
    args: &[String],
    ionice_bin: Option<&Path>,
    taskset_bin: Option<&Path>,
) -> Command {
    if !cfg!(unix) {
        let mut c = Command::new(program);
        c.args(args);
        return c;
    }

    let mut c = Command::new("nice");
    c.args(["-n", "10"]);
    if let Some(ionice) = ionice_bin {
        // Idle I/O class, so that the server's own disk access goes first; -t runs the build
        // anyway where the priority cannot be set
        c.arg(ionice).args(["-t", "-c", "3"]);
    }
    if let Some(taskset) = taskset_bin {
        c.arg(taskset)
            .args(["-c", &format!("0-{}", cores.max(1) - 1)]);
    }
    c.arg(program).args(args);
    c
}

/// The folders of the job for game data (deleted at the end) and for tools and objects (kept).
fn job_folders(staged_dir: &Path) -> (PathBuf, PathBuf) {
    let job_dir = staged_dir.parent().unwrap_or(staged_dir);
    let job_dir = std::path::absolute(job_dir).unwrap_or_else(|_| job_dir.to_path_buf());
    (job_dir.join(TMP_DIR), job_dir.join(CACHE_DIR))
}

fn work_folders_prompt(staged_dir: &Path) -> String {
    let (tmp, cache) = job_folders(staged_dir);
    format!(
        "\n\nWORKING FILES (mandatory):\n\
         - Put EVERYTHING extracted or decrypted from the ROM (NSP/NCA, exefs, romfs, assets) and any copy of the keys in `$RECOMPILERR_TMP_DIR` ({}). Never put it in the repository, `/tmp` or any other folder. It is deleted when the build ends.\n\
         - Put downloaded tools and reusable object files that live outside the repository in `$RECOMPILERR_CACHE_DIR` ({}). It is kept for the next build, so never put game data there.\n\
         - Any other folder you create outside the repository is deleted.\n\
         - Links in `$RECOMPILERR_OUT_DIR` must be relative and lead to files of that same folder. Copy any other file instead of linking it, or the build fails.",
        tmp.display(),
        cache.display()
    )
}

/// Data of the console itself, apart from the game: only some projects use it, and not all of those
/// need it. What to tell the user about it is in `SystemDataCheck::prompt`, at the end.
pub fn system_data_prompt(req: &BuildRequest) -> String {
    let console = req.console_id.display_name();
    let keys = match (req.firmware_keys.status, &req.firmware_keys.needed_key) {
        (FirmwareKeysStatus::Match, _) => {
            "\n- The server checked that the keys file has every key that this firmware needs, but not that their values are right. If a tool or a script says that the keys are wrong, or extracts nothing, the likely cause is the tool, how it is used or a line of the file that it does not accept, not the version of the keys. Look for it there, and try another version of the tool or another tool.".to_string()
        }
        (FirmwareKeysStatus::Mismatch, Some(key)) => format!(
            "\n- The server checked the keys file: `{key}` is missing, so a part of this firmware cannot be opened. Use what the other keys open."
        ),
        _ => String::new(),
    };
    let firmware = match &req.firmware_path {
        Some(path) => format!(
            "The user uploaded their own {console} firmware for this: the read-only `.zip` {} (also in $RECOMPILERR_FIRMWARE_PATH). If the project can use system data, you MUST try to extract it before you choose a mode without it. Unpack the archive in `$RECOMPILERR_TMP_DIR`, extract only what the game needs with the console keys in `$RECOMPILERR_KEYS_DIR`, and put that where the game looks for it in the final package. No tool for this is installed: get the one that the project uses, or build one such as hactool, in `$RECOMPILERR_CACHE_DIR`. Check that the extracted files exist and are not empty, because some tools exit with 0 when they cannot decrypt.{keys}\n\
             - Use a mode without that data only if you cannot extract it, the project itself advises against it, or the game does not work with it.",
            path.display()
        ),
        None => format!("No {console} firmware is configured, so $RECOMPILERR_FIRMWARE_PATH is not set."),
    };
    format!(
        "\n\nCONSOLE SYSTEM DATA:\n\
         - Check in the documentation, the setup scripts and the code of the project whether the game can use data of the console's own system at run time (for example system titles, Mii data or shared fonts), also if it is optional or there is another mode without it, and whether it can START without it. Most projects use none: then unpack nothing, and only the LAST ANSWER below is left to do.\n\
         - {firmware}\n\
         - The game CANNOT start without that data, and you do not have it: do not package it. Print ONE line `BUILD_BLOCKED: SYSTEM_DATA: <reason>`, with the reason that the LAST ANSWER asks for, and exit with non-zero status (`exit 1`).\n\
         - The game starts without that data, but something does not work or works in another way: build it anyway, and say it in the README of the package and in the LAST ANSWER.\n\
         - NEVER put the firmware archive, its original system files or any key in `$RECOMPILERR_OUT_DIR`, `$RECOMPILERR_CACHE_DIR` or the repository, and never print their content. Never download firmware or keys, and never say where to download them.",
    )
}

/// The faults that only appear when the game runs. Only what the agent is sure of may fail the build:
/// this container has no graphics card, so a good game can also fail here.
pub fn start_check_prompt(target_os: TargetOs) -> &'static str {
    match target_os {
        TargetOs::Linux | TargetOs::Steamdeck => "\n\nSTART CHECK (mandatory, once the package is complete):\n\
             - A package can look right and still have a missing library or show only a black screen. Start its launcher with `recompilerr-try-start --seconds 60 <launcher>`, and give that command 60 seconds more than its own limit. It runs the game in a virtual display, ends all its processes, says how it ended and whether the screen was empty, and leaves `log.txt` and `screen.png` in `$RECOMPILERR_TMP_DIR/try-start/`. Never start the game in any other way.\n\
             - Read the whole log. Look for missing libraries, shaders that do not compile, draws that are skipped, missing data and crashes. Correct their cause in the project or in the package, and start the finished package again. Never hide a message or change what the game does only to pass this check.\n\
             - The display has no graphics card: Vulkan (lavapipe) and OpenGL (llvmpipe) run on the CPU. There is no sound, controller or network either. A game that does not accept that device, asks for a feature that it lacks, is too slow (try up to `--seconds 300`) or waits for the player has NO fault. An empty screen alone is not proof of one.\n\
             - If you cannot find out whether the game works, for one of those reasons or because the command does not exist, print a line `START_NOT_CHECKED: <reason>` and finish the build normally.\n\
             - ONLY for a clear fault that would happen on every computer and that you cannot correct (for example, every shader fails to compile, or a library or a data file is missing): as your last step, print ONE line `BUILD_BLOCKED: DOES_NOT_START: <reason>` and exit with non-zero status (`exit 1`). If the reason is missing data of the console, follow CONSOLE SYSTEM DATA instead.",
        TargetOs::Windows => "\n\nFINAL CHECK (mandatory, once the package is complete):\n\
             - This container cannot start Windows programs, so check what can be seen without that. List what each `.exe` and `.dll` of the package imports with `x86_64-w64-mingw32-objdump -p <file> | grep 'DLL Name'`. Every DLL must be part of Windows or be in the package next to the `.exe`: the ones of MinGW (`libstdc++-6.dll`, `libgcc_s_seh-1.dll`, `libwinpthread-1.dll`) and SDL are not part of Windows.\n\
             - If the game compiles GLSL shaders while it runs, check that the shader compiler that it includes knows the extensions that they use. An old one leaves a black screen. `glslc` in this container is a current one.",
        TargetOs::Macos => "",
    }
}

/// Must not set compiler flags: the project decides them.
pub fn apply_build_env(cmd: &mut Command, req: &BuildRequest, staged_dir: &Path) {
    let cores = req.cpu_cores.max(1);
    // Builds run third-party code: never let them inherit server credentials.
    cmd.env_remove("GITHUB_TOKEN")
        .env_remove("RECOMPILERR_JWT_SECRET");
    cmd.env("CMAKE_BUILD_PARALLEL_LEVEL", cores.to_string())
        .env("MAKEFLAGS", format!("-j{}", cores))
        .env("CARGO_BUILD_JOBS", cores.to_string())
        .env("RAYON_NUM_THREADS", cores.to_string())
        .env("RECOMPILERR_GAME_TITLE", &req.game_title)
        .env("RECOMPILERR_CONSOLE_ID", req.console_id.as_str())
        .env("RECOMPILERR_TITLE_ID", &req.title_id)
        .env("RECOMPILERR_TARGET_OS", req.target_os.as_str())
        .env("RECOMPILERR_OUT_DIR", staged_dir);
    let (tmp_dir, cache_dir) = job_folders(staged_dir);
    cmd.env("RECOMPILERR_TMP_DIR", tmp_dir)
        .env("RECOMPILERR_CACHE_DIR", cache_dir);

    if let Some(vendor) = req.gpu_vendor {
        cmd.env("RECOMPILERR_GPU_VENDOR", vendor.as_str());
    }
    if let Some(limit) = req.memory_limit_mb {
        cmd.env("RECOMPILERR_MEMORY_LIMIT_MB", limit.to_string());
    }
    if let Some(rom) = &req.rom_path {
        cmd.env("RECOMPILERR_ROM_PATH", rom);
        cmd.env("RECOMPILERR_ROM_ZIP", rom);
    }
    if let Some(keys) = &req.keys_dir {
        cmd.env("RECOMPILERR_KEYS_DIR", keys);
    }
    if let Some(firmware) = &req.firmware_path {
        cmd.env("RECOMPILERR_FIRMWARE_PATH", firmware);
    }
    apply_isolated_cli_env(
        cmd,
        req.ai_provider,
        &req.opencode_home,
        req.opencode_token.as_deref(),
    );
}

fn extract_explicit_blocker(logs: &[JobLog]) -> Option<String> {
    logs.iter().rev().find_map(|entry| {
        let content = strip_leading_tags(&entry.msg);
        BuildRefusal::from_error(content).map(|_| content.to_string())
    })
}

/// Checks the output of a build whose command ended well. An agent can say that the game cannot start
/// and still leave a package with a real executable: what it says counts more.
fn verify_finished_build(
    staged_dir: &Path,
    target_os: TargetOs,
    logs: &[JobLog],
) -> Result<usize, String> {
    let blocker = extract_explicit_blocker(logs);
    let is_about_the_game = |reason: &String| {
        BuildRefusal::from_error(reason).is_some_and(|refusal| refusal.is_about_the_finished_game())
    };
    if let Some(reason) = blocker.clone().filter(is_about_the_game) {
        return Err(reason);
    }
    verify_staged_portable_output(staged_dir, target_os).map_err(|err| blocker.unwrap_or(err))
}

fn is_valid_windows_exe(mut file: File) -> bool {
    let mut magic = [0u8; 2];
    file.metadata().is_ok_and(|meta| meta.len() >= 1024)
        && file.read_exact(&mut magic).is_ok()
        && &magic == b"MZ"
}

fn is_valid_elf64_x86_64(mut file: File) -> bool {
    let mut hdr = [0u8; 20];
    if !file.metadata().is_ok_and(|meta| meta.len() >= 4096) || file.read_exact(&mut hdr).is_err() {
        return false;
    }
    // ELF magic (\x7fELF), EI_CLASS == 2 (64-bit), e_machine == 0x003E (x86_64, little-endian)
    &hdr[0..4] == b"\x7fELF" && hdr[4] == 2 && hdr[18] == 0x3e && hdr[19] == 0x00
}

pub fn verify_staged_portable_output(staged_dir: &Path, target_os: TargetOs) -> Result<usize, String> {
    if !staged_dir.exists() {
        return Err("Portable output directory ($RECOMPILERR_OUT_DIR) does not exist.".to_string());
    }

    let staged = list_staged_files(staged_dir)?;
    let file_count = staged.files.len();
    let with_skipped = |error: String| match describe_skipped(&staged.skipped) {
        Some(note) => format!("{} {}", error, note),
        None => error,
    };
    let mut found_valid_windows_exe = false;
    let mut found_valid_linux_elf = false;

    for file in &staged.files {
        let name = file.name.rsplit('/').next().unwrap_or_default();
        if target_os == TargetOs::Windows {
            if name.to_ascii_lowercase().ends_with(".exe") && is_valid_windows_exe(file.open()?) {
                found_valid_windows_exe = true;
            }
        } else if target_os.is_linux_based() {
            let is_shared_lib = name.ends_with(".so") || name.contains(".so.");
            if !is_shared_lib && is_valid_elf64_x86_64(file.open()?) {
                found_valid_linux_elf = true;
            }
        }
    }

    if file_count == 0 {
        return Err(with_skipped(
            "The build finished without creating any files in the portable output folder ($RECOMPILERR_OUT_DIR)."
                .to_string(),
        ));
    }

    if target_os == TargetOs::Windows && !found_valid_windows_exe {
        return Err(with_skipped(
            "No valid Windows PE executable (.exe) was created in the portable output. The project may require a native Windows environment, or the dump may not match the supported version."
                .to_string(),
        ));
    }

    if target_os.is_linux_based() && !found_valid_linux_elf {
        return Err(with_skipped(format!(
            "No valid x86_64 ELF binary for {} was created in the portable output. The project may be Windows-only, or a dependency may be missing.",
            target_os.display_name()
        )));
    }

    Ok(file_count)
}

/// Only asks for a release build. Extra compiler flags here would replace the ones of the project.
pub fn detect_deterministic_fallback_command(repo_dir: &Path, target_os: TargetOs) -> Result<String, String> {
    if repo_dir.join("Cargo.toml").exists() {
        return match target_os {
            TargetOs::Windows => Ok(
                "cargo build --release --target x86_64-pc-windows-gnu && find target/x86_64-pc-windows-gnu/release -maxdepth 1 -type f \\( -name '*.exe' -o -name '*.dll' \\) -exec cp {} \"$RECOMPILERR_OUT_DIR\"/ \\;"
                    .to_string(),
            ),
            TargetOs::Steamdeck => Ok(
                "cargo build --release --target-dir target-steamdeck && find target-steamdeck/release -maxdepth 1 -type f -executable ! -name '*.so*' -exec cp {} \"$RECOMPILERR_OUT_DIR\"/ \\;"
                    .to_string(),
            ),
            TargetOs::Linux | TargetOs::Macos => Ok(
                "cargo build --release --target-dir target-linux && find target-linux/release -maxdepth 1 -type f -executable ! -name '*.so*' -exec cp {} \"$RECOMPILERR_OUT_DIR\"/ \\;"
                    .to_string(),
            ),
        };
    }
    if repo_dir.join("CMakeLists.txt").exists() {
        return match target_os {
            TargetOs::Windows => Ok(
                "cmake -B build-win64 -G Ninja -DCMAKE_BUILD_TYPE=Release -DCMAKE_SYSTEM_NAME=Windows -DCMAKE_C_COMPILER=x86_64-w64-mingw32-gcc -DCMAKE_CXX_COMPILER=x86_64-w64-mingw32-g++ && cmake --build build-win64 && find build-win64 -type f \\( -name '*.exe' -o -name '*.dll' \\) -exec cp {} \"$RECOMPILERR_OUT_DIR\"/ \\;"
                    .to_string(),
            ),
            TargetOs::Steamdeck => Ok(
                "cmake -B build-steamdeck -G Ninja -DCMAKE_BUILD_TYPE=Release && cmake --build build-steamdeck && find build-steamdeck -maxdepth 3 -type f -executable ! -name '*.so*' ! -name '*.sh' -exec cp {} \"$RECOMPILERR_OUT_DIR\"/ \\;"
                    .to_string(),
            ),
            TargetOs::Linux | TargetOs::Macos => Ok(
                "cmake -B build-linux -G Ninja -DCMAKE_BUILD_TYPE=Release && cmake --build build-linux && find build-linux -maxdepth 3 -type f -executable ! -name '*.so*' ! -name '*.sh' -exec cp {} \"$RECOMPILERR_OUT_DIR\"/ \\;"
                    .to_string(),
            ),
        };
    }
    if repo_dir.join("Makefile").exists() {
        return Ok("make".to_string());
    }
    Err(
        "The repository does not use a standard build system (Cargo/CMake/Make), and no OpenCode CLI/token is configured to analyze it."
            .to_string(),
    )
}

/// What `system_libraries.rs` needs from a Linux package.
const SYSTEM_LIBRARIES_RULE: &str = "Include `libstdc++.so.6`, `libgcc_s.so.1`, `libX11*`, `libwayland*` and `libdrm*` if the game needs them. \
After the build, Recompilerr moves the libraries that graphics drivers also load to another folder, and adds a line to the root launcher \
that uses each of them only if the system has no copy or an older one than the game needs. \
So the root launcher must be a `sh` or `bash` script that keeps the previous value of `LD_LIBRARY_PATH`, as in the example below. \
Never start the game with a copied `ld-linux*`.";

/// Shared by the build prompts of every platform.
const PROJECT_BUILD_FLAGS_RULE: &str = "PROJECT BUILD FLAGS: Follow the project's own build recommendations. \
Use the compiler, optimization level, LTO setting and other flags from its Makefile, CMake files/presets, Cargo profiles, \
scripts or documentation, and do not raise them: no higher optimization level, and no LTO unless the project uses it. \
If the project recommends nothing, use the default release build of its build system. \
Generated recompilation code has huge functions that can take hours to compile at a higher level. \
Use a lower optimization level ONLY for a single file that fails to compile or takes too long, and keep the project's level for all other files. \
Whenever you deviate from the project's flags for any reason, print a line `BUILD_FLAGS_CHANGED: <file or target>: <old flags> -> <new flags>: <reason>`.";

/// A line of the prompt, or nothing if the limit is not known.
fn memory_limit_line(req: &BuildRequest) -> String {
    let Some(limit) = req.memory_limit_mb else {
        return String::new();
    };
    format!(
        "MEMORY LIMIT: {limit} MB (also in $RECOMPILERR_MEMORY_LIMIT_MB), shared by ALL the processes of the build, and there may be no swap. \
         The CPU thread limit is a maximum: use fewer jobs for steps that need a lot of memory each (lifters or generators that fork, big links, LTO). \
         Exit code 137, `Killed` or a parallel tool that stops moving usually means that memory ran out: end what is left of that tool and retry with fewer jobs, NEVER the same command again.\n"
    )
}

pub fn build_opencode_target_prompt(
    req: &BuildRequest,
    rom_info: &str,
    keys_info: &str,
    staged_dir: &Path,
) -> String {
    let slug = Game::slugify(&req.game_title);
    let console_name = req.console_id.display_name();
    let console_id = req.console_id.as_str();
    let memory_limit = memory_limit_line(req);
    let gpu_line = match req.gpu_vendor {
        Some(vendor) => format!(
            "GPU TARGET: {} ({}, also in $RECOMPILERR_GPU_VENDOR) — {}\n",
            vendor.display_name(),
            vendor.as_str(),
            vendor.prompt_guidance()
        ),
        None => String::new(),
    };
    match req.target_os {
        TargetOs::Windows => format!(
            "You are building a real plug-and-play {target} portable game package inside a Linux server container.\n\
             CONSOLE: {console_name} ({console_id}, also in $RECOMPILERR_CONSOLE_ID)\n\
             GAME: {title} (TitleID: {title_id})\n\
             {gpu_line}\
             USER ROM ZIP: {rom} (also in $RECOMPILERR_ROM_ZIP)\n\
             CONSOLE KEYS DIR: {keys} (also in $RECOMPILERR_KEYS_DIR)\n\
             FINAL PORTABLE OUTPUT DIR: {out} (also in $RECOMPILERR_OUT_DIR)\n\
             CPU THREAD LIMIT: {cores} (respect $CARGO_BUILD_JOBS / $CMAKE_BUILD_PARALLEL_LEVEL)\n\
             {memory_limit}\n\
             INSTRUCTIONS:\n\
             1. Inspect this cloned repository (README.md, Cargo.toml, CMakeLists.txt, scripts/, GitHub releases) and match the build/decompilation/recompilation pipeline expected for {console_name}.\n\
             2. Verify whether this repository actually matches the user's {console_name} game dump (check required game version/Switch 1 vs Switch 2 compatibility via `unzip -l \"$RECOMPILERR_ROM_ZIP\"`).\n\
             3. Build or cross-compile the project for Windows x64 (x86_64-pc-windows-gnu / x86_64-w64-mingw32) using a separate build dir (e.g. `build-win64` or Cargo target `x86_64-pc-windows-gnu`) and run its recompilation/decompilation/asset-extraction pipeline against the user's ROM & keys, OR if the project distributes official Windows portable binaries plus a CLI builder, use them to assemble the ready-to-run game. Reuse existing compiled object files for this target so retries continue incrementally.\n\
                {flags_rule}\n\
             4. PORTABLE SAVE STANDARD (`recompilerr-saves/`): Configure or patch the project's save/config directory resolution in source code (`SDL_GetPrefPath`, `SHGetKnownFolderPath`, `APPDATA`/`LOCALAPPDATA`, `dirs::data_dir`, `./save`, `./user`, etc.) so ALL game saves and user settings are stored in `<exe_dir>/recompilerr-saves` (resolved relative to the executable's own directory via `GetModuleFileNameW`/`current_exe()`, auto-created on launch if missing). If assembling prebuilt binaries whose source cannot be patched, place internal binaries inside `bin/` and compile a tiny Windows root launcher `.exe` with `x86_64-w64-mingw32-gcc` that creates `<exe_dir>\\recompilerr-saves` and redirects `APPDATA`, `LOCALAPPDATA`, `USERPROFILE`, `HOME`, `XDG_DATA_HOME`, and `XDG_CONFIG_HOME` to it before launching the game (if a closed prebuilt binary ignores env vars via `SHGetKnownFolderPath`, note it clearly in `README.txt`). NEVER bundle save files inside `recompilerr-saves/` in the output.\n\
             5. Place ALL final runnable Windows portable files (single clear `.exe` in the root, required DLLs, runtime assets/data, plus a short English `README.txt` explaining double-click launch and that saves live in `recompilerr-saves/`) directly into `$RECOMPILERR_OUT_DIR` so the user only needs to unzip (or unzip on top of an older version to update without losing saves) and double-click the `.exe`.\n\
             6. STRICT HONESTY RULE: NEVER create fake/dummy/placeholder .exe files. {refusal_rule}",
            refusal_rule = REFUSAL_RULE,
            target = req.target_os.display_name(),
            console_name = console_name,
            console_id = console_id,
            title = req.game_title,
            title_id = req.title_id,
            rom = rom_info,
            keys = keys_info,
            out = staged_dir.display(),
            cores = req.cpu_cores.max(1),
            flags_rule = PROJECT_BUILD_FLAGS_RULE,
        ),
        TargetOs::Linux => format!(
            "You are building a real plug-and-play {target} portable game package inside a Linux x86_64 server container.\n\
             CONSOLE: {console_name} ({console_id}, also in $RECOMPILERR_CONSOLE_ID)\n\
             GAME: {title} (TitleID: {title_id})\n\
             {gpu_line}\
             USER ROM ZIP: {rom} (also in $RECOMPILERR_ROM_ZIP)\n\
             CONSOLE KEYS DIR: {keys} (also in $RECOMPILERR_KEYS_DIR)\n\
             FINAL PORTABLE OUTPUT DIR: {out} (also in $RECOMPILERR_OUT_DIR)\n\
             CPU THREAD LIMIT: {cores} (respect $CARGO_BUILD_JOBS / $CMAKE_BUILD_PARALLEL_LEVEL)\n\
             {memory_limit}\n\
             INSTRUCTIONS (GENERIC PORTABLE LINUX x86_64):\n\
             1. Inspect this cloned repository (README.md, Cargo.toml, CMakeLists.txt, scripts/, GitHub releases) and match the build/decompilation/recompilation pipeline expected for {console_name}.\n\
             2. Verify whether this repository actually matches the user's {console_name} game dump (check required game version/Switch 1 vs Switch 2 compatibility via `unzip -l \"$RECOMPILERR_ROM_ZIP\"`).\n\
             3. Compile natively for **generic x86_64 Linux** using a dedicated build directory (`build-linux` for CMake or `--target-dir target-linux` for Cargo) so objects never clash with Windows or Steam Deck builds. The binary must run on any 64-bit Linux PC, so NEVER tune it for this server's CPU: if the project uses `-march=native` or `target-cpu=native`, replace only that flag with the generic x86-64 one and report it as described below. Run the project's asset extraction / decompilation / recompilation pipeline against the user's ROM & keys. Reuse existing build artifacts for this target on retries.\n\
                {flags_rule}\n\
             4. SELF-CONTAINED PORTABILITY: Inspect dynamic dependencies of the compiled ELF binary with `ldd`. Copy all non-core shared libraries (everything except `libc.so`, `libm.so`, `libdl.so`, `libpthread.so`, `librt.so`, `ld-linux*`, `libGL*`, `libvulkan.so*`, `libEGL*`) into `$RECOMPILERR_OUT_DIR/lib/`. {libraries_rule} Run `patchelf --set-rpath '$ORIGIN:$ORIGIN/lib:$ORIGIN/../lib'` on the ELF binary so it runs cleanly across Ubuntu, Fedora, Arch, Mint, etc. without missing-library errors.\n\
             5. PORTABLE SAVE STANDARD (`recompilerr-saves/`): Patch save/config resolution in source code (`SDL_GetPrefPath`, `XDG_DATA_HOME`, `HOME`, `dirs::data_dir`, etc.) so ALL saves & config live in `<exe_dir>/recompilerr-saves` (or `<root>/recompilerr-saves` relative to the executable, auto-created if missing). Also create an executable (`chmod +x`) root launcher `$RECOMPILERR_OUT_DIR/{slug}.sh` that creates `\"$SCRIPT_DIR/recompilerr-saves\"`, exports `XDG_DATA_HOME`, `XDG_CONFIG_HOME`, `XDG_CACHE_HOME` to it and sets `LD_LIBRARY_PATH=\"$SCRIPT_DIR/lib:${{LD_LIBRARY_PATH:-}}\"` before `exec`ing the real ELF binary. NEVER bundle save files inside `recompilerr-saves/`.\n\
             6. Place the final runnable ELF binary (e.g. inside `bin/` or root), `lib/`, assets/data, executable `{slug}.sh` in the root, and a concise English `README.txt` explaining how to unzip and launch `./{slug}.sh` (and that saves live in `recompilerr-saves/`) directly into `$RECOMPILERR_OUT_DIR`.\n\
             7. STRICT HONESTY RULE: NEVER create fake/dummy ELF files. A repository that is Windows-only (e.g. Direct3D11/Win32-only without Linux support) cannot be built for this platform. {refusal_rule}",
            refusal_rule = REFUSAL_RULE,
            target = req.target_os.display_name(),
            console_name = console_name,
            console_id = console_id,
            title = req.game_title,
            title_id = req.title_id,
            rom = rom_info,
            keys = keys_info,
            out = staged_dir.display(),
            cores = req.cpu_cores.max(1),
            flags_rule = PROJECT_BUILD_FLAGS_RULE,
            libraries_rule = SYSTEM_LIBRARIES_RULE,
            slug = slug,
        ),
        TargetOs::Steamdeck => format!(
            "You are building a real plug-and-play {target} portable game package specifically for Valve Steam Deck (SteamOS / Arch-based immutable Linux, AMD Custom APU Van Gogh Zen 2 + RDNA 2 / RADV Vulkan, 1280x800 16:10 handheld screen, Gamescope).\n\
             CONSOLE: {console_name} ({console_id}, also in $RECOMPILERR_CONSOLE_ID)\n\
             GAME: {title} (TitleID: {title_id})\n\
             {gpu_line}\
             USER ROM ZIP: {rom} (also in $RECOMPILERR_ROM_ZIP)\n\
             CONSOLE KEYS DIR: {keys} (also in $RECOMPILERR_KEYS_DIR)\n\
             FINAL PORTABLE OUTPUT DIR: {out} (also in $RECOMPILERR_OUT_DIR)\n\
             CPU THREAD LIMIT: {cores} (respect $CARGO_BUILD_JOBS / $CMAKE_BUILD_PARALLEL_LEVEL)\n\
             {memory_limit}\n\
             INSTRUCTIONS (STEAM DECK / STEAMOS):\n\
             1. Inspect this cloned repository (README.md, Cargo.toml, CMakeLists.txt, scripts/, GitHub releases) and match the build/decompilation/recompilation pipeline expected for {console_name}.\n\
             2. Verify whether this repository actually matches the user's {console_name} game dump (check required game version/Switch 1 vs Switch 2 compatibility via `unzip -l \"$RECOMPILERR_ROM_ZIP\"`).\n\
             3. Compile natively for **Steam Deck** using a dedicated build directory (`build-steamdeck` for CMake or `--target-dir target-steamdeck` for Cargo) so objects NEVER mix with generic Linux or Windows builds:\n\
                - {flags_rule}\n\
                - If the project has its own Steam Deck instructions, preset or target, use them. Otherwise use its normal Linux build.\n\
                - You may add `-march=znver2 -mtune=znver2` (Rust: `-C target-cpu=znver2`) to the project's flags, but only if that does not conflict with what the project recommends. If the project uses `-march=native` or `target-cpu=native`, replace only that flag with the Zen 2 one.\n\
                - Prefer Vulkan (RADV) backend when the project offers graphics backend options.\n\
                Run the project's asset extraction / decompilation / recompilation pipeline against the user's ROM & keys. Reuse existing Steam Deck build artifacts on retries.\n\
             4. STEAMOS SELF-CONTAINED PORTABILITY: SteamOS is Arch-based and immutable, whereas this build container is Debian-based. Inspect the compiled ELF binary with `ldd`, copy ALL non-core shared libraries (everything except `libc.so`, `libm.so`, `libdl.so`, `libpthread.so`, `librt.so`, `ld-linux*`, `libGL*`, `libvulkan.so*`, `libEGL*`) into `$RECOMPILERR_OUT_DIR/lib/`. {libraries_rule} Patch RPATH with `patchelf --set-rpath '$ORIGIN:$ORIGIN/lib:$ORIGIN/../lib'` so it runs zero-dependency on SteamOS 3.x.\n\
             5. STEAM DECK HANDHELD UX & PORTABLE SAVES (`recompilerr-saves/`):\n\
                - Patch save/config paths to `<root>/recompilerr-saves` when possible, and create an executable (`chmod +x`) root launcher `$RECOMPILERR_OUT_DIR/{slug}-SteamDeck.sh`.\n\
                - In `{slug}-SteamDeck.sh`, create `\"$SCRIPT_DIR/recompilerr-saves/shaders\"`, set `XDG_DATA_HOME=\"$SCRIPT_DIR/recompilerr-saves\"`, `XDG_CONFIG_HOME=\"$SCRIPT_DIR/recompilerr-saves\"`, `XDG_CACHE_HOME=\"$SCRIPT_DIR/recompilerr-saves/shaders\"`, `LD_LIBRARY_PATH=\"$SCRIPT_DIR/lib:${{LD_LIBRARY_PATH:-}}\"`, and `SDL_GAMECONTROLLER_USE_BUTTON_LABELS=0` (Switch/Xbox controller ergonomics) while PRESERVING Steam/Gamescope variables (`STEAM_*`, `SDL_GAMECONTROLLERCONFIG`, `GAMESCOPE_*`, `WAYLAND_DISPLAY`, `DISPLAY`, `XDG_RUNTIME_DIR`). If the game accepts resolution/fullscreen/Vulkan config or CLI flags, pre-configure 1280x800 fullscreen/borderless + Vulkan + gamepad enabled by default.\n\
                - NEVER bundle save files inside `recompilerr-saves/`.\n\
             6. Place the compiled ELF binary, `lib/`, game assets/data, executable `{slug}-SteamDeck.sh`, and a clear English `README-SteamDeck.txt` (explaining: 1. Extract in Desktop Mode, 2. Right-click `{slug}-SteamDeck.sh` -> Add to Steam, 3. Play in Gaming Mode at 1280x800; saves live in `recompilerr-saves/`) directly into `$RECOMPILERR_OUT_DIR`.\n\
             7. STRICT HONESTY RULE: NEVER create fake/dummy ELF files. A repository that is Windows-only cannot be built for this platform. {refusal_rule}",
            refusal_rule = REFUSAL_RULE,
            target = req.target_os.display_name(),
            console_name = console_name,
            console_id = console_id,
            title = req.game_title,
            title_id = req.title_id,
            rom = rom_info,
            keys = keys_info,
            out = staged_dir.display(),
            cores = req.cpu_cores.max(1),
            flags_rule = PROJECT_BUILD_FLAGS_RULE,
            libraries_rule = SYSTEM_LIBRARIES_RULE,
            slug = slug,
        ),
        TargetOs::Macos => format!(
            "Build a portable macOS package for {console_name} game {title} ({title_id}) into {out}. Print `BUILD_BLOCKED:` if macOS cross-compilation is unsupported on Linux. {refusal_rule}\n\
             {flags_rule}",
            refusal_rule = REFUSAL_RULE,
            console_name = console_name,
            title = req.game_title,
            title_id = req.title_id,
            out = staged_dir.display(),
            flags_rule = PROJECT_BUILD_FLAGS_RULE,
        ),
    }
}

#[async_trait]
impl BuildRunner for LocalSubprocessRunner {
    fn mode_name(&self) -> &'static str {
        "local"
    }

    async fn run_build(
        &self,
        req: BuildRequest,
        progress_tx: mpsc::Sender<BuildProgress>,
    ) -> Result<BuildOutput, String> {
        self.run_build_with_opencode_bin(req, progress_tx, "opencode")
            .await
    }
}

impl LocalSubprocessRunner {
    pub async fn run_build_with_opencode_bin(
        &self,
        mut req: BuildRequest,
        progress_tx: mpsc::Sender<BuildProgress>,
        opencode_bin: &str,
    ) -> Result<BuildOutput, String> {
        if req.simulate {
            return run_simulated_pipeline("LocalRunner", &req, &progress_tx).await;
        }

        // Clamp against this host/worker container's own available CPUs as defense-in-depth.
        req.cpu_cores = req.cpu_cores.clamp(1, detect_available_cpus());

        let job_dir = req.work_dir.join(&req.game_id);
        let repo_dir = repo_checkout_dir(&job_dir, req.repo_url.as_deref());
        let staged_dir = job_dir.join(format!("staged-{}", req.target_os.as_str()));
        create_staged_dir(&staged_dir)?;

        let mut logs = Vec::new();
        let init_log = JobLog::now(
            "info",
            format!(
                "[LocalRunner] Starting build in {} with {} CPU core(s) (target: {}).",
                job_dir.display(),
                req.cpu_cores,
                req.target_os.short_label()
            ),
        );
        logs.push(init_log.clone());
        let _ = progress_tx
            .send(BuildProgress {
                progress: 15,
                phase_index: 2,
                label: "Preparing environment...".to_string(),
                indeterminate: false,
                log: Some(init_log),
            })
            .await;

        if let Some(repo_url) = req.repo_url.as_deref().filter(|s| !s.trim().is_empty()) {
            let legacy_repo = job_dir.join(REPO_DIR);
            if std::fs::symlink_metadata(&legacy_repo).is_ok() {
                if std::fs::symlink_metadata(&repo_dir).is_err()
                    && is_same_git_repo(&job_dir, &legacy_repo, repo_url)
                {
                    if let Some(parent) = repo_dir.parent() {
                        match std::fs::symlink_metadata(parent) {
                            Ok(meta) if meta.is_dir() => {}
                            Ok(_) => {
                                let _ = work_cleaner::remove_path(parent);
                                let _ = std::fs::create_dir(parent);
                            }
                            Err(_) => {
                                let _ = std::fs::create_dir(parent);
                            }
                        }
                    }
                    match std::fs::rename(&legacy_repo, &repo_dir) {
                        Ok(()) => {
                            if let Err(err) = work_cleaner::remove_stale_cmake_caches(&repo_dir) {
                                app_logger::warn("LocalSubprocessRunner::migrate_legacy_repo", &err);
                            }
                        }
                        Err(err) => {
                            app_logger::warn(
                                "LocalSubprocessRunner::migrate_legacy_repo",
                                &format!(
                                    "failed to move {:?} to {:?}: {}",
                                    legacy_repo, repo_dir, err
                                ),
                            );
                        }
                    }
                } else if let Err(err) = work_cleaner::remove_path(&legacy_repo) {
                    app_logger::warn("LocalSubprocessRunner::remove_legacy_repo", &err);
                }
            }

            let reused_repo = if is_same_git_repo(&job_dir, &repo_dir, repo_url) {
                let _ = progress_tx
                    .send(BuildProgress {
                        progress: 25,
                        phase_index: 2,
                        label: "Updating repository (incremental cache)...".to_string(),
                        indeterminate: false,
                        log: Some(JobLog::now(
                            "info",
                            format!(
                                "[Git] Reusing workspace and incremental cache from {}",
                                repo_url
                            ),
                        )),
                    })
                    .await;

                let mut fetch_cmd = Command::new("git");
                fetch_cmd.args([
                    "-C",
                    &repo_dir.to_string_lossy(),
                    "fetch",
                    "--depth",
                    "1",
                    "origin",
                ]);
                let fetched = execute_logged_command(
                    fetch_cmd,
                    None,
                    &req,
                    &progress_tx,
                    req.metrics_tx.as_ref(),
                    &mut logs,
                    27,
                    2,
                    "Updating repository...",
                    Some(300),
                )
                .await
                .is_ok();

                if fetched {
                    let mut reset_cmd = Command::new("git");
                    reset_cmd.args([
                        "-C",
                        &repo_dir.to_string_lossy(),
                        "reset",
                        "--hard",
                        "FETCH_HEAD",
                    ]);
                    execute_logged_command(
                        reset_cmd,
                        None,
                        &req,
                        &progress_tx,
                        req.metrics_tx.as_ref(),
                        &mut logs,
                        29,
                        2,
                        "Updating repository...",
                        Some(120),
                    )
                    .await
                    .is_ok()
                } else {
                    false
                }
            } else {
                false
            };
            if req.cancel.is_cancelled() {
                return Err(BUILD_CANCELLED.to_string()); // keep the incremental cache
            }

            if !reused_repo {
                let _ = progress_tx
                    .send(BuildProgress {
                        progress: 25,
                        phase_index: 2,
                        label: "Cloning repository...".to_string(),
                        indeterminate: false,
                        log: Some(JobLog::now(
                            "info",
                            format!("[Git] Cloning {}", repo_url),
                        )),
                    })
                    .await;

                if repo_dir.exists() {
                    let _ = std::fs::remove_dir_all(&repo_dir);
                }
                if let Some(parent) = repo_dir.parent() {
                    std::fs::create_dir_all(parent)
                        .map_err(|e| format!("failed to create repos dir {:?}: {}", parent, e))?;
                }

                let mut git_cmd = Command::new("git");
                git_cmd.args([
                    "clone",
                    "--depth",
                    "1",
                    "--recurse-submodules",
                    "--shallow-submodules",
                    repo_url,
                    &repo_dir.to_string_lossy(),
                ]);
                if execute_logged_command(
                    git_cmd,
                    None,
                    &req,
                    &progress_tx,
                    req.metrics_tx.as_ref(),
                    &mut logs,
                    28,
                    2,
                    "Cloning repository...",
                    Some(300),
                )
                .await
                .is_err()
                {
                    // Fallback clone without submodules if a submodule failed
                    let _ = std::fs::remove_dir_all(&repo_dir);
                    let mut plain_clone = Command::new("git");
                    plain_clone.args([
                        "clone",
                        "--depth",
                        "1",
                        repo_url,
                        &repo_dir.to_string_lossy(),
                    ]);
                    execute_logged_command(
                        plain_clone,
                        None,
                        &req,
                        &progress_tx,
                        req.metrics_tx.as_ref(),
                        &mut logs,
                        30,
                        2,
                        "Cloning repository...",
                        Some(300),
                    )
                    .await?;
                }
            }
        }

        let work_cwd = if repo_dir.exists() { &repo_dir } else { &job_dir };
        let has_api_key = req
            .opencode_token
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
        let rom_info = req
            .rom_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "(none)".to_string());
        let keys_info = req
            .keys_dir
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "(none)".to_string());
        let system_data = SystemDataCheck::default();
        let firmware_keys = req.firmware_path.is_some().then(|| req.firmware_keys.clone());
        let agent_prompt = build_opencode_target_prompt(&req, &rom_info, &keys_info, &staged_dir)
            + &work_folders_prompt(&staged_dir)
            + &system_data_prompt(&req)
            + start_check_prompt(req.target_os)
            + &system_data.prompt(firmware_keys.as_ref());
        let mut agent_ran = true;

        if req.ai_transport == AiTransportMode::Api && has_api_key {
            if let Err(err) = run_api_build_agent(
                &req,
                work_cwd,
                &staged_dir,
                &agent_prompt,
                &progress_tx,
                &mut logs,
            )
            .await
            {
                if let Some(explicit) = extract_explicit_blocker(&logs) {
                    return Err(explicit);
                }
                return Err(err);
            }
        } else if req.ai_transport == AiTransportMode::Cli
            && req.ai_provider != AiProviderId::Opencode
            && req.ai_provider != AiProviderId::Openrouter
        {
            let cli_bin = req.ai_provider.cli_binary().unwrap_or("");
            let cli_available = !cli_bin.is_empty() && AiProviderRegistry::detect_binary(cli_bin).await;
            if cli_available {
                let _ = progress_tx
                    .send(BuildProgress {
                        progress: 40,
                        phase_index: 3,
                        label: format!("{} CLI building...", req.ai_provider.display_name()),
                        indeterminate: true,
                        log: Some(JobLog::now(
                            "info",
                            format!(
                                "[{}] Running official `{}` CLI in {} (model {}).",
                                req.ai_provider.display_name(),
                                cli_bin,
                                work_cwd.display(),
                                req.opencode_model
                            ),
                        )),
                    })
                    .await;

                let full_prompt = format!("{}{}", agent_prompt, PHASE_MARKERS_PROMPT);
                let args: Vec<String> = match req.ai_provider {
                    AiProviderId::Claude => {
                        let mut a = vec![
                            "-p".to_string(),
                            "--model".to_string(),
                            req.opencode_model.clone(),
                        ];
                        if has_api_key {
                            a.push("--bare".to_string());
                        }
                        a
                    }
                    AiProviderId::Openai => vec![
                        "exec".to_string(),
                        "--model".to_string(),
                        req.opencode_model.clone(),
                        "--full-auto".to_string(),
                        "-".to_string(),
                    ],
                    // `-p` needs the prompt as its value. Without it, `agy` reads its standard input
                    AiProviderId::Antigravity => vec![
                        "--model".to_string(),
                        req.opencode_model.clone(),
                    ],
                    _ => unreachable!(),
                };
                let mut cmd = wrap_cpu_limited_command(req.cpu_cores, cli_bin, &args);
                cmd.current_dir(work_cwd);
                apply_build_env(&mut cmd, &req, &staged_dir);

                if let Err(err) = execute_logged_command(
                    cmd,
                    Some(&full_prompt),
                    &req,
                    &progress_tx,
                    req.metrics_tx.as_ref(),
                    &mut logs,
                    40,
                    BUILDING_PHASE,
                    &format!("{} building...", req.ai_provider.display_name()),
                    configured_build_timeout(),
                )
                .await
                {
                    if let Some(explicit) = extract_explicit_blocker(&logs) {
                        return Err(explicit);
                    }
                    return Err(err);
                }
            } else {
                agent_ran = false;
                let fallback_cmd = detect_deterministic_fallback_command(work_cwd, req.target_os)?;
                let _ = progress_tx
                    .send(BuildProgress {
                        progress: 45,
                        phase_index: 3,
                        label: "Building project...".to_string(),
                        indeterminate: true,
                        log: Some(JobLog::now(
                            "warn",
                            format!(
                                "[LocalRunner] Official `{}` CLI not installed; running detected recipe: {}",
                                cli_bin, fallback_cmd
                            ),
                        )),
                    })
                    .await;

                let args = vec!["-c".to_string(), fallback_cmd];
                let mut cmd = wrap_cpu_limited_command(req.cpu_cores, "sh", &args);
                cmd.current_dir(work_cwd);
                apply_build_env(&mut cmd, &req, &staged_dir);

                execute_logged_command(
                    cmd,
                    None,
                    &req,
                    &progress_tx,
                    req.metrics_tx.as_ref(),
                    &mut logs,
                    45,
                    BUILDING_PHASE,
                    "Building project...",
                    configured_build_timeout(),
                )
                .await?;
            }
        } else {
            let has_opencode_cli = OpenCodeProvider::detect_opencode_cli_at(opencode_bin).await;
            if has_opencode_cli && has_api_key {
                let _ = progress_tx
                    .send(BuildProgress {
                        progress: 40,
                        phase_index: 3,
                        label: "OpenCode analyzing and building...".to_string(),
                        indeterminate: true,
                        log: Some(JobLog::now(
                            "info",
                            format!(
                                "[OpenCode] Running build agent in {} (model {}).",
                                work_cwd.display(),
                                req.opencode_model
                            ),
                        )),
                    })
                    .await;

                let mut models_to_try = vec![req.opencode_model.clone()];
                if let Some(fallback) =
                    resolve_fallback_model(&req.opencode_model, &req.opencode_fallback_model)
                {
                    models_to_try.push(fallback);
                }

                let full_prompt = format!("{}{}", agent_prompt, PHASE_MARKERS_PROMPT);
                let mut opencode_err = None;
                for (idx, model_name) in models_to_try.iter().enumerate() {
                    let args = vec![
                        "run".to_string(),
                        "--standalone".to_string(),
                        "--auto".to_string(),
                        "--model".to_string(),
                        model_name.clone(),
                    ];
                    let mut cmd = wrap_cpu_limited_command(req.cpu_cores, opencode_bin, &args);
                    cmd.current_dir(work_cwd);
                    apply_build_env(&mut cmd, &req, &staged_dir);
                    if idx > 0 {
                        // Inside an isolated worker, keep small_model aligned with the fallback model
                        if let Ok(raw_cfg) = std::env::var("OPENCODE_CONFIG_CONTENT") {
                            if let Ok(mut cfg) =
                                serde_json::from_str::<serde_json::Value>(&raw_cfg)
                            {
                                cfg["small_model"] = serde_json::Value::String(model_name.clone());
                                cmd.env("OPENCODE_CONFIG_CONTENT", cfg.to_string());
                            }
                        }
                    }

                    match execute_logged_command(
                        cmd,
                        Some(&full_prompt),
                        &req,
                        &progress_tx,
                        req.metrics_tx.as_ref(),
                        &mut logs,
                        40,
                        BUILDING_PHASE,
                        "OpenCode building...",
                        configured_build_timeout(),
                    )
                    .await
                    {
                        Ok(()) => {
                            opencode_err = None;
                            break;
                        }
                        Err(err) => {
                            let fallback_reason = classify_fallback_reason(&err);
                            opencode_err = Some(err);
                            if idx == 0 {
                                if let (Some(reason), Some(next_model)) =
                                    (fallback_reason, models_to_try.get(1))
                                {
                                    let warn_msg =
                                        format_fallback_log(model_name, next_model, reason);
                                    app_logger::warn(
                                        "LocalSubprocessRunner::run_build",
                                        &warn_msg,
                                    );
                                    system_data.forget_answers(&mut logs);
                                    let warn_log = JobLog::now("warn", warn_msg);
                                    logs.push(warn_log.clone());
                                    let _ = progress_tx
                                        .send(BuildProgress {
                                            progress: 42,
                                            phase_index: 3,
                                            label: "Retrying OpenCode with fallback model..."
                                                .to_string(),
                                            indeterminate: true,
                                            log: Some(warn_log),
                                        })
                                        .await;
                                    continue;
                                }
                            }
                            break;
                        }
                    }
                }

                if let Some(err) = opencode_err {
                    if let Some(explicit) = extract_explicit_blocker(&logs) {
                        return Err(explicit);
                    }
                    return Err(err);
                }
            } else {
                agent_ran = false;
                let fallback_cmd = detect_deterministic_fallback_command(work_cwd, req.target_os)?;
                let _ = progress_tx
                    .send(BuildProgress {
                        progress: 45,
                        phase_index: 3,
                        label: "Building project...".to_string(),
                        indeterminate: true,
                        log: Some(JobLog::now(
                            "warn",
                            format!(
                                "[LocalRunner] AI CLI/token not active; running detected recipe: {}",
                                fallback_cmd
                            ),
                        )),
                    })
                    .await;

                let args = vec!["-c".to_string(), fallback_cmd];
                let mut cmd = wrap_cpu_limited_command(req.cpu_cores, "sh", &args);
                cmd.current_dir(work_cwd);
                apply_build_env(&mut cmd, &req, &staged_dir);

                execute_logged_command(
                    cmd,
                    None,
                    &req,
                    &progress_tx,
                    req.metrics_tx.as_ref(),
                    &mut logs,
                    45,
                    BUILDING_PHASE,
                    "Building project...",
                    configured_build_timeout(),
                )
                .await?;
            }
        }

        let staged_files = verify_finished_build(&staged_dir, req.target_os, &logs)?;
        let ok_log = JobLog::now(
            "ok",
            format!(
                "[LocalRunner] Portable output verified ({} file(s) ready to package).",
                staged_files
            ),
        );
        let data_log = system_data.report(&logs, agent_ran, firmware_keys.as_ref());
        for log in data_log.into_iter().chain([ok_log]) {
            logs.push(log.clone());
            let _ = progress_tx
                .send(BuildProgress {
                    progress: 92,
                    phase_index: 4,
                    label: "Packaging portable .zip...".to_string(),
                    indeterminate: false,
                    log: Some(log),
                })
                .await;
        }

        Ok(BuildOutput {
            staged_dir: Some(staged_dir),
            logs,
        })
    }
}

#[async_trait]
impl BuildRunner for DockerRunner {
    fn mode_name(&self) -> &'static str {
        "docker"
    }

    async fn remove_leftovers(&self) {
        let Some(server_id) = &self.server_id else {
            return;
        };
        match remove_leftover_containers(&self.docker, server_id).await {
            Ok(0) => {}
            Ok(n) => app_logger::info(
                "DockerRunner::remove_leftovers",
                &format!("removed {} build container(s) of a previous run", n),
            ),
            Err(err) => app_logger::warn("DockerRunner::remove_leftovers", &err),
        }
    }

    async fn run_build(
        &self,
        req: BuildRequest,
        progress_tx: mpsc::Sender<BuildProgress>,
    ) -> Result<BuildOutput, String> {
        if req.simulate {
            return run_simulated_pipeline("DockerRunner", &req, &progress_tx).await;
        }

        let job_dir = req.work_dir.join(&req.game_id);
        let staged_sub = format!("staged-{}", req.target_os.as_str());
        let staged_dir = job_dir.join(&staged_sub);
        create_staged_dir(&staged_dir)?;

        let build_command = req
            .strategy
            .as_ref()
            .map(|s| s.command.clone())
            .filter(|c| c != "opencode-agent")
            .unwrap_or_else(|| "echo 'DockerRunner requires custom build command'".to_string());

        let cores = req.cpu_cores.clamp(1, detect_available_cpus());
        let mut logs = vec![JobLog::now(
            "info",
            format!(
                "[DockerRunner] Spawning container {} (--cpus={}) for {} ({}).",
                self.image,
                cores,
                req.game_title,
                req.target_os.display_name()
            ),
        )];

        // Apart from the creation of the container, so that a cancellation can stop a long download
        if !has_image(&self.docker, &self.image).await {
            let mut pull = Command::new(&self.docker);
            pull.args(["pull", &self.image]);
            execute_logged_command(
                pull,
                None,
                &req,
                &progress_tx,
                None,
                &mut logs,
                40,
                BUILDING_PHASE,
                "Downloading the build image...",
                configured_build_timeout(),
            )
            .await?;
        }
        if req.cancel.is_cancelled() {
            return Err(BUILD_CANCELLED.to_string());
        }

        let container = format!("recompilerr-build-{}", Uuid::new_v4().simple());
        let label = self.server_id.as_deref().map_or("recompilerr.server".to_string(), container_label);
        let cores_str = cores.to_string();
        let volume_arg = format!("{}:/work", job_dir.display());
        let cmake_env = format!("CMAKE_BUILD_PARALLEL_LEVEL={}", cores);
        let make_env = format!("MAKEFLAGS=-j{}", cores);
        let cargo_env = format!("CARGO_BUILD_JOBS={}", cores);
        let target_os_env = format!("RECOMPILERR_TARGET_OS={}", req.target_os.as_str());
        let out_dir_env = format!("RECOMPILERR_OUT_DIR=/work/{}", staged_sub);
        let tmp_dir_env = format!("RECOMPILERR_TMP_DIR=/work/{}", TMP_DIR);
        let cache_dir_env = format!("RECOMPILERR_CACHE_DIR=/work/{}", CACHE_DIR);
        let gpu_vendor_env = req
            .gpu_vendor
            .map(|vendor| format!("RECOMPILERR_GPU_VENDOR={}", vendor.as_str()));
        let mut create_args: Vec<&str> = vec![
            "--rm",
            "--pull",
            "never",
            "--name",
            &container,
            "--label",
            &label,
            "--cpus",
            &cores_str,
            "-v",
            &volume_arg,
            "-w",
            "/work",
            "-e",
            &cmake_env,
            "-e",
            &make_env,
            "-e",
            &cargo_env,
            "-e",
            &target_os_env,
            "-e",
            &out_dir_env,
            "-e",
            &tmp_dir_env,
            "-e",
            &cache_dir_env,
        ];
        if let Some(ref gpu_env) = gpu_vendor_env {
            create_args.push("-e");
            create_args.push(gpu_env);
        }
        create_args.extend([&self.image, "sh", "-c", &build_command]);
        if let Err(err) = create_container(&self.docker, &create_args).await {
            // It may exist anyway, for example if the daemon answered too late
            remove_container(&self.docker, &container).await;
            return Err(err);
        }
        let mut cmd = Command::new(&self.docker);
        cmd.args(["start", "--attach", &container]);

        let sampler_stop = req.cancel.child_token();
        let _sampler_stop_guard = sampler_stop.clone().drop_guard();
        let sampler_task = req.metrics_tx.clone().map(|tx| {
            spawn_container_cpu_sampler(
                self.docker.clone(),
                container.clone(),
                req.game_id.clone(),
                cores,
                self.cpu_sample_interval,
                tx,
                sampler_stop.clone(),
            )
        });
        let result = execute_logged_command(
            cmd,
            None,
            &req,
            &progress_tx,
            // The process tree here is only the docker client: the container is sampled above
            None,
            &mut logs,
            40,
            BUILDING_PHASE,
            "Building in container...",
            configured_build_timeout(),
        )
        .await;
        sampler_stop.cancel();
        if let Some(task) = sampler_task {
            let _ = task.await;
        }
        if result.is_err() {
            // Stopping the docker client does not always stop its container
            remove_container(&self.docker, &container).await;
        }
        if let Err(err) = result {
            if let Some(explicit) = extract_explicit_blocker(&logs) {
                return Err(explicit);
            }
            return Err(err);
        }

        verify_finished_build(&staged_dir, req.target_os, &logs)?;

        Ok(BuildOutput {
            staged_dir: Some(staged_dir),
            logs,
        })
    }
}
