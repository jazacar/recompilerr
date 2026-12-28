//! Containers of the Docker runner. Other servers can use the same Docker, so each one marks its
//! containers with its own ID and only ever removes those.

use std::path::Path;
use std::time::Duration;

use tokio::process::Command;
use uuid::Uuid;

use crate::util::app_logger;

const COMMAND_TIMEOUT: Duration = Duration::from_secs(30);
/// Longer, because a busy daemon is slow and an abandoned creation can leave the container behind
const CREATE_TIMEOUT: Duration = Duration::from_secs(300);

/// Random ID of this server, created once in its data folder.
pub fn load_or_create_server_id(data_dir: &Path) -> std::io::Result<String> {
    let path = data_dir.join("server.id");
    if let Ok(id) = std::fs::read_to_string(&path) {
        if let Ok(id) = Uuid::parse_str(id.trim()) {
            return Ok(id.to_string());
        }
    }
    let id = Uuid::new_v4().to_string();
    std::fs::write(&path, &id)?;
    Ok(id)
}

pub fn container_label(server_id: &str) -> String {
    format!("recompilerr.server={}", server_id)
}

/// Removes the build containers that a previous run of this server left behind, running or not.
/// Returns how many there were.
pub async fn remove_leftover_containers(docker: &str, server_id: &str) -> Result<usize, String> {
    let filter = format!("label={}", container_label(server_id));
    let listed = run(docker, &["ps", "--all", "--quiet", "--filter", &filter]).await?;
    let ids: Vec<&str> = listed.split_whitespace().collect();
    if ids.is_empty() {
        return Ok(0);
    }
    run(docker, &[&["rm", "--force"], ids.as_slice()].concat()).await?;
    Ok(ids.len())
}

pub async fn has_image(docker: &str, image: &str) -> bool {
    run(docker, &["image", "inspect", "--format", "{{.Id}}", image]).await.is_ok()
}

/// Creates a container, without starting it. Do not interrupt it when a build is cancelled: the
/// daemon goes on with the request of a client that is gone, and can create the container after it
/// was removed. Once this returns, `remove_container` finds it.
pub async fn create_container(docker: &str, args: &[&str]) -> Result<(), String> {
    let args = [&["create"], args].concat();
    run_with_timeout(docker, &args, CREATE_TIMEOUT).await.map(|_| ())
}

/// Removes the container with exactly this name, running or not, if it is still there.
pub async fn remove_container(docker: &str, name: &str) {
    let Err(err) = run(docker, &["rm", "--force", name]).await else {
        return;
    };
    // It ended by itself, and `--rm` removed it or is doing it
    if !err.contains("No such container") && !err.contains("already in progress") {
        app_logger::warn("docker_containers::remove_container", &format!("{}: {}", name, err));
    }
}

async fn run(docker: &str, args: &[&str]) -> Result<String, String> {
    run_with_timeout(docker, args, COMMAND_TIMEOUT).await
}

async fn run_with_timeout(docker: &str, args: &[&str], limit: Duration) -> Result<String, String> {
    let output = Command::new(docker).args(args).kill_on_drop(true).output();
    let output = tokio::time::timeout(limit, output)
        .await
        .map_err(|_| format!("docker {} timed out", args[0]))?
        .map_err(|e| format!("docker {} failed: {}", args[0], e))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("docker {} failed: {}", args[0], stderr.trim()));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}
