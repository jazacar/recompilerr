use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use tokio::sync::{broadcast, mpsc};
use tokio::time::Instant;

use crate::data::model::build_progress_update::BuildProgressUpdate;
use crate::data::model::game::Game;
use crate::data::model::job_log::JobLog;
use crate::data::model::sse_event::SseEvent;
use crate::data::repo::game_repository::GameRepository;
use crate::util::app_logger;

const WRITE_INTERVAL: Duration = Duration::from_secs(1);

/// Sends every progress update of a build over SSE, but groups them into about one database write
/// per second. Also warns once when the build prints nothing for `stall_warning`.
pub struct BuildProgressWriter {
    game_repo: Arc<dyn GameRepository>,
    sse_tx: broadcast::Sender<SseEvent>,
    game_id: String,
    pending: Option<BuildProgressUpdate>,
    /// Last game sent, used when the stored one cannot be read
    last_sent: Option<Game>,
    next_write: Instant,
    stall_warning: Option<Duration>,
    last_event: Instant,
    last_event_time: String,
    stalled: bool,
}

impl BuildProgressWriter {
    pub fn new(
        game_repo: Arc<dyn GameRepository>,
        sse_tx: broadcast::Sender<SseEvent>,
        game_id: String,
        stall_warning: Option<Duration>,
    ) -> Self {
        Self {
            game_repo,
            sse_tx,
            game_id,
            pending: None,
            last_sent: None,
            next_write: Instant::now(),
            stall_warning,
            last_event: Instant::now(),
            last_event_time: Utc::now().to_rfc3339(),
            stalled: false,
        }
    }

    /// Waits for the next event of the build and writes the pending updates when they are due.
    pub async fn next_event<T>(&mut self, events: &mut mpsc::Receiver<T>) -> Option<T> {
        loop {
            if self.pending.is_some() && Instant::now() >= self.next_write {
                self.write_pending().await;
            }
            let stall_at = self.stall_warning.map(|limit| self.last_event + limit);
            tokio::select! {
                event = events.recv() => {
                    self.last_event = Instant::now();
                    self.last_event_time = Utc::now().to_rfc3339();
                    return event;
                }
                _ = tokio::time::sleep_until(self.next_write), if self.pending.is_some() => {}
                _ = tokio::time::sleep_until(stall_at.unwrap_or(self.last_event)),
                    if stall_at.is_some() && !self.stalled =>
                {
                    self.report_stall().await;
                }
            }
        }
    }

    pub async fn record(&mut self, update: BuildProgressUpdate) {
        self.stalled = false;
        self.apply(update).await;
    }

    async fn report_stall(&mut self) {
        self.stalled = true;
        let Some(mut update) = self.current_progress().await else {
            return;
        };
        let minutes = self.last_event.elapsed().as_secs() / 60;
        let step = update.progress_label.as_deref().unwrap_or("unknown");
        update.new_logs.push(JobLog::now(
            "warn",
            format!(
                "[Scheduler] No build output for {} min. Current step: {}. Long compilations can be \
                 silent, so the build goes on; cancel it if it does not move.",
                minutes, step
            ),
        ));
        update.stalled_since = Some(self.last_event_time.clone());
        self.apply(update).await;
    }

    /// The last known progress, without log lines.
    async fn current_progress(&self) -> Option<BuildProgressUpdate> {
        if let Some(pending) = &self.pending {
            return Some(BuildProgressUpdate {
                new_logs: Vec::new(),
                ..pending.clone()
            });
        }
        let game = self.game_repo.find_by_id(&self.game_id).await.ok()??;
        Some(BuildProgressUpdate {
            progress: game.progress,
            progress_label: game.progress_label,
            phase_index: game.phase_index,
            indeterminate: game.build_activity.is_some_and(|a| a.indeterminate),
            last_activity_at: None,
            stalled_since: None,
            new_logs: Vec::new(),
        })
    }

    async fn apply(&mut self, mut update: BuildProgressUpdate) {
        update.last_activity_at = Some(self.last_event_time.clone());
        let latest = update.clone();
        if let Some(previous) = self.pending.take() {
            let new_logs = std::mem::replace(&mut update.new_logs, previous.new_logs);
            JobLog::append_capped(&mut update.new_logs, new_logs);
        }
        // Read the stored game every time: it may have been edited or deleted meanwhile, and an old
        // copy would show the previous title or bring a deleted game back to the clients
        let game = match self.game_repo.find_by_id(&self.game_id).await {
            Ok(Some(mut game)) => {
                game.apply_build_progress(&update);
                Some(game)
            }
            Ok(None) => None,
            Err(err) => {
                app_logger::warn(
                    "BuildProgressWriter::record",
                    &format!("could not read game={}, using the last copy: {}", self.game_id, err),
                );
                self.last_sent.take().map(|mut game| {
                    game.apply_build_progress(&latest);
                    game
                })
            }
        };
        if let Some(game) = &game {
            let _ = self.sse_tx.send(SseEvent::GameUpdated(Box::new(game.clone())));
        }
        self.last_sent = game;
        self.pending = Some(update);
    }

    /// Writes what is left. Returns the log lines that could not be stored, for the caller to save
    /// them with the result of the build.
    pub async fn finish(mut self) -> Vec<JobLog> {
        if self.stalled {
            if let Some(mut update) = self.current_progress().await {
                update.stalled_since = None;
                self.apply(update).await;
            }
        }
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
