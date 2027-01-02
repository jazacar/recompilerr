//! CPU telemetry of the Docker runner (#120), with a `docker` that is a shell script.
#![cfg(target_os = "linux")]

#[allow(dead_code)]
mod fakes;

use std::path::{Path, PathBuf};
use std::time::Duration;

use tempfile::TempDir;
use tokio::sync::{mpsc, Mutex};
use tokio_util::sync::CancellationToken;

use recompilerr_server::data::model::build_metrics::BuildMetrics;
use recompilerr_server::data::model::console_id::ConsoleId;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::engine::builder::build_runner::{
    BuildRequest, BuildRunner, DockerRunner, BUILD_CANCELLED,
};

use fakes::fake_script::write_fake_script;

/// One test at a time runs a build: `test_sampler_is_stopped_when_the_build_times_out` sets an
/// environment variable that every build of this file reads.
static BUILD_ENV: Mutex<()> = Mutex::const_new(());

/// Writes a valid Windows build in the output folder of the job.
const BUILD_OK: &str = r#"mkdir -p "$dir/work/game/staged-windows"
printf MZ > "$dir/work/game/staged-windows/game.exe"
head -c 2000 /dev/zero >> "$dir/work/game/staged-windows/game.exe""#;

/// Never answers, after writing down its process ID.
const STATS_HANGS: &str = r#"echo $$ > "$dir/stats.tmp"
mv "$dir/stats.tmp" "$dir/stats.pid"
exec sleep 30"#;

/// A `docker` whose `start` and `stats` do what the test says. `$dir` is the folder of the test,
/// and the arguments of every call are written in `$dir/<command>.calls`.
fn fake_docker(dir: &Path, run: &str, stats: &str) -> PathBuf {
    let path = dir.join("docker");
    let script = format!(
        "#!/bin/sh\ndir='{}'\necho \"$@\" >> \"$dir/$1.calls\"\ncase \"$1\" in\nstart)\n{run}\n;;\nstats)\n{stats}\n;;\nesac\n",
        dir.display()
    );
    write_fake_script(&path, &script);
    path
}

/// Waits in the fake until `docker stats` has been called `count` times, for 20 s at most.
fn wait_for_stats(count: u32) -> String {
    format!(
        "i=0\nwhile [ $(cat \"$dir/stats.calls\" 2>/dev/null | wc -l) -lt {count} ] && [ $i -lt 1000 ]; do sleep 0.02; i=$((i+1)); done"
    )
}

fn runner(dir: &Path, docker: PathBuf) -> DockerRunner {
    DockerRunner::new(dir).with_docker_client(docker.to_str().unwrap(), Duration::from_millis(20))
}

fn request(dir: &Path, metrics_tx: mpsc::Sender<BuildMetrics>) -> BuildRequest {
    BuildRequest {
        game_id: "game".to_string(),
        console_id: ConsoleId::Switch,
        game_title: "Game".to_string(),
        title_id: "0100000000010000".to_string(),
        repo_url: None,
        commit_hash: "abc1234".to_string(),
        version: "v1.0.0".to_string(),
        strategy: None,
        rom_path: None,
        keys_dir: None,
        firmware_path: None,
        firmware_keys: Default::default(),
        work_dir: dir.join("work"),
        opencode_home: dir.join("opencode"),
        opencode_token: None,
        opencode_model: "opencode/big-pickle".to_string(),
        opencode_fallback_model: "auto".to_string(),
        ai_provider: Default::default(),
        ai_transport: Default::default(),
        target_os: TargetOs::Windows,
        gpu_vendor: None,
        cpu_cores: 1,
        memory_limit_mb: None,
        simulate: false,
        cancel: CancellationToken::new(),
        full_log: Default::default(),
        metrics_tx: Some(metrics_tx),
    }
}

/// Runs a build to its end, and returns whether it worked with all the samples it sent.
async fn build(dir: &Path, docker: PathBuf) -> (Result<(), String>, Vec<BuildMetrics>) {
    let (metrics_tx, mut metrics_rx) = mpsc::channel(256);
    let (progress_tx, mut progress_rx) = mpsc::channel(256);
    tokio::spawn(async move { while progress_rx.recv().await.is_some() {} });
    let runner = runner(dir, docker);
    let result = tokio::time::timeout(
        Duration::from_secs(25),
        runner.run_build(request(dir, metrics_tx), progress_tx),
    )
    .await
    .expect("the build must not wait for docker stats")
    .map(|_| ());

    let mut samples = Vec::new();
    // Ends only if no sampler keeps a sender
    while let Some(sample) = metrics_rx.recv().await {
        samples.push(sample);
    }
    (result, samples)
}

