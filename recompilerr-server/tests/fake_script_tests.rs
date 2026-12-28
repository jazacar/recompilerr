//! The scripts that tests write and run (#167).
#![cfg(unix)]

#[allow(dead_code)]
mod fakes;

use std::process::Command;

use tempfile::TempDir;

use fakes::fake_script::write_fake_script;

/// Every thread starts processes while the others write their scripts. With `std::fs::write`
/// instead of the helper, some of these runs fail with "Text file busy".
#[test]
fn a_new_script_runs_while_other_threads_start_processes() {
    let tmp = TempDir::new().unwrap();
    std::thread::scope(|scope| {
        for thread in 0..8 {
            let dir = tmp.path();
            scope.spawn(move || {
                for run in 0..50 {
                    let script = dir.join(format!("script-{thread}-{run}.sh"));
                    write_fake_script(&script, "#!/bin/sh\nexit 0\n");
                    let status = Command::new(&script).status();
                    assert!(status.as_ref().is_ok_and(|s| s.success()), "{status:?}");
                }
            });
        }
    });
}
