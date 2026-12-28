//! Shell scripts that a test writes and then runs, such as a fake `opencode` or `docker`.

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

/// Writes `content` in `path` and makes it executable.
///
/// Always use this for a script that the test runs, never `std::fs::write`. Tests run on parallel
/// threads, and a process that another thread starts meanwhile has a copy of the file, open for
/// writing, until its `execve`. Linux does not run a file that is open for writing, so the script
/// would fail now and then with `ETXTBSY` ("Text file busy"). Here another process writes the
/// file: the test process never has it open, so it cannot pass it on.
pub fn write_fake_script(path: &Path, content: &str) {
    let mut writer = Command::new("/bin/sh")
        .args(["-c", r#"cat > "$1""#, "sh"])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .expect("start the writer of the script");
    // Dropped after this line, which ends the input of `cat`
    let written = writer.stdin.take().unwrap().write_all(content.as_bytes());
    let status = writer.wait().unwrap();
    assert!(
        status.success() && written.is_ok(),
        "writing {}: {status}, {written:?}",
        path.display()
    );
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}
