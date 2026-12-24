use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{broadcast, mpsc};
use tokio::time::Instant;

use crate::data::model::build_progress_update::BuildProgressUpdate;
use crate::data::model::job_log::JobLog;
use crate::data::model::sse_event::SseEvent;
use crate::data::repo::game_repository::GameRepository;
use crate::util::app_logger;

const WRITE_INTERVAL: Duration = Duration::from_secs(1);

/// Sends every progress update of a build over SSE, but groups them into about one database write
/// per second.
pub struct BuildProgressWriter {
    game_repo: Arc<dyn GameRepository>,
    sse_tx: broadcast::Sender<SseEvent>,
    game_id: String,
    pending: Option<BuildProgressUpdate>,
    next_write: Instant,
}

impl BuildProgressWriter {
    pub fn new(
        game_repo: Arc<dyn GameRepository>,
        sse_tx: broadcast::Sender<SseEvent>,
        game_id: String,
    ) -> Self {
        Self {
            game_repo,
            sse_tx,
            game_id,
            pending: None,
            next_write: Instant::now(),
        }
    }

    /// Waits for the next event of the build and writes the pending updates when they are due.
    pub async fn next_event<T>(&mut self, events: &mut mpsc::Receiver<T>) -> Option<T> {
        loop {
            if self.pending.is_some() && Instant::now() >= self.next_write {
                self.write_pending().await;
            }
            tokio::select! {
                event = events.recv() => return event,
                _ = tokio::time::sleep_until(self.next_write), if self.pending.is_some() => {}
            }
        }
    }

    pub async fn record(&mut self, mut update: BuildProgressUpdate) {
        if let Some(previous) = self.pending.take() {
            let new_logs = std::mem::replace(&mut update.new_logs, previous.new_logs);
            JobLog::append_capped(&mut update.new_logs, new_logs);
        }
        // Read the stored game every time: it may have been edited or deleted meanwhile
        if let Ok(Some(mut game)) = self.game_repo.find_by_id(&self.game_id).await {
            game.apply_build_progress(&update);
            let _ = self.sse_tx.send(SseEvent::GameUpdated(Box::new(game)));
        }
        self.pending = Some(update);
    }

    /// Writes what is left. Returns the log lines that could not be stored, for the caller to save
    /// them with the result of the build.
    pub async fn finish(mut self) -> Vec<JobLog> {
        self.write_pending().await;
        self.pending.map(|p| p.new_logs).unwrap_or_default()
    }

    async fn write_pending(&mut self) {
        let Some(update) = &self.pending else {
            return;
        };
        match self.game_repo.append_build_progress(&self.game_id, update).await {
            Ok(_) => self.pending = None,
            Err(err) => app_logger::warn(
                "BuildProgressWriter::write_pending",
                &format!("could not save progress of game={}, will retry: {}", self.game_id, err),
            ),
        }
        self.next_write = Instant::now() + WRITE_INTERVAL;
    }
}
