//! Main process of the worker container. It does one job, always of a single game, and ends: Docker
//! then starts it again, with empty temporary folders and none of the old processes.
//!
//! Builds have the same user as this process, so it relies on being process 1 of the container: the
//! kernel ignores the signals that they could use to pause or kill it. It is also marked so that
//! they cannot read its memory. It holds a lock that tells the server when it ends.

use std::fs::File;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use tokio::io::BufReader;
use tokio::net::unix::OwnedWriteHalf;
use tokio::net::UnixStream;
use tokio::process::ChildStdout;
use tokio::sync::mpsc;

use crate::engine::builder::out_of_memory::{
    killed_build, out_of_memory_stall, out_of_memory_warning, with_out_of_memory_cause,
};
use crate::engine::worker::memory_watch::{MemoryAction, MemoryWatch};
use crate::engine::worker::message_io::{read_message, write_message};
use crate::engine::worker::server_message::ServerMessage;
use crate::engine::worker::worker_event::WorkerEvent;
use crate::engine::worker::worker_layout::WorkerLayout;
use crate::engine::worker::worker_message::{WorkerMessage, PROTOCOL_VERSION};
use crate::util::cpu_usage::{
    compute_cpu_cores_used, cores_to_milli_cores, read_container_cpu_usage_usec,
};
use crate::util::memory_usage::{read_memory_limit, read_oom_kills};

pub const JOB_COMMAND: &str = "build-job";
const RETRY: Duration = Duration::from_millis(500);
const METRICS_INTERVAL: Duration = Duration::from_secs(2);
/// For the processes of a cancelled build to end by themselves
const TERM_GRACE: Duration = Duration::from_secs(5);
const KILL_GRACE: Duration = Duration::from_secs(30);

type Inbox = mpsc::Receiver<ServerMessage>;
type Exits = mpsc::UnboundedReceiver<(i32, i32)>;

/// Main function of the worker container. Returns when the container has to start again.
pub fn run(worker_dir: &Path) -> Result<(), String> {
    // SAFETY: these calls only take and return numbers
    let (pid, user) = unsafe { (libc::getpid(), libc::geteuid()) };
    if pid != 1 {
        // It ends every process that it can see, which elsewhere would be the ones of the user
        return Err("the build worker must be the main process of its own container".to_string());
    }
    if user == 0 {
        return Err("the build worker must not run as root".to_string());
    }
    // SAFETY: changes a flag of this process
    if unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) } != 0 {
        return Err("cannot protect the memory of the build worker".to_string());
    }
    let layout = WorkerLayout::new(worker_dir);
    let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
    runtime.block_on(async {
        println!("waiting for the server");
        let (stream, _lock) = connect(&layout).await;
        println!("connected to the server");
        serve(&layout, stream).await
    })
}

/// Waits until the server opens the folder with the lock and the socket.
async fn connect(layout: &WorkerLayout) -> (UnixStream, File) {
    loop {
        if let Ok(lock) = File::open(layout.lock_path()) {
            // The server also takes it for an instant, to check it
            if lock.try_lock().is_ok() {
                if let Ok(stream) = UnixStream::connect(layout.socket_path()).await {
                    return (stream, lock);
                }
            }
        }
        tokio::time::sleep(RETRY).await;
    }
}

async fn serve(layout: &WorkerLayout, stream: UnixStream) -> Result<(), String> {
    let (reader, mut server) = stream.into_split();
    let hello = WorkerMessage::Hello {
        protocol: PROTOCOL_VERSION,
        ignores_permissions: std::fs::read_dir(layout.closed_dir()).is_ok(),
    };
    send(&mut server, &hello).await?;

    let (inbox_tx, mut inbox) = mpsc::channel(16);
    tokio::spawn(async move {
        let mut reader = BufReader::new(reader);
        while let Some(Ok(message)) = read_message(&mut reader).await {
            if inbox_tx.send(message).await.is_err() {
                return;
            }
        }
    });
    let mut exits = collect_exits();

    // Without the server there is nothing to do: ending stops the build
    while let Some(message) = inbox.recv().await {
        match &message {
            ServerMessage::Ping => send(&mut server, &WorkerMessage::Pong).await?,
            ServerMessage::Stop => {}
            ServerMessage::Build(_) => {
                let error = run_job(&message, &mut server, &mut inbox, &mut exits, true).await?;
                send(&mut server, &WorkerMessage::Ended { error }).await?;
            }
            ServerMessage::Clean { .. } => {
                stop_processes(false).await?;
                let error = run_job(&message, &mut server, &mut inbox, &mut exits, false).await?;
                return send(&mut server, &WorkerMessage::Cleaned { error }).await;
            }
        }
    }
    Err("the connection with the server was closed".to_string())
}

