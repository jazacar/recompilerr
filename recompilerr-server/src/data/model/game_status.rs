use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum GameStatus {
    Uncompiled,
    Searching,
    Preparing,
    Queued,
    Recompiling,
    Ready,
    UpdateAvailable,
    NoProjectFound,
    Failed,
}

impl GameStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            GameStatus::Uncompiled => "uncompiled",
            GameStatus::Searching => "searching",
            GameStatus::Preparing => "preparing",
            GameStatus::Queued => "queued",
            GameStatus::Recompiling => "recompiling",
            GameStatus::Ready => "ready",
            GameStatus::UpdateAvailable => "update_available",
            GameStatus::NoProjectFound => "no_project_found",
            GameStatus::Failed => "failed",
        }
    }

    pub fn from_storage_value(raw: &str) -> Self {
        match raw.trim().to_lowercase().as_str() {
            "uncompiled" => GameStatus::Uncompiled,
            "searching" => GameStatus::Searching,
            "preparing" => GameStatus::Preparing,
            "queued" => GameStatus::Queued,
            "recompiling" => GameStatus::Recompiling,
            "ready" => GameStatus::Ready,
            "update_available" => GameStatus::UpdateAvailable,
            "no_project_found" => GameStatus::NoProjectFound,
            "failed" => GameStatus::Failed,
            _ => GameStatus::Uncompiled,
        }
    }

    pub fn from_filter_value(raw: &str) -> Option<Self> {
        match raw.trim().to_lowercase().as_str() {
            "uncompiled" => Some(GameStatus::Uncompiled),
            "searching" => Some(GameStatus::Searching),
            "preparing" => Some(GameStatus::Preparing),
            "queued" => Some(GameStatus::Queued),
            "recompiling" => Some(GameStatus::Recompiling),
            "ready" => Some(GameStatus::Ready),
            "update_available" => Some(GameStatus::UpdateAvailable),
            "no_project_found" => Some(GameStatus::NoProjectFound),
            "failed" => Some(GameStatus::Failed),
            _ => None,
        }
    }

    pub fn is_working(&self) -> bool {
        matches!(
            self,
            GameStatus::Searching
                | GameStatus::Preparing
                | GameStatus::Queued
                | GameStatus::Recompiling
        )
    }

    pub fn sort_rank(&self) -> u8 {
        match self {
            GameStatus::Recompiling => 0,
            GameStatus::Preparing => 1,
            GameStatus::Searching => 2,
            GameStatus::Queued => 3,
            GameStatus::UpdateAvailable => 4,
            GameStatus::Ready => 5,
            GameStatus::Failed => 6,
            GameStatus::Uncompiled => 7,
            GameStatus::NoProjectFound => 8,
        }
    }
}
