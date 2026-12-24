use std::fmt;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use tokio::sync::mpsc;

use crate::data::model::job_log::JobLog;
use crate::util::app_logger;
use crate::util::secret_redactor::SecretRedactor;

/// The start of the log is kept. The rest is written to the last part, and when it is full it
/// replaces the middle one: the log keeps its start and its end within three times this size.
pub const MAX_PART_BYTES: u64 = 8 * 1024 * 1024;
const MAX_LINE_BYTES: usize = 64 * 1024;
/// In reading order
pub const PARTS: [&str; 3] = ["1-start.log", "2-middle.log", "3-end.log"];

/// Complete output of a build job, without secrets. The default one writes nothing.
#[derive(Default)]
pub struct BuildLog {
    redactor: SecretRedactor,
    lines: Option<mpsc::Sender<String>>,
    /// In the worker: gets the output of the tools instead of the progress of the build
    raw_output: Option<mpsc::Sender<String>>,
}

// Not derived, so that the secrets never reach a log
impl fmt::Debug for BuildLog {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("BuildLog")
    }
}

impl BuildLog {
    /// Writes to `dir` until the log is dropped. Without a folder the build goes on without a file.
    pub fn create(dir: &Path, redactor: SecretRedactor, max_part_bytes: u64) -> Self {
        let mut file = match LogFile::create(dir, max_part_bytes) {
            Ok(file) => file,
            Err(err) => {
                app_logger::warn("BuildLog::create", &format!("no log in {:?}: {}", dir, err));
                return Self { redactor, ..Self::default() };
            }
        };
        // A slow disk must block this thread and not the server
        let (tx, mut rx) = mpsc::channel::<String>(1024);
        tokio::task::spawn_blocking(move || {
            while let Some(line) = rx.blocking_recv() {
                let written = file.write_line(&line).and_then(|_| {
                    // Up to date for downloads whenever the build pauses
                    if rx.is_empty() { file.part.flush() } else { Ok(()) }
                });
                if let Err(err) = written {
                    app_logger::warn("BuildLog::write", &format!("log stopped: {}", err));
                    return;
                }
            }
        });
        Self { redactor, lines: Some(tx), raw_output: None }
    }

    /// Sends the output of the tools as it is, for the server to process it. Only the server knows
    /// the secrets to remove.
    pub fn forwarding(raw_output: mpsc::Sender<String>) -> Self {
        Self { raw_output: Some(raw_output), ..Self::default() }
    }

    pub fn is_forwarding(&self) -> bool {
        self.raw_output.is_some()
    }

    pub async fn forward(&self, line: &str) {
        if let Some(raw_output) = &self.raw_output {
            let _ = raw_output.send(line.to_string()).await;
        }
    }

    pub fn redact(&self, text: &str) -> String {
        self.redactor.redact(text)
    }

    /// Returns the text without secrets.
    pub async fn write(&self, level: &str, text: &str) -> String {
        let text = self.redact(text);
        let log = JobLog::now(level, text.as_str());
        self.write_step(&log).await;
        text
    }

    /// For text that has no secrets, such as the messages of the server.
    pub async fn write_step(&self, log: &JobLog) {
        if let Some(lines) = &self.lines {
            let _ = lines.send(format!("{} {:<5} {}", log.ts, log.level, log.msg)).await;
        }
    }
}

struct LogFile {
    dir: PathBuf,
    max_part_bytes: u64,
    part: BufWriter<File>,
    part_bytes: u64,
    /// Some output between the start and the middle was removed
    has_gap: bool,
}

impl LogFile {
    fn create(dir: &Path, max_part_bytes: u64) -> std::io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        Ok(Self {
            dir: dir.to_path_buf(),
            max_part_bytes,
            part: BufWriter::new(File::create(dir.join(PARTS[0]))?),
            part_bytes: 0,
            has_gap: false,
        })
    }

    fn write_line(&mut self, line: &str) -> std::io::Result<()> {
        let line = &line[..line.floor_char_boundary(MAX_LINE_BYTES)];
        let bytes = line.len() as u64 + 1;
        if self.part_bytes > 0 && self.part_bytes + bytes > self.max_part_bytes {
            self.next_part()?;
        }
        self.part_bytes += bytes;
        writeln!(self.part, "{}", line)
    }

    fn next_part(&mut self) -> std::io::Result<()> {
        self.part.flush()?;
        let [start, middle, end] = PARTS.map(|name| self.dir.join(name));
        if end.exists() {
            if middle.exists() && !self.has_gap {
                let mut start = File::options().append(true).open(start)?;
                writeln!(start, "[... output removed here to limit the size of the log ...]")?;
                self.has_gap = true;
            }
            std::fs::rename(&end, &middle)?;
        }
        self.part = BufWriter::new(File::create(end)?);
        self.part_bytes = 0;
        Ok(())
    }
}
