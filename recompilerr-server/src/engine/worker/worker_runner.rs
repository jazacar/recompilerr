//! Server side of the isolated builds. A worker does one job and ends. The next one can connect
//! only when the kernel says that the previous one is dead (see `WorkerLayout::is_worker_dead`),
//! so a build can neither survive until the job of another game nor pretend to be the worker.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use tokio::net::UnixListener;
use tokio::sync::{mpsc, Notify};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::data::model::ai_provider_id::AiProviderId;
use crate::data::model::ai_transport_mode::AiTransportMode;
use crate::data::model::build_metrics::BuildMetrics;
use crate::data::model::job_log::JobLog;
use crate::engine::ai::opencode_fallback::allowed_job_models;
use crate::engine::builder::build_output_reader::BuildOutputReader;
use crate::engine::builder::build_runner::{
    configured_build_timeout, run_simulated_pipeline, verify_staged_portable_output,
    BuildOutput, BuildProgress, BuildRequest, BuildRunner, BUILD_CANCELLED,
};
use crate::engine::builder::staged_files::list_staged_files;
use crate::engine::worker::model_gateway::{ModelGateway, OPENCODE_MODELS_URL};
use crate::engine::worker::server_message::ServerMessage;
use crate::engine::worker::worker_build::WorkerBuild;
use crate::engine::worker::worker_event::WorkerEvent;
use crate::engine::worker::worker_layout::WorkerLayout;
use crate::engine::worker::worker_message::{WorkerMessage, PROTOCOL_VERSION};
use crate::engine::worker::worker_session::WorkerSession;
use crate::engine::worker::worker_timings::WorkerTimings;
use crate::util::app_logger;

const GIB: u64 = 1024 * 1024 * 1024;
/// Far more than any game. A build could create a huge file that takes no space on its disk.
const MAX_OUTPUT_BYTES: u64 = 100 * GIB;
const MAX_TEXT_CHARS: usize = 2000;
const LOCK_CHECK: Duration = Duration::from_millis(250);
/// After an error of the shared folder, such as a full disk
const RETRY_BROKEN: Duration = Duration::from_secs(60);
/// The worker restarts after each job, which is not being offline.
const RESTART_MARGIN: Duration = Duration::from_secs(90);

pub struct WorkerRunner {
    inner: Arc<Inner>,
    /// One job at a time
    active: tokio::sync::Mutex<Option<ActiveJob>>,
}

struct Inner {
    layout: WorkerLayout,
    timings: WorkerTimings,
    /// A worker without a job
    idle: Mutex<Option<WorkerSession>>,
    idle_changed: Notify,
    last_seen: Mutex<Option<Instant>>,
    /// Why nothing can be built for now
    broken: Mutex<Option<String>>,
    /// Games that a worker could not clean. They are not tried again until another job ends, so
    /// that they cannot stop the builds of the others.
    not_cleaned: Mutex<Vec<String>>,
    /// Game and size of the copies of the running job
    input: Mutex<(String, u64)>,
}

struct ActiveJob {
    game_id: String,
    session: WorkerSession,
    files: InputFiles,
    model_socket: Option<PathBuf>,
    _gateway: Option<ModelGateway>,
    has_built: bool,
}

impl WorkerRunner {
    /// Nothing happens until `remove_leftovers`.
    pub fn new(layout: WorkerLayout, timings: WorkerTimings) -> Self {
        let inner = Inner {
            layout,
            timings,
            idle: Mutex::new(None),
            idle_changed: Notify::new(),
            last_seen: Mutex::new(None),
            broken: Mutex::new(None),
            not_cleaned: Mutex::default(),
            input: Mutex::default(),
        };
        Self { inner: Arc::new(inner), active: tokio::sync::Mutex::new(None) }
    }