async fn stats_pid(dir: &Path) -> u32 {
    for _ in 0..1000 {
        if let Ok(pid) = std::fs::read_to_string(dir.join("stats.pid")) {
            return pid.trim().parse().unwrap();
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("docker stats was never called");
}

fn process_exists(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

#[tokio::test]
async fn test_docker_runner_reports_the_cpu_of_its_container() {
    let _one = BUILD_ENV.lock().await;
    let tmp = TempDir::new().unwrap();
    // Half a core first, then more than the one core assigned
    let stats = r#"if [ $(cat "$dir/stats.calls" | wc -l) -eq 1 ]; then echo 50.00%; else echo 250.00%; fi"#;
    let run = format!("{}\n{BUILD_OK}", wait_for_stats(3));
    let docker = fake_docker(tmp.path(), &run, stats);

    let (result, samples) = build(tmp.path(), docker).await;

    result.unwrap();
    assert!(
        samples.len() >= 2,
        "expected at least 2 CPU samples, got {samples:?}"
    );
    assert_eq!(samples[0], BuildMetrics::from_cores("game", 0.5, 1));
    assert_eq!(samples[1], BuildMetrics::from_cores("game", 1.0, 1));
    let create_call = std::fs::read_to_string(tmp.path().join("create.calls")).unwrap();
    let mut args = create_call.split_whitespace().skip_while(|arg| *arg != "--name");
    let container = args.nth(1).unwrap();
    let stats_calls = std::fs::read_to_string(tmp.path().join("stats.calls")).unwrap();
    let expected = format!("stats --no-stream --format {{{{.CPUPerc}}}} {container}");
    assert_eq!(stats_calls.lines().next(), Some(expected.as_str()));
}

#[tokio::test]
async fn test_build_goes_on_when_the_container_cannot_be_sampled() {
    let _one = BUILD_ENV.lock().await;
    for stats in ["echo 'No such container' >&2; exit 1", "echo --", "echo 90%; exit 1"] {
        let tmp = TempDir::new().unwrap();
        let run = format!("{}\n{BUILD_OK}", wait_for_stats(2));
        let docker = fake_docker(tmp.path(), &run, stats);

        let (result, samples) = build(tmp.path(), docker).await;

        result.unwrap();
        assert_eq!(samples, Vec::new(), "{stats}");
    }
}

#[tokio::test]
async fn test_sampler_is_stopped_when_the_build_ends() {
    let _one = BUILD_ENV.lock().await;
    for (end, works) in [(BUILD_OK, true), ("exit 1", false)] {
        let tmp = TempDir::new().unwrap();
        let run = format!("{}\n{end}", wait_for_stats(1));
        let docker = fake_docker(tmp.path(), &run, STATS_HANGS);

        let (result, _) = build(tmp.path(), docker).await;

        assert_eq!(result.is_ok(), works, "{result:?}");
        let pid = stats_pid(tmp.path()).await;
        assert!(!process_exists(pid), "docker stats is still running");
    }
}

#[tokio::test]
async fn test_sampler_is_stopped_when_the_build_is_cancelled_or_dropped() {
    let _one = BUILD_ENV.lock().await;
    for dropped in [false, true] {
        let tmp = TempDir::new().unwrap();
        let docker = fake_docker(tmp.path(), "exec sleep 30", STATS_HANGS);
        let (metrics_tx, mut metrics_rx) = mpsc::channel(8);
        let (progress_tx, mut progress_rx) = mpsc::channel(256);
        tokio::spawn(async move { while progress_rx.recv().await.is_some() {} });
        let req = request(tmp.path(), metrics_tx);
        let cancel = req.cancel.clone();
        let runner = runner(tmp.path(), docker);
        let job = tokio::spawn(async move { runner.run_build(req, progress_tx).await });
        let pid = stats_pid(tmp.path()).await;

        if dropped {
            job.abort();
        } else {
            cancel.cancel();
            let result = tokio::time::timeout(Duration::from_secs(20), job).await;
            assert_eq!(result.unwrap().unwrap().unwrap_err(), BUILD_CANCELLED);
            assert!(!process_exists(pid), "docker stats is still running");
        }

        // The sampler gives up its sender only when its task ends
        let closed = tokio::time::timeout(Duration::from_secs(10), metrics_rx.recv()).await;
        assert_eq!(closed.expect("the sampler is still running"), None);
        assert!(!process_exists(pid), "docker stats is still running");
    }
}

/// Sets the build timeout while it lives. Only for a test that holds `BUILD_ENV`, as every build
/// of this file reads it.
struct BuildTimeout;

impl BuildTimeout {
    fn seconds(secs: u64) -> Self {
        std::env::set_var("RECOMPILERR_BUILD_TIMEOUT_SECS", secs.to_string());
        Self
    }
}

impl Drop for BuildTimeout {
    fn drop(&mut self) {
        std::env::remove_var("RECOMPILERR_BUILD_TIMEOUT_SECS");
    }
}

#[tokio::test]
async fn test_sampler_is_stopped_when_the_build_times_out() {
    let _one = BUILD_ENV.lock().await;
    let _timeout = BuildTimeout::seconds(2);
    let tmp = TempDir::new().unwrap();
    let docker = fake_docker(tmp.path(), "exec sleep 30", STATS_HANGS);

    let (result, samples) = build(tmp.path(), docker).await;

    assert_eq!(result.unwrap_err(), "build process timed out after 2s");
    assert_eq!(samples, Vec::new());
    // It was running when the time was up
    let pid = stats_pid(tmp.path()).await;
    assert!(!process_exists(pid), "docker stats is still running");
}
