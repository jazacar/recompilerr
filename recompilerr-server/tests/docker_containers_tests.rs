//! Removal of the build containers that a previous run of the server left behind.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use recompilerr_server::engine::builder::docker_containers::{
    load_or_create_server_id, remove_leftover_containers,
};
use tempfile::TempDir;
use tokio::sync::Mutex;

/// One test at a time writes and runs its `docker`. A process started meanwhile by another test
/// would inherit the open file, and running it would fail with "Text file busy".
static FAKE_DOCKER: Mutex<()> = Mutex::const_new(());

/// A `docker` that writes down how it is called. `ps` prints `containers`.
fn fake_docker(tmp: &TempDir, containers: &str, exit_code: u8) -> PathBuf {
    let path = tmp.path().join("docker");
    let script = format!(
        "#!/bin/sh\necho \"$*\" >> '{}'\n[ \"$1\" != ps ] || printf '{}'\nexit {}\n",
        tmp.path().join("calls").display(),
        containers,
        exit_code
    );
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn calls(tmp: &TempDir) -> String {
    std::fs::read_to_string(tmp.path().join("calls")).unwrap()
}

#[tokio::test]
async fn test_only_the_containers_of_this_server_are_removed() {
    let _guard = FAKE_DOCKER.lock().await;
    let tmp = TempDir::new().unwrap();
    let docker = fake_docker(&tmp, "aaa\\nbbb\\n", 0);
    let removed = remove_leftover_containers(docker.to_str().unwrap(), "my-id").await;
    assert_eq!(removed, Ok(2));
    assert_eq!(
        calls(&tmp),
        "ps --all --quiet --filter label=recompilerr.server=my-id\nrm --force aaa bbb\n"
    );
}

#[tokio::test]
async fn test_nothing_is_removed_without_containers_or_without_docker() {
    let _guard = FAKE_DOCKER.lock().await;
    let tmp = TempDir::new().unwrap();
    let docker = fake_docker(&tmp, "", 0);
    assert_eq!(remove_leftover_containers(docker.to_str().unwrap(), "my-id").await, Ok(0));
    assert_eq!(calls(&tmp).lines().count(), 1);

    let docker = fake_docker(&tmp, "aaa\\n", 1);
    assert!(remove_leftover_containers(docker.to_str().unwrap(), "my-id").await.is_err());
    assert!(!calls(&tmp).contains("rm "));
    assert!(remove_leftover_containers("/nonexistent/docker", "my-id").await.is_err());
}

#[test]
fn test_the_server_keeps_its_id() {
    let (one, other) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let id = load_or_create_server_id(one.path()).unwrap();
    assert_eq!(load_or_create_server_id(one.path()).unwrap(), id);
    assert_ne!(load_or_create_server_id(other.path()).unwrap(), id);
    // An empty label value would match nothing useful
    std::fs::write(one.path().join("server.id"), "").unwrap();
    assert!(!load_or_create_server_id(one.path()).unwrap().is_empty());
}