    /// Gets a worker for the job of this game, with its files ready.
    async fn start_job(
        &self,
        req: &BuildRequest,
        progress_tx: &mpsc::Sender<BuildProgress>,
    ) -> Result<ActiveJob, String> {
        let inner = &self.inner;
        inner.wait_until_ready().await?;
        let step = |level, msg: String| BuildProgress {
            progress: 12,
            phase_index: 2,
            label: "Preparing the build worker...".to_string(),
            indeterminate: true,
            log: Some(JobLog::now(level, msg)),
        };
        let start = "[Worker] Copying the files of the game for the isolated build worker.";
        let _ = progress_tx.send(step("info", start.to_string())).await;

        let (copying, cancel) = (Arc::clone(inner), req.cancel.clone());
        let files = InputFiles {
            rom_path: req.rom_path.clone(),
            keys_dir: req.keys_dir.clone(),
            firmware_path: req.firmware_path.clone(),
        };
        *inner.input.lock().unwrap() = (req.game_id.clone(), 0);
        let (input, files) = tokio::task::spawn_blocking(move || {
            copy_input(&copying, &files, &cancel)
        })
        .await
        .map_err(|e| format!("copying the files failed: {}", e))??;

        let token = req.opencode_token.as_deref().map(str::trim).filter(|t| !t.is_empty());
        let (mut gateway, mut model_socket) = (None, None);
        if let Some(token) = token {
            let socket = input.join("model.sock");
            let models = allowed_job_models(&req.opencode_model, &req.opencode_fallback_model);
            let group = inner.layout.group();
            gateway = Some(ModelGateway::start(&socket, group, OPENCODE_MODELS_URL, token, models)?);
            model_socket = Some(socket);
        }

        let session = inner.take_idle().ok_or("the build worker stopped before the build")?;
        // No other process of a build exists now: this worker has not done anything yet
        inner.layout.open_game(&req.game_id)?;
        Ok(ActiveJob {
            game_id: req.game_id.clone(),
            session,
            files,
            model_socket,
            _gateway: gateway,
            has_built: false,
        })
    }

    /// Ends the job with its worker, after asking it to clean the folder of the game.
    async fn end_job(&self, mut job: ActiveJob) {
        let layout = &self.inner.layout;
        let message = ServerMessage::Clean { game_id: job.game_id.clone() };
        match clean(&mut job.session, message, self.inner.timings.clean).await {
            Ok(()) => log_error("mark_clean", layout.mark_clean(&job.game_id)),
            // Done again with the next worker, before any other job
            Err(err) => app_logger::warn("WorkerRunner::end_job", &err),
        }
        self.inner.not_cleaned.lock().unwrap().clear();
        log_error("close_games", layout.close_games());
        self.inner.remove_inputs();
    }

    async fn build(
        &self,
        job: &mut ActiveJob,
        req: &BuildRequest,
        progress_tx: &mpsc::Sender<BuildProgress>,
    ) -> Result<BuildOutput, String> {
        let build = WorkerBuild {
            game_id: req.game_id.clone(),
            console_id: req.console_id,
            game_title: req.game_title.clone(),
            title_id: req.title_id.clone(),
            repo_url: req.repo_url.clone(),
            commit_hash: req.commit_hash.clone(),
            version: req.version.clone(),
            strategy: req.strategy.clone(),
            rom_path: job.files.rom_path.clone(),
            keys_dir: job.files.keys_dir.clone(),
            firmware_path: job.files.firmware_path.clone(),
            firmware_keys: req.firmware_keys.clone(),
            model_socket: job.model_socket.clone(),
            opencode_model: req.opencode_model.clone(),
            opencode_fallback_model: req.opencode_fallback_model.clone(),
            target_os: req.target_os,
            gpu_vendor: req.gpu_vendor,
            cpu_cores: req.cpu_cores,
            is_first: !job.has_built,
        };
        job.has_built = true;
        job.session.send(ServerMessage::Build(Box::new(build)))?;
        let logs = self.follow_build(&mut job.session, req, progress_tx).await?;

        let staged_dir = self
            .inner
            .layout
            .game_root(&req.game_id)
            .join(&req.game_id)
            .join(format!("staged-{}", req.target_os.as_str()));
        let (dir, target_os) = (staged_dir.clone(), req.target_os);
        tokio::task::spawn_blocking(move || {
            verify_staged_portable_output(&dir, target_os)?;
            check_output_size(&dir)
        })
        .await
        .map_err(|e| format!("checking the output failed: {}", e))??;
        Ok(BuildOutput { staged_dir: Some(staged_dir), logs })
    }

