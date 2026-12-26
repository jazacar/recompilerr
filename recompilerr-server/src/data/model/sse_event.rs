use serde::{Deserialize, Serialize};

use super::build_metrics::BuildMetrics;
use super::game::Game;
use super::server_status::ServerStatus;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum SseEvent {
    GameUpdated(Box<Game>),
    GameDeleted(Box<Game>),
    ServerStatus(Box<ServerStatus>),
    BuildMetrics(BuildMetrics),
}