async fn send(server: &mut OwnedWriteHalf, message: &WorkerMessage) -> Result<(), String> {
    write_message(server, message)
        .await
        .map_err(|e| format!("cannot answer the server: {}", e))
}

/// Runs the process of a job and passes on what it says. When it returns, none of its processes is
/// left. Returns why the job failed, or an error if the worker cannot go on.
async fn run_job(
    message: &ServerMessage,
    server: &mut OwnedWriteHalf,
    inbox: &mut Inbox,
    exits: &mut Exits,
    is_build: bool,
) -> Result<Option<String>, String> {
    let stall_secs = std::env::var("RECOMPILERR_OOM_STALL_SECS").ok();
    let mut memory = MemoryWatch::new(
        read_oom_kills().filter(|_| is_build),
        MemoryWatch::parse_window(stall_secs.as_deref()),
        Instant::now(),
    );
    let error = |e: std::io::Error| format!("cannot start the job: {}", e);
    let program = std::env::current_exe().map_err(error)?;
    // Not a tokio command: `collect_exits` is what waits for the processes here
    let mut command = std::process::Command::new(program);
    command
        .arg(JOB_COMMAND)
        .env_clear()
        .env("LANG", "C.UTF-8")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    for name in ["PATH", "RECOMPILERR_WORKER_DIR"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    let mut child = command.spawn().map_err(error)?;
    let pid = child.id() as i32;
    if let Some(stdin) = child.stdin.take() {
        let mut stdin = tokio::process::ChildStdin::from_std(stdin).map_err(error)?;
        // If it fails, the process ended, which is seen below
        let _ = write_message(&mut stdin, message).await;
    }
    let stdout = child.stdout.take().ok_or("the job has no output")?;
    let mut events = read_events(ChildStdout::from_std(stdout).map_err(error)?);

    let mut metrics_interval = tokio::time::interval(METRICS_INTERVAL);
    metrics_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut prev_cpu = if is_build {
        read_container_cpu_usage_usec().map(|usec| (usec, Instant::now()))
    } else {
        None
    };
    if is_build {
        // Consume the immediate first tick so the first metric is emitted after METRICS_INTERVAL.
        metrics_interval.tick().await;
    }

    let mut result = None;
    let mut stopped = false;
    let mut stalled = false;
    let mut events_open = true;
    let status = loop {
        tokio::select! {
            event = events.recv(), if events_open => match event {
                Some(WorkerEvent::Result { error }) => result = Some(error),
                Some(event) => {
                    memory.saw_event(Instant::now());
                    send(server, &WorkerMessage::Event(event)).await?;
                }
                None => events_open = false,
            },
            message = inbox.recv() => match message {
                Some(ServerMessage::Ping) => send(server, &WorkerMessage::Pong).await?,
                Some(ServerMessage::Stop) if !stopped => {
                    stopped = true;
                    stop_processes(true).await?;
                }
                Some(_) => {}
                None => return Err("the connection with the server was closed".to_string()),
            },
            _ = metrics_interval.tick(), if is_build && !stopped && !stalled => {
                let mut used_cores = None;
                if let Some(curr_usec) = read_container_cpu_usage_usec() {
                    let now = Instant::now();
                    if let Some((prev_usec, prev_at)) = prev_cpu {
                        let elapsed = now.saturating_duration_since(prev_at).as_secs_f64();
                        let cores = compute_cpu_cores_used(prev_usec, curr_usec, elapsed);
                        let cpu_milli_cores = cores_to_milli_cores(cores);
                        send(server, &WorkerMessage::Metrics { cpu_milli_cores }).await?;
                        // Zero also stands for a sample that is not valid
                        used_cores = (curr_usec >= prev_usec && elapsed > 0.0).then_some(cores);
                    }
                    prev_cpu = Some((curr_usec, now));
                }
                match memory.check(read_oom_kills(), used_cores, Instant::now()) {
                    MemoryAction::Nothing => {}
                    MemoryAction::Warn(kills) => warn_out_of_memory(server, kills).await?,
                    MemoryAction::Stop => {
                        stalled = true;
                        stop_processes(false).await?;
                    }
                }
            }
            Some((ended, status)) = exits.recv() => if ended == pid {
                break status;
            },
        }
    };
    // Also the processes that the build left running
    stop_processes(false).await?;
    while let Ok(Some(event)) = tokio::time::timeout(Duration::from_secs(5), events.recv()).await {
        match event {
            WorkerEvent::Result { error } => result = Some(error),
            event => send(server, &WorkerMessage::Event(event)).await?,
        }
    }
    // A kill of the last seconds was not seen yet
    if let Some(kills) = memory.finish(read_oom_kills()).filter(|_| !stopped) {
        warn_out_of_memory(server, kills).await?;
    }
    Ok(job_error(JobEnd {
        result,
        stopped,
        stalled: stalled.then(|| memory.window()),
        was_killed: libc::WIFSIGNALED(status) && libc::WTERMSIG(status) == libc::SIGKILL,
        lost_a_process: memory.has_kills(),
        memory_limit: read_memory_limit(),
    }))
}

/// As a line of the build, which does not change its progress.
async fn warn_out_of_memory(server: &mut OwnedWriteHalf, kills: u64) -> Result<(), String> {
    let line = out_of_memory_warning(kills, read_memory_limit());
    println!("{}", line);
    send(server, &WorkerMessage::Event(WorkerEvent::Output(line))).await
}

/// How a job ended
#[derive(Debug, Clone, Default)]
pub struct JobEnd {
    /// What the job said at its end, if it could: nothing, or its error
    pub result: Option<Option<String>>,
    /// Because the server asked for it
    pub stopped: bool,
    /// It lost a process and then did nothing for this time, so it was stopped
    pub stalled: Option<Duration>,
    /// Its main process ended with SIGKILL
    pub was_killed: bool,
    /// The system killed some of its processes for lack of memory
    pub lost_a_process: bool,
    /// In bytes
    pub memory_limit: Option<u64>,
}

/// Why the job failed, or `None` if it ended well.
pub fn job_error(end: JobEnd) -> Option<String> {
    let limit = end.memory_limit;
    let error = match (end.result, end.stalled) {
        _ if end.stopped => return Some("build stopped".to_string()),
        (Some(None), _) => return None,
        (_, Some(window)) => return Some(out_of_memory_stall(limit, window)),
        (Some(Some(error)), None) => error,
        (None, None) if end.was_killed => return Some(killed_build(limit)),
        (None, None) => "The process of the build ended unexpectedly.".to_string(),
    };
    Some(if end.lost_a_process { with_out_of_memory_cause(&error, limit) } else { error })
}

fn read_events(stdout: ChildStdout) -> mpsc::Receiver<WorkerEvent> {
    let (tx, rx) = mpsc::channel(64);
    tokio::spawn(async move {
        let mut reader = BufReader::new(stdout);
        while let Some(Ok(event)) = read_message(&mut reader).await {
            if tx.send(event).await.is_err() {
                return;
            }
        }
    });
    rx
}

/// As process 1, this one inherits every process that loses its parent, and has to collect them all
/// when they end.
fn collect_exits() -> Exits {
    let (tx, rx) = mpsc::unbounded_channel();
    std::thread::spawn(move || loop {
        let mut status = 0;
        // SAFETY: `status` is valid for the call
        let pid = unsafe { libc::waitpid(-1, &mut status, 0) };
        if pid <= 0 {
            std::thread::sleep(Duration::from_millis(50)); // no processes
        } else if tx.send((pid, status)).is_err() {
            return;
        }
    });
    rx
}

/// Ends every other process of the container. Only process 1 can call this.
async fn stop_processes(gently: bool) -> Result<(), String> {
    if gently && signal_until_alone(libc::SIGTERM, TERM_GRACE).await {
        return Ok(());
    }
    if signal_until_alone(libc::SIGKILL, KILL_GRACE).await {
        return Ok(());
    }
    // The container has to end: this takes them all with it
    Err("some processes of the build did not stop".to_string())
}

async fn signal_until_alone(signal: i32, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    loop {
        // SAFETY: -1 is every process that this one can signal, except itself. `run` checks that
        // this is process 1 of a container.
        unsafe { libc::kill(-1, signal) };
        tokio::time::sleep(Duration::from_millis(50)).await;
        if is_alone() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
    }
}

fn is_alone() -> bool {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return false;
    };
    !entries
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| *pid != 1)
        .any(|pid| {
            std::fs::read_to_string(format!("/proc/{}/stat", pid)).is_ok_and(|stat| {
                let state = stat.rsplit_once(')').and_then(|(_, rest)| rest.trim().chars().next());
                !matches!(state, Some('Z' | 'X'))
            })
        })
}