    /// Passes on what the worker says until the build ends. Returns the last main steps.
    async fn follow_build(
        &self,
        session: &mut WorkerSession,
        req: &BuildRequest,
        progress_tx: &mpsc::Sender<BuildProgress>,
    ) -> Result<Vec<JobLog>, String> {
        let first_step = BuildProgress {
            progress: 15,
            phase_index: 2,
            label: "Preparing environment...".to_string(),
            indeterminate: false,
            log: None,
        };
        let output =
            BuildOutputReader::new(first_step, progress_tx.clone(), Arc::clone(&req.full_log));
        let mut logs = Vec::new();
        let timeout_secs = configured_build_timeout();
        let timeout = async {
            match timeout_secs {
                Some(secs) => tokio::time::sleep(Duration::from_secs(secs)).await,
                None => std::future::pending().await,
            }
        };
        tokio::pin!(timeout);
        let mut last_metrics_at: Option<Instant> = None;

        let stop_reason = loop {
            tokio::select! {
                biased;
                _ = req.cancel.cancelled() => break BUILD_CANCELLED.to_string(),
                _ = &mut timeout => {
                    break format!("build process timed out after {}s", timeout_secs.unwrap_or_default());
                }
                message = session.recv() => match message {
                    Some(WorkerMessage::Event(WorkerEvent::Output(line))) => {
                        let _ = progress_tx.send(output.event_for(&line).await).await;
                    }
                    Some(WorkerMessage::Event(WorkerEvent::Step(step))) => {
                        let step = checked_step(step, |text| req.full_log.redact(text));
                        output.set_step(step.clone());
                        logs.extend(step.log.clone());
                        logs.drain(..logs.len().saturating_sub(100));
                        let _ = progress_tx.send(step).await;
                    }
                    Some(WorkerMessage::Metrics { cpu_milli_cores }) => {
                        // Untrusted worker telemetry: rate-limit and clamp to the assigned budget.
                        // Never forward to `progress_tx` (no SQLite writes, no stall-timer reset).
                        let now = Instant::now();
                        let allowed = last_metrics_at.is_none_or(|prev| {
                            now.saturating_duration_since(prev)
                                >= self.inner.timings.min_metrics_interval
                        });
                        if allowed {
                            last_metrics_at = Some(now);
                            if let Some(tx) = &req.metrics_tx {
                                let metrics = BuildMetrics::from_milli_cores(
                                    &req.game_id,
                                    cpu_milli_cores,
                                    req.cpu_cores,
                                );
                                let _ = tx.try_send(metrics);
                            }
                        }
                    }
                    Some(WorkerMessage::Ended { error: None }) => return Ok(logs),
                    Some(WorkerMessage::Ended { error: Some(error) }) => {
                        return Err(clean_error(&req.full_log.redact(&error)));
                    }
                    Some(_) => {}
                    None => {
                        return Err("The build worker stopped during the build. It may have run out of memory: check its logs, then try again.".to_string());
                    }
                },
            }
        };

        let _ = session.send(ServerMessage::Stop);
        let deadline = Instant::now() + self.inner.timings.stop;
        loop {
            match session.recv_within(deadline.saturating_duration_since(Instant::now())).await {
                Some(WorkerMessage::Ended { .. }) => break,
                Some(_) => {}
                None => {
                    // Closing the connection ends the worker with everything in it
                    session.closed().cancel();
                    break;
                }
            }
        }
        Err(stop_reason)
    }
}

impl Inner {
    fn remove_inputs(&self) {
        log_error("remove_inputs", self.layout.remove_inputs());
        *self.input.lock().unwrap() = Default::default();
    }

    fn take_idle(&self) -> Option<WorkerSession> {
        let session = self.idle.lock().unwrap().take();
        session.filter(|session| !session.closed().is_cancelled())
    }

    async fn wait_until_ready(&self) -> Result<(), String> {
        let ready = async {
            loop {
                let changed = self.idle_changed.notified();
                tokio::pin!(changed);
                changed.as_mut().enable();
                if let Some(reason) = self.broken.lock().unwrap().clone() {
                    return Err(reason);
                }
                let idle = self.idle.lock().unwrap().as_ref().map(|session| session.closed());
                if idle.is_some_and(|closed| !closed.is_cancelled()) {
                    return Ok(());
                }
                changed.await;
            }
        };
        tokio::time::timeout(self.timings.ready, ready).await.unwrap_or_else(|_| {
            Err("The isolated build worker is not available, and builds never run without it. \
                 Check that its container is running, then try again."
                .to_string())
        })
    }

