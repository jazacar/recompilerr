//! Containers of the Docker runner. Other servers can use the same Docker, so each one marks its
//! containers with its own ID and only ever removes those.

use std::path::Path;
use std::time::Duration;

use tokio::process::Command;
use uuid::Uuid;

const COMMAND_TIMEOUT: Duration = Duration::from_secs(30);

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

async fn run(docker: &str, args: &[&str]) -> Result<String, String> {
    let output = Command::new(docker).args(args).kill_on_drop(true).output();
    let output = tokio::time::timeout(COMMAND_TIMEOUT, output)
        .await
        .map_err(|_| format!("docker {} timed out", args[0]))?
        .map_err(|e| format!("docker {} failed: {}", args[0], e))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("docker {} failed: {}", args[0], stderr.trim()));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}
