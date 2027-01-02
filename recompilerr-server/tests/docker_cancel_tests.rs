//! Containers of cancelled builds of the Docker runner (#175), with a `docker` that is a shell
//! script. Like the daemon, it goes on creating a container after its client was stopped.
#![cfg(target_os = "linux")]

#[allow(dead_code)]
mod fakes;

use std::path::{Path, PathBuf};
use std::time::Duration;

use tempfile::TempDir;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use recompilerr_server::data::model::console_id::ConsoleId;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::engine::builder::build_runner::{
    BuildRequest, BuildRunner, DockerRunner, BUILD_CANCELLED,
};

use fakes::fake_script::write_fake_script;

/// How long the fake daemon takes to create a container.
const CREATION: Duration = Duration::from_millis(500);

/// A `docker` with its containers as files of `$dir/containers`. It writes down the commands in
/// `$dir/calls`. The daemon is a process of its own, which stopping the client does not stop.
///
/// `has_image` is what `image inspect` answers, `start` is what a started container does, and
/// `create_status` is the exit status of a creation.
fn fake_docker(dir: &Path, has_image: bool, create_status: u8, start: &str) -> PathBuf {
    let path = dir.join("docker");
    let script = format!(
        r#"#!/bin/sh
dir='{dir}'
command=$1
echo "$@" >> "$dir/calls"
name() {{ while [ $# -gt 1 ]; do [ "$1" != --name ] || {{ echo "$2"; return; }}; shift; done; }}
# The request to the daemon, which creates the container whatever happens to this client
request() {{
    ( env -i /usr/bin/setsid /bin/sh -c "sleep {creation}; touch '$dir/containers/$1'" >/dev/null 2>&1 & )
    touch "$dir/requested"
}}
wait_for() {{ while [ ! -e "$dir/containers/$1" ]; do sleep 0.02; done; }}
case "$command" in
image) exit {image_status} ;;
pull) touch "$dir/pulling"; exec sleep 30 ;;
create)
    request "$(name "$@")"; wait_for "$(name "$@")"
    echo 'Error response from daemon: as asked' >&2; exit {create_status} ;;
run)
    request "$(name "$@")"; wait_for "$(name "$@")"
    {start} ;;
start)
    for last; do :; done
    [ -e "$dir/containers/$last" ] || exit 1
    touch "$dir/started"
    {start} ;;
rm)
    for last; do :; done
    rm "$dir/containers/$last" 2>/dev/null || {{ echo "Error: No such container: $last" >&2; exit 1; }} ;;
esac
"#,
        dir = dir.display(),
        creation = CREATION.as_secs_f32(),
        image_status = u8::from(!has_image),
    );
    std::fs::create_dir(dir.join("containers")).unwrap();
    write_fake_script(&path, &script);
    path
}

fn request(dir: &Path) -> BuildRequest {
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
        metrics_tx: None,
    }
}

/// Runs a build, and cancels it as soon as the fake writes `$dir/<cancel_at>`.
async fn build(dir: &Path, docker: PathBuf, cancel_at: Option<&str>) -> Result<(), String> {
    let runner = DockerRunner::new(dir)
        .with_docker_client(docker.to_str().unwrap(), Duration::from_secs(1));
    let (progress_tx, mut progress_rx) = mpsc::channel(256);
    tokio::spawn(async move { while progress_rx.recv().await.is_some() {} });
    let req = request(dir);
    let cancel = req.cancel.clone();
    let job = tokio::spawn(async move { runner.run_build(req, progress_tx).await });
    if let Some(marker) = cancel_at {
        let marker = dir.join(marker);
        tokio::time::timeout(Duration::from_secs(10), async {
            while !marker.exists() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{} never happened", marker.display()));
        cancel.cancel();
    }
    let result = tokio::time::timeout(Duration::from_secs(20), job).await;
    result.expect("the build did not end").unwrap().map(|_| ())
}

/// Containers left once the daemon has had time to finish every creation.
async fn containers(dir: &Path) -> usize {
    tokio::time::sleep(CREATION * 3).await;
    std::fs::read_dir(dir.join("containers")).unwrap().count()
}

fn calls(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("calls")).unwrap()
}

#[tokio::test]
async fn test_no_container_is_left_when_cancelled_while_it_is_created() {
    let tmp = TempDir::new().unwrap();
    let docker = fake_docker(tmp.path(), true, 0, "exec sleep 30");

    let result = build(tmp.path(), docker, Some("requested")).await;

    assert_eq!(result.unwrap_err(), BUILD_CANCELLED);
    assert_eq!(containers(tmp.path()).await, 0, "{}", calls(tmp.path()));
    assert!(!tmp.path().join("started").exists(), "a cancelled build started");
}

#[tokio::test]
async fn test_no_container_is_left_when_cancelled_while_it_runs() {
    let tmp = TempDir::new().unwrap();
    let docker = fake_docker(tmp.path(), true, 0, "exec sleep 30");

    let result = build(tmp.path(), docker, Some("started")).await;

    assert_eq!(result.unwrap_err(), BUILD_CANCELLED);
    assert_eq!(containers(tmp.path()).await, 0);
    // Only its own, by its exact name
    let calls = calls(tmp.path());
    let name = calls.split_whitespace().skip_while(|arg| *arg != "--name").nth(1).unwrap();
    assert!(name.starts_with("recompilerr-build-"), "{name}");
    assert!(calls.lines().any(|call| call == format!("rm --force {name}")), "{calls}");
}

#[tokio::test]
async fn test_no_container_is_left_when_it_fails() {
    // Created with an error, and created but failing to run
    for (create_status, start) in [(1, "exit 0"), (0, "exit 1")] {
        let tmp = TempDir::new().unwrap();
        let docker = fake_docker(tmp.path(), true, create_status, start);

        let result = build(tmp.path(), docker, None).await;

        assert!(result.is_err());
        assert_eq!(containers(tmp.path()).await, 0, "{}", calls(tmp.path()));
    }
}

#[tokio::test]
async fn test_a_download_of_the_image_can_be_cancelled() {
    let tmp = TempDir::new().unwrap();
    let docker = fake_docker(tmp.path(), false, 0, "exit 0");

    let result = build(tmp.path(), docker, Some("pulling")).await;

    assert_eq!(result.unwrap_err(), BUILD_CANCELLED);
    assert_eq!(containers(tmp.path()).await, 0);
    assert!(!calls(tmp.path()).contains("create "), "{}", calls(tmp.path()));
}