    fn set_broken(&self, reason: String) {
        app_logger::error("WorkerRunner", &format!("builds are disabled: {}", reason));
        *self.broken.lock().unwrap() =
            Some(format!("The isolated build worker cannot be used: {}.", reason));
        self.idle_changed.notify_waiters();
    }

    /// Offers one worker after another.
    async fn keep_worker(self: Arc<Self>) {
        loop {
            match self.next_session().await {
                Ok(Some(session)) => {
                    let closed = session.closed();
                    *self.broken.lock().unwrap() = None;
                    *self.idle.lock().unwrap() = Some(session);
                    self.idle_changed.notify_waiters();
                    self.see_until_closed(&closed).await;
                    self.idle.lock().unwrap().take_if(|s| s.closed().is_cancelled());
                }
                Ok(None) => {}
                Err(reason) => {
                    self.set_broken(reason);
                    tokio::time::sleep(RETRY_BROKEN).await;
                }
            }
        }
    }

    async fn see_until_closed(&self, closed: &CancellationToken) {
        while !closed.is_cancelled() {
            *self.last_seen.lock().unwrap() = Some(Instant::now());
            let _ = tokio::time::timeout(RESTART_MARGIN / 3, closed.cancelled()).await;
        }
    }

    /// Waits for a new worker. Returns `None` if it was used to clean what another one left.
    async fn next_session(&self) -> Result<Option<WorkerSession>, String> {
        self.layout.close_door()?;
        while !self.layout.is_worker_dead() {
            tokio::time::sleep(LOCK_CHECK).await;
        }
        tokio::time::sleep(self.timings.after_exit).await;
        let listener = self.layout.open_door()?;
        let mut session = self.accept(&listener).await?;
        self.layout.close_door()?;

        let mut unclean = self.layout.unclean_games();
        unclean.retain(|id| !self.not_cleaned.lock().unwrap().contains(id));
        let Some(game_id) = unclean.into_iter().next() else {
            app_logger::info("WorkerRunner", "the build worker is ready");
            return Ok(Some(session));
        };
        app_logger::info("WorkerRunner", &format!("cleaning the interrupted job of {}", game_id));
        self.layout.open_game(&game_id)?;
        let message = ServerMessage::Clean { game_id: game_id.clone() };
        let cleaned = clean(&mut session, message, self.timings.clean).await;
        self.layout.close_games()?;
        match cleaned {
            Ok(()) => self.layout.mark_clean(&game_id)?,
            Err(err) => {
                let msg = format!("{} was not cleaned, trying again after the next job: {}", game_id, err);
                app_logger::warn("WorkerRunner", &msg);
                self.not_cleaned.lock().unwrap().push(game_id);
            }
        }
        Ok(None)
    }

    async fn accept(&self, listener: &UnixListener) -> Result<WorkerSession, String> {
        loop {
            let stream = match listener.accept().await {
                Ok((stream, _)) => stream,
                Err(err) => {
                    app_logger::warn("WorkerRunner::accept", &err.to_string());
                    tokio::time::sleep(LOCK_CHECK).await;
                    continue;
                }
            };
            let user = stream.peer_cred().map_err(|e| e.to_string())?.uid();
            if user != self.layout.user() {
                let msg = format!("refused a worker with user {}: use {}", user, self.layout.user());
                app_logger::error("WorkerRunner::accept", &msg);
                continue;
            }
            let mut session = WorkerSession::start(stream, &self.timings);
            match session.recv_within(Duration::from_secs(10)).await {
                Some(WorkerMessage::Hello { ignores_permissions: true, .. }) => {
                    return Err("this disk does not keep the worker out of closed folders".into());
                }
                Some(WorkerMessage::Hello { protocol: PROTOCOL_VERSION, .. }) => return Ok(session),
                _ => app_logger::error(
                    "WorkerRunner::accept",
                    "refused a worker of another version: use the same image as the server",
                ),
            }
        }
    }
}

async fn clean(
    session: &mut WorkerSession,
    message: ServerMessage,
    limit: Duration,
) -> Result<(), String> {
    session.send(message)?;
    let deadline = Instant::now() + limit;
    loop {
        match session.recv_within(deadline.saturating_duration_since(Instant::now())).await {
            Some(WorkerMessage::Cleaned { error: None }) => return Ok(()),
            Some(WorkerMessage::Cleaned { error: Some(error) }) => return Err(clean_text(&error)),
            Some(_) => {}
            None => return Err("the build worker stopped before cleaning".to_string()),
        }
    }
}

