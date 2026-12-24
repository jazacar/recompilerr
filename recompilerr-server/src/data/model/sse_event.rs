use serde::{Deserialize, Serialize};

use super::game::Game;
use super::server_status::ServerStatus;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum SseEvent {
    GameUpdated(Box<Game>),
    GameDeleted { id: String },
    ServerStatus(Box<ServerStatus>),
}

impl SseEvent {
    pub fn event_name(&self) -> &'static str {
        match self {
            SseEvent::GameUpdated(_) => "game_updated",
            SseEvent::GameDeleted { .. } => "game_deleted",
            SseEvent::ServerStatus(_) => "server_status",
        }
    }
}
