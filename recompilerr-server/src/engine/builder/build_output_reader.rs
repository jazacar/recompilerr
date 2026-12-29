use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::sync::mpsc;

use crate::data::model::job_log::JobLog;
use crate::engine::builder::build_log::BuildLog;
use crate::engine::builder::build_phase::BuildPhase;
use crate::engine::builder::build_runner::BuildProgress;
use crate::engine::builder::out_of_memory::OUT_OF_MEMORY_MARKER;
use crate::engine::builder::output_level::output_level;
use crate::engine::builder::system_data_check::system_data_line;
use crate::engine::worker::message_io::cut_line;
use crate::util::terminal_text::strip_ansi_codes;

const MAX_CAPTURED_LINES: usize = 400;
/// The agent prints it when it does not follow the build flags of the project (see its prompt)
const FLAGS_CHANGED_MARKER: &str = "BUILD_FLAGS_CHANGED:";
/// The agent prints it when it could not find out whether the finished game starts
pub const START_NOT_CHECKED_MARKER: &str = "START_NOT_CHECKED:";
const MAX_LINE_CHARS: usize = 400;

/// Turns the output of a build command into progress events. Cloned for stdout and stderr, which
/// share the current step.
#[derive(Clone)]
pub struct BuildOutputReader {
    /// Sent with every line, with that line as its log
    step: Arc<Mutex<BuildProgress>>,
    progress_tx: mpsc::Sender<BuildProgress>,
    full_log: Arc<BuildLog>,
}

impl BuildOutputReader {
    pub fn new(
        step: BuildProgress,
        progress_tx: mpsc::Sender<BuildProgress>,
        full_log: Arc<BuildLog>,
    ) -> Self {
        Self {
            step: Arc::new(Mutex::new(step)),
            progress_tx,
            full_log,
        }
    }

    /// Reads until the end and returns the last lines.
    pub async fn read<R: AsyncRead + Unpin>(self, pipe: Option<R>) -> VecDeque<JobLog> {
        let mut collected = VecDeque::with_capacity(MAX_CAPTURED_LINES);
        let Some(pipe) = pipe else {
            return collected;
        };
        let forwarding = self.full_log.is_forwarding();
        if forwarding {
            // The lines go without their step
            let step = self.step.lock().unwrap().clone();
            let _ = self.progress_tx.send(step).await;
        }
        let mut reader = BufReader::new(pipe);
        let mut bytes = Vec::new();
        // Not `lines()`: it stops at the first byte that is not UTF-8
        while matches!(reader.read_until(b'\n', &mut bytes).await, Ok(n) if n > 0) {
            let line = strip_ansi_codes(&String::from_utf8_lossy(&bytes));
            bytes.clear();
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let event = self.event_for(line).await;
            if collected.len() >= MAX_CAPTURED_LINES {
                // The main steps stay: the end of the build looks for the answers of the agent
                let oldest = collected.iter().position(|log: &JobLog| log.detail).unwrap_or(0);
                collected.remove(oldest);
            }
            collected.extend(event.log.clone());
            if forwarding {
                self.full_log.forward(line).await;
            } else {
                let _ = self.progress_tx.send(event).await;
            }
        }
        collected
    }

    /// Changes the step of the next lines.
    pub fn set_step(&self, step: BuildProgress) {
        *self.step.lock().unwrap() = BuildProgress { log: None, ..step };
    }

    pub async fn event_for(&self, line: &str) -> BuildProgress {
        let log = if let Some(phase) = BuildPhase::from_line(line) {
            let mut step = self.step.lock().unwrap();
            step.progress = phase.progress();
            step.phase_index = phase.phase_index();
            step.label = phase.label().to_string();
            step.indeterminate = false;
            JobLog::now("info", format!("[Build] {}", phase.label()))
        } else {
            let answer = system_data_line(line);
            let line = answer.unwrap_or(line);
            let level = output_level(line);
            let is_step = answer.is_some()
                || [FLAGS_CHANGED_MARKER, START_NOT_CHECKED_MARKER, OUT_OF_MEMORY_MARKER]
                    .iter()
                    .any(|marker| line.starts_with(marker));
            // Without secrets before anything else, so that a cut cannot leave half of one
            let line = if is_step {
                self.full_log.redact(line) // the scheduler writes the main steps
            } else {
                self.full_log.write(level, line).await
            };
            // In the worker the line still has its secrets, and the server needs them whole
            let text = if self.full_log.is_forwarding() {
                cut_line(&line).to_string()
            } else {
                line.chars().take(MAX_LINE_CHARS).collect()
            };
            JobLog {
                detail: !is_step,
                ..JobLog::now(level, text)
            }
        };
        BuildProgress {
            log: Some(log),
            ..self.step.lock().unwrap().clone()
        }
    }
}