/// A step that the worker reported, with safe values.
fn checked_step(step: BuildProgress, redact: impl Fn(&str) -> String) -> BuildProgress {
    let log = step.log.map(|log| {
        let level = ["ok", "warn", "error"].into_iter().find(|l| *l == log.level);
        let msg = log.msg.replacen("[LocalRunner]", "[Worker]", 1);
        JobLog::now(level.unwrap_or("info"), clean_text(&redact(&msg)))
    });
    BuildProgress {
        progress: step.progress.min(95),
        phase_index: step.phase_index.clamp(2, 4),
        label: clean_text(&redact(&step.label)).chars().take(100).collect(),
        indeterminate: step.indeterminate,
        log,
    }
}

fn clean_text(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(MAX_TEXT_CHARS).collect()
}

/// Keeps both ends of a long error, because the worker adds the cause and what to do at its end.
fn clean_error(text: &str) -> String {
    const START: usize = 1200;
    const END: usize = 600;
    let chars: Vec<char> = text.chars().filter(|c| !c.is_control()).collect();
    if chars.len() <= START + END {
        return chars.into_iter().collect();
    }
    let start: String = chars[..START].iter().collect();
    let end: String = chars[chars.len() - END..].iter().collect();
    format!("{} [...] {}", start, end)
}

fn check_output_size(staged_dir: &Path) -> Result<(), String> {
    let mut total = 0u64;
    for file in list_staged_files(staged_dir)?.files {
        let size = file.open()?.metadata().map_err(|e| e.to_string())?.len();
        total = total.saturating_add(size);
    }
    if total > MAX_OUTPUT_BYTES {
        return Err(format!("The output of the build is too big: {} GB.", total / GIB));
    }
    Ok(())
}

/// What a job gets from the server
#[derive(Default)]
struct InputFiles {
    rom_path: Option<PathBuf>,
    keys_dir: Option<PathBuf>,
    firmware_path: Option<PathBuf>,
}

/// Returns the folder of the job and its copies of the files.
fn copy_input(
    inner: &Inner,
    files: &InputFiles,
    cancel: &CancellationToken,
) -> Result<(PathBuf, InputFiles), String> {
    let layout = &inner.layout;
    let input = layout.create_input()?;
    let mut copies = InputFiles::default();
    if let Some(rom) = &files.rom_path {
        let extension = rom.extension().and_then(|e| e.to_str()).unwrap_or("zip");
        let copy = input.join(format!("rom.{}", extension));
        copy_file(inner, rom, &copy, cancel)?;
        copies.rom_path = Some(copy);
    }
    if let Some(keys) = &files.keys_dir {
        let copy = input.join("keys");
        std::fs::create_dir(&copy).map_err(|e| format!("cannot copy the keys: {}", e))?;
        layout.share_input(&copy)?;
        let entries = std::fs::read_dir(keys).map_err(|e| format!("cannot copy the keys: {}", e))?;
        for entry in entries.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_file())) {
            copy_file(inner, &entry.path(), &copy.join(entry.file_name()), cancel)?;
        }
        copies.keys_dir = Some(copy);
    }
    if let Some(firmware) = &files.firmware_path {
        let copy = input.join("firmware.zip");
        copy_file(inner, firmware, &copy, cancel)?;
        copies.firmware_path = Some(copy);
    }
    Ok((input, copies))
}

fn copy_file(
    inner: &Inner,
    from: &Path,
    to: &Path,
    cancel: &CancellationToken,
) -> Result<(), String> {
    const PART: u64 = 64 * 1024 * 1024;
    let error = |e: std::io::Error| format!("cannot copy a file for the build worker: {}", e);
    let mut source = std::fs::File::open(from).map_err(error)?;
    let mut target = std::fs::File::create_new(to).map_err(error)?;
    while !cancel.is_cancelled() {
        let mut part = Read::by_ref(&mut source).take(PART);
        let copied = std::io::copy(&mut part, &mut target).map_err(error)?;
        if copied == 0 {
            target.flush().map_err(error)?;
            return inner.layout.share_input(to);
        }
        inner.input.lock().unwrap().1 += copied;
    }
    Err(BUILD_CANCELLED.to_string())
}

