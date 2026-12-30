//! What the user reads when the system kills a process of an isolated build for lack of memory.

use std::time::Duration;

/// Starts the line that the build worker adds to the log. `BuildOutputReader` shows it as a warning.
pub const OUT_OF_MEMORY_MARKER: &str = "[Worker] Out of memory:";
const STALL_ERROR: &str =
    "The system killed a process of the build for lack of memory, and then the build stopped moving";
const ADVICE: &str = "Raise RECOMPILERR_WORKER_MEMORY, add RAM or swap to the server, or assign \
                      fewer CPU cores to the job.";

const MIB: u64 = 1024 * 1024;

/// `limit` is always the one of the build worker, in bytes.
pub fn out_of_memory_warning(kills: u64, limit: Option<u64>) -> String {
    let killed = match kills {
        1 => "a process of the build".to_string(),
        _ => format!("{} processes of the build", kills),
    };
    format!(
        "{} the system killed {}{}. The build can recover if it tries again with fewer parallel jobs.",
        OUT_OF_MEMORY_MARKER,
        killed,
        limit_note(limit)
    )
}

/// For a build that was stopped because it did not move after losing a process.
pub fn out_of_memory_stall(limit: Option<u64>, window: Duration) -> String {
    let idle = match window.as_secs() {
        secs if secs >= 120 => format!("{} minutes", secs / 60),
        secs => format!("{} seconds", secs),
    };
    format!(
        "{}: no output and almost no CPU use for {}{}. {}",
        STALL_ERROR,
        idle,
        limit_note(limit),
        ADVICE
    )
}

/// Such an error already says the cause and what to do.
pub fn is_out_of_memory_stall(error: &str) -> bool {
    error.contains(STALL_ERROR)
}

/// For a build that ended by itself with this error after losing a process.
pub fn with_out_of_memory_cause(error: &str, limit: Option<u64>) -> String {
    let end = if error.trim_end().ends_with(['.', '!', '?']) { "" } else { "." };
    format!(
        "{}{} During the build the system also killed a process for lack of memory{}, which may be the cause. {}",
        error.trim_end(),
        end,
        limit_note(limit),
        ADVICE
    )
}

/// For a build whose main process was killed.
pub fn killed_build(limit: Option<u64>) -> String {
    format!(
        "The build was killed, probably because it used all the memory of the build worker{}. {}",
        limit_note(limit),
        ADVICE
    )
}

fn limit_note(limit: Option<u64>) -> String {
    let Some(bytes) = limit else {
        return String::new();
    };
    let mib = bytes / MIB;
    if mib < 1024 {
        return format!(" (memory limit: {} MB)", mib);
    }
    let gib = format!("{:.1}", mib as f64 / 1024.0);
    format!(" (memory limit: {} GB)", gib.trim_end_matches(".0"))
}
