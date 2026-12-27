//! CPU use of a build container of the Docker runner. The build runs under the Docker daemon, not
//! under the local `docker run` client, so only the daemon can tell how much CPU it takes.

use std::process::Stdio;
use std::time::Duration;

use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::data::model::build_metrics::BuildMetrics;
use crate::util::cpu_usage::parse_docker_stats_cpu_cores;

const STATS_TIMEOUT: Duration = Duration::from_secs(10);
/// The answer is a single short percentage
const MAX_STATS_BYTES: u64 = 256;

/// Sends the CPU use of `container` every `interval` until `stop` is cancelled. A sample that
/// cannot be read is skipped. No `docker` process is left running when the task ends.
pub fn spawn_container_cpu_sampler(
    docker: String,
    container: String,
    game_id: String,
    cpu_cores: u32,
    interval: Duration,
    metrics_tx: mpsc::Sender<BuildMetrics>,
    stop: CancellationToken,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticks = tokio::time::interval(interval);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        // Consume the immediate first tick: the container does not exist yet
        ticks.tick().await;
        loop {
            tokio::select! {
                biased;
                _ = stop.cancelled() => break,
                _ = ticks.tick() => {}
            }
            let Some(cores) = read_container_cpu_cores(&docker, &container, &stop).await else {
                continue;
            };
            if stop.is_cancelled() {
                break;
            }
            let _ = metrics_tx.try_send(BuildMetrics::from_cores(&game_id, cores, cpu_cores));
        }
    })
}

/// Asks `docker stats` once. `None` if it fails, takes too long or `stop` is cancelled meanwhile.
async fn read_container_cpu_cores(
    docker: &str,
    container: &str,
    stop: &CancellationToken,
) -> Option<f32> {
    let mut child = Command::new(docker)
        .args(["stats", "--no-stream", "--format", "{{.CPUPerc}}", container])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    let stdout = child.stdout.take()?;
    let answer = async {
        let mut output = String::new();
        stdout
            .take(MAX_STATS_BYTES)
            .read_to_string(&mut output)
            .await
            .ok()?;
        child.wait().await.ok()?.success().then_some(output)
    };
    let output = tokio::select! {
        output = tokio::time::timeout(STATS_TIMEOUT, answer) => output.ok().flatten(),
        _ = stop.cancelled() => None,
    };
    if output.is_none() {
        // Kills and collects it; it does nothing if it already ended
        let _ = child.kill().await;
    }
    parse_docker_stats_cpu_cores(&output?)
}
