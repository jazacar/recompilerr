#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use recompilerr_server::engine::worker::message_io::{read_message, write_message};
use recompilerr_server::engine::worker::server_message::ServerMessage;
use recompilerr_server::engine::worker::worker_build::WorkerBuild;
use recompilerr_server::engine::worker::worker_layout::WorkerLayout;
use recompilerr_server::engine::worker::worker_message::{WorkerMessage, PROTOCOL_VERSION};
use tokio::io::BufReader;
use tokio::net::UnixStream;

/// What the worker does with a build
#[derive(Debug, Clone, Default)]
pub enum FakeBuild {
    /// Sends these messages, writes a valid file and ends
    #[default]
    Succeeds,
    Sends(Vec<WorkerMessage>),
    /// Closes the connection, as a dead worker
    Dies,
    /// Only ends when it is asked to stop
    Hangs,
    IgnoresStop,
}

/// Plays the part of the worker container, in this process.
#[derive(Clone)]
pub struct FakeWorker {
    pub layout: WorkerLayout,
    pub ignores_permissions: bool,
    /// For the next builds. Then they succeed.
    pub builds: Arc<Mutex<Vec<FakeBuild>>>,
    /// How many of the next cleanups fail
    pub failing_cleans: Arc<Mutex<usize>>,
    /// Everything that the server asked for, in order
    pub received: Arc<Mutex<Vec<String>>>,
    pub last_build: Arc<Mutex<Option<WorkerBuild>>>,
    /// Folders of games that were open during each build
    pub open_games: Arc<Mutex<Vec<Vec<String>>>>,
}

impl FakeWorker {
    pub fn new(layout: WorkerLayout) -> Self {
        Self {
            layout,
            ignores_permissions: false,
            builds: Arc::default(),
            failing_cleans: Arc::default(),
            received: Arc::default(),
            last_build: Arc::default(),
            open_games: Arc::default(),
        }
    }

    pub fn start(&self) -> tokio::task::JoinHandle<()> {
        let worker = self.clone();
        tokio::spawn(async move {
            loop {
                worker.run_once().await;
            }
        })
    }

    /// From the start of the container until it ends.
    async fn run_once(&self) {
        let (stream, _lock) = loop {
            tokio::time::sleep(Duration::from_millis(5)).await;
            // As its user can open everything here, it looks at the permissions instead
            if !is_open(&self.layout.control_dir()) {
                continue;
            }
            let Ok(lock) = std::fs::File::open(self.layout.lock_path()) else { continue };
            if lock.try_lock().is_err() {
                continue;
            }
            if let Ok(stream) = UnixStream::connect(self.layout.socket_path()).await {
                break (stream, lock);
            }
        };
        let (reader, mut writer) = stream.into_split();
        let mut reader = BufReader::new(reader);
        let hello = WorkerMessage::Hello {
            protocol: PROTOCOL_VERSION,
            ignores_permissions: self.ignores_permissions,
        };
        let _ = write_message(&mut writer, &hello).await;
        while let Some(Ok(message)) = read_message::<_, ServerMessage>(&mut reader).await {
            let answers = match message {
                ServerMessage::Ping => vec![WorkerMessage::Pong],
                ServerMessage::Stop => {
                    self.received.lock().unwrap().push("stop".to_string());
                    vec![]
                }
                ServerMessage::Clean { game_id } => {
                    self.received.lock().unwrap().push(format!("clean {}", game_id));
                    let fails = {
                        let mut left = self.failing_cleans.lock().unwrap();
                        let fails = *left > 0;
                        *left = left.saturating_sub(1);
                        fails
                    };
                    let error = fails.then(|| "a folder cannot be deleted".to_string());
                    let _ = write_message(&mut writer, &WorkerMessage::Cleaned { error }).await;
                    return;
                }
                ServerMessage::Build(build) => {
                    self.received.lock().unwrap().push(format!("build {}", build.game_id));
                    self.open_games.lock().unwrap().push(self.games_now_open());
                    *self.last_build.lock().unwrap() = Some((*build).clone());
                    let next = {
                        let mut builds = self.builds.lock().unwrap();
                        if builds.is_empty() { FakeBuild::Succeeds } else { builds.remove(0) }
                    };
                    match next {
                        FakeBuild::Succeeds => {
                            self.write_output(&build);
                            vec![WorkerMessage::Ended { error: None }]
                        }
                        FakeBuild::Sends(messages) => {
                            self.write_output(&build);
                            messages
                        }
                        FakeBuild::Dies => return,
                        FakeBuild::Hangs => {
                            let _ = read_message::<_, ServerMessage>(&mut reader).await;
                            self.received.lock().unwrap().push("stop".to_string());
                            vec![WorkerMessage::Ended { error: Some("build stopped".to_string()) }]
                        }
                        FakeBuild::IgnoresStop => vec![],
                    }
                }
            };
            for answer in answers {
                if write_message(&mut writer, &answer).await.is_err() {
                    return;
                }
            }
        }
    }

    fn games_now_open(&self) -> Vec<String> {
        let games = self.layout.game_root("");
        let mut open: Vec<String> = std::fs::read_dir(games)
            .unwrap()
            .flatten()
            .filter(|entry| is_open(&entry.path()))
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .collect();
        open.sort();
        open
    }

    pub fn staged_dir(&self, build: &WorkerBuild) -> PathBuf {
        let job_dir = self.layout.game_root(&build.game_id).join(&build.game_id);
        job_dir.join(format!("staged-{}", build.target_os.as_str()))
    }

    fn write_output(&self, build: &WorkerBuild) {
        let dir = self.staged_dir(build);
        std::fs::create_dir_all(&dir).unwrap();
        let mut elf = vec![0u8; 4096];
        elf[..5].copy_from_slice(b"\x7fELF\x02");
        elf[18] = 0x3e;
        std::fs::write(dir.join("game"), elf).unwrap();
    }
}

fn is_open(dir: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(dir).is_ok_and(|meta| meta.permissions().mode() & 0o070 != 0)
}
