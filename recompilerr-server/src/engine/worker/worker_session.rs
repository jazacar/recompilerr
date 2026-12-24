use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::BufReader;
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_util::sync::{CancellationToken, DropGuard};

use crate::engine::worker::message_io::{read_message, write_message};
use crate::engine::worker::server_message::ServerMessage;
use crate::engine::worker::worker_message::WorkerMessage;
use crate::engine::worker::worker_timings::WorkerTimings;
use crate::util::app_logger;

/// The connection with a worker, which lasts for one job. Dropping it closes the connection, and
/// that ends the worker with everything that it runs.
pub struct WorkerSession {
    outbox: mpsc::Sender<ServerMessage>,
    inbox: mpsc::Receiver<WorkerMessage>,
    closed: CancellationToken,
    _close_on_drop: DropGuard,
}

impl WorkerSession {
    pub fn start(stream: UnixStream, timings: &WorkerTimings) -> Self {
        let (reader, mut writer) = stream.into_split();
        let (outbox, mut to_send) = mpsc::channel::<ServerMessage>(16);
        let (received, inbox) = mpsc::channel(256);
        let closed = CancellationToken::new();
        let last_message = Arc::new(Mutex::new(Instant::now()));

        let (heard, end) = (Arc::clone(&last_message), closed.clone());
        let waiting = received.clone();
        tokio::spawn(async move {
            let mut reader = BufReader::new(reader);
            let read_all = async {
                while let Some(message) = read_message(&mut reader).await {
                    *heard.lock().unwrap() = Instant::now();
                    match message {
                        Ok(WorkerMessage::Pong) => {}
                        Ok(message) => {
                            if received.send(message).await.is_err() {
                                return;
                            }
                        }
                        Err(err) => {
                            app_logger::warn("WorkerSession::start", &err);
                            return;
                        }
                    }
                }
            };
            tokio::select! {
                _ = read_all => {}
                _ = end.cancelled() => {}
            }
            end.cancel();
        });

        let (ping, silence, end) = (timings.ping, timings.silence, closed.clone());
        tokio::spawn(async move {
            let work = async {
                loop {
                    let message = tokio::select! {
                        message = to_send.recv() => match message {
                            Some(message) => message,
                            None => return,
                        },
                        _ = tokio::time::sleep(ping) => ServerMessage::Ping,
                    };
                    // A full inbox means that this server is the slow one
                    let is_reading = waiting.capacity() > 0;
                    if is_reading && last_message.lock().unwrap().elapsed() > silence {
                        app_logger::warn("WorkerSession::start", "the build worker does not answer");
                        return;
                    }
                    if write_message(&mut writer, &message).await.is_err() {
                        return;
                    }
                }
            };
            tokio::select! {
                _ = work => {}
                _ = end.cancelled() => {}
            }
            end.cancel();
        });
        Self { outbox, inbox, closed: closed.clone(), _close_on_drop: closed.drop_guard() }
    }

    /// Fires when the connection ends.
    pub fn closed(&self) -> CancellationToken {
        self.closed.clone()
    }

    /// Never waits for a worker that does not read.
    pub fn send(&self, message: ServerMessage) -> Result<(), String> {
        self.outbox
            .try_send(message)
            .map_err(|_| "the build worker is not connected".to_string())
    }

    /// Returns `None` when the connection has ended and every message was read. Cancel safe.
    pub async fn recv(&mut self) -> Option<WorkerMessage> {
        tokio::select! {
            biased;
            message = self.inbox.recv() => message,
            _ = self.closed.cancelled() => self.inbox.try_recv().ok(),
        }
    }

    pub async fn recv_within(&mut self, limit: Duration) -> Option<WorkerMessage> {
        tokio::time::timeout(limit, self.recv()).await.ok().flatten()
    }
}