fn log_error(action: &str, result: Result<(), String>) {
    if let Err(err) = result {
        app_logger::warn(&format!("WorkerRunner::{}", action), &err);
    }
}

#[async_trait]
impl BuildRunner for WorkerRunner {
    fn mode_name(&self) -> &'static str {
        "worker"
    }

    fn isolates_builds(&self) -> bool {
        true
    }

    fn worker_online(&self) -> Option<bool> {
        let last_seen = *self.inner.last_seen.lock().unwrap();
        Some(last_seen.is_some_and(|seen| seen.elapsed() < RESTART_MARGIN))
    }

    /// The builds of a worker have the same user and network, so they could reach each other.
    fn max_parallel_builds(&self) -> Option<usize> {
        Some(1)
    }

    async fn wait_until_ready(&self) -> Result<(), String> {
        self.inner.wait_until_ready().await
    }

    fn own_build_dir(&self, game_id: &str) -> Option<PathBuf> {
        Some(self.inner.layout.game_root(game_id))
    }

    fn is_cleaning(&self, game_id: &str) -> bool {
        // Deleting the folder is a good end for a game that no worker could clean
        self.inner.layout.is_unclean(game_id)
            && !self.inner.not_cleaned.lock().unwrap().iter().any(|id| id == game_id)
    }

    /// Removes the files of a previous run and starts to wait for workers.
    async fn remove_leftovers(&self) {
        let layout = self.inner.layout.clone();
        let prepared = tokio::task::spawn_blocking(move || {
            layout.prepare()?;
            layout.mark_legacy_repos_unclean()?;
            layout.close_games()?;
            layout.remove_inputs()
        });
        match prepared.await.unwrap_or_else(|e| Err(e.to_string())) {
            Ok(()) => {
                tokio::spawn(Arc::clone(&self.inner).keep_worker());
            }
            Err(reason) => self.inner.set_broken(reason),
        }
    }

    async fn run_build(
        &self,
        req: BuildRequest,
        progress_tx: mpsc::Sender<BuildProgress>,
    ) -> Result<BuildOutput, String> {
        if req.simulate {
            return run_simulated_pipeline("WorkerRunner", &req, &progress_tx).await;
        }
        if req.ai_provider != AiProviderId::Opencode || req.ai_transport != AiTransportMode::Cli {
            return Err(format!(
                "Isolated build worker mode currently proxies only OpenCode (CLI) through ModelGateway; configured provider is {} ({}). Switch AI settings to OpenCode (CLI) for isolated worker builds, or use a non-worker build runner for other providers.",
                req.ai_provider.display_name(),
                req.ai_transport.as_str()
            ));
        }
        let mut active = self.active.lock().await;
        let is_usable = active
            .as_ref()
            .is_some_and(|job| job.game_id == req.game_id && !job.session.closed().is_cancelled());
        if !is_usable {
            if let Some(old) = active.take() {
                self.end_job(old).await;
            }
            let started = tokio::select! {
                started = self.start_job(&req, &progress_tx) => started,
                _ = req.cancel.cancelled() => Err(BUILD_CANCELLED.to_string()),
            };
            *active = Some(started?);
        }
        match active.as_mut() {
            Some(job) => self.build(job, &req, &progress_tx).await,
            None => Err("the build worker has no job".to_string()),
        }
    }

    async fn finish_job(&self, game_id: &str) {
        let mut active = self.active.lock().await;
        if let Some(job) = active.take_if(|job| job.game_id == game_id) {
            self.end_job(job).await;
        } else if active.is_none() {
            // A job that did not get to start can leave its copies
            self.inner.remove_inputs();
        }
    }

    fn input_bytes(&self, game_id: &str) -> u64 {
        let input = self.inner.input.lock().unwrap();
        if input.0 == game_id { input.1 } else { 0 }
    }

    async fn remove_game(&self, game_id: &str) {
        let (layout, id) = (self.inner.layout.clone(), game_id.to_string());
        let removed = tokio::task::spawn_blocking(move || layout.remove_game(&id));
        log_error("remove_game", removed.await.unwrap_or_else(|e| Err(e.to_string())));
    }
}
