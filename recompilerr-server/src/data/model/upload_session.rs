use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::{watch, Mutex};
use utoipa::ToSchema;

use super::cloud_provider_id::CloudProviderId;
use super::coded_error::CodedError;
use super::console_choice::ConsoleChoice;
use super::error_code::ErrorCode;
use super::error_param::ErrorParam;
use super::game::Game;
use crate::engine::cloud::cloud_path::format_cloud_uri;
use crate::engine::space::upload_space::UploadSpace;
use crate::engine::storage::storage_scope::StorageScope;

/// An upload without new data for this long does not block a change of storage mode: its client may
/// be gone, and nothing else removes it.
pub const UPLOAD_IDLE_LIMIT: Duration = Duration::from_secs(10 * 60);

/// Abandoned `Idle` sessions and orphaned temp files older than this are swept from memory and disk.
/// Kept strictly longer than `UPLOAD_IDLE_LIMIT` so idle uploads can still resume after a mode switch.
pub const UPLOAD_ABANDONED_TTL: Duration = Duration::from_secs(2 * 60 * 60);

/// The same for a complete file that only waits for its console, because uploading it again is slow.
pub const UPLOAD_AWAITS_CONSOLE_TTL: Duration = Duration::from_secs(24 * 60 * 60);

/// Completed upload results stay cached for idempotent `/complete` retries for this duration.
pub const UPLOAD_COMPLETED_CACHE_TTL: Duration = UPLOAD_IDLE_LIMIT;

/// Incremental SHA-256 accumulator updated as sequential chunks arrive on an upload session.
#[derive(Debug, Clone)]
pub struct IncrementalSha256 {
    hasher: Option<Sha256>,
    hashed_bytes: u64,
}

impl Default for IncrementalSha256 {
    fn default() -> Self {
        Self::new()
    }
}

impl IncrementalSha256 {
    pub fn new() -> Self {
        Self {
            hasher: Some(Sha256::new()),
            hashed_bytes: 0,
        }
    }

    pub fn hashed_bytes(&self) -> u64 {
        self.hashed_bytes
    }

    /// Advances the digest when `data` appends cleanly at `hashed_bytes`. Any rewind
    /// (`offset < hashed_bytes`) or gap (`offset > hashed_bytes`) invalidates the digest so a
    /// stale checksum is never emitted. Returns `true` while the digest remains valid.
    pub fn update_at(&mut self, offset: u64, data: &[u8]) -> bool {
        let Some(hasher) = self.hasher.as_mut() else {
            return false;
        };
        if offset != self.hashed_bytes {
            self.hasher = None;
            return false;
        }
        let Some(next_bytes) = self.hashed_bytes.checked_add(data.len() as u64) else {
            self.hasher = None;
            return false;
        };
        hasher.update(data);
        self.hashed_bytes = next_bytes;
        true
    }

    /// Returns the lowercase hex SHA-256 digest when the accumulator remained contiguous and covers
    /// exactly `expected_bytes`. Clones the inner state so retries after a recoverable failure keep
    /// the digest available.
    pub fn finalize_if_complete(&self, expected_bytes: u64) -> Option<String> {
        let hasher = self.hasher.as_ref()?;
        if self.hashed_bytes != expected_bytes {
            return None;
        }
        Some(hex::encode(hasher.clone().finalize()))
    }
}

/// Cloneable, serializable snapshot of an upload finalization error so every concurrent `/complete`
/// caller receives the exact same `ApiError` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UploadFinalizationError {
    pub code: ErrorCode,
    pub message: String,
    pub params: BTreeMap<String, ErrorParam>,
}

impl UploadFinalizationError {
    pub fn to_coded_error(&self) -> CodedError {
        CodedError {
            code: self.code,
            message: self.message.clone(),
            params: self.params.clone(),
        }
    }
}

impl From<CodedError> for UploadFinalizationError {
    fn from(err: CodedError) -> Self {
        Self {
            code: err.code,
            message: err.message,
            params: err.params,
        }
    }
}

/// Lifecycle state of an upload session's finalization (`POST /api/v1/uploads/{id}/complete`).
#[derive(Debug, Clone, Default)]
pub enum UploadFinalizationState {
    #[default]
    Idle,
    Completing(watch::Receiver<Option<Result<Game, UploadFinalizationError>>>),
    Completed {
        game: Box<Game>,
        completed_at: Instant,
    },
}

/// Recorded when `game_repo.create` failed and follow-up lookups could not determine whether the
/// row was persisted. A `/complete` retry, a cancellation or the periodic cleanup reconciles it.
#[derive(Debug, Clone)]
pub enum PendingUploadCommit {
    Local {
        game_id: String,
        final_rom_path: PathBuf,
        moved_by_rename: bool,
    },
    Cloud {
        game_id: String,
        provider_id: CloudProviderId,
        file_id: String,
    },
}

impl PendingUploadCommit {
    pub fn game_id(&self) -> &str {
        match self {
            Self::Local { game_id, .. } | Self::Cloud { game_id, .. } => game_id,
        }
    }

    /// Whether `game` uses the ROM of this commit, so that it must never be deleted.
    pub fn is_rom_of(&self, game: &Game) -> bool {
        let Some(rom_path) = game.rom_path.as_deref() else {
            return false;
        };
        match self {
            Self::Local { final_rom_path, .. } => final_rom_path.to_string_lossy() == rom_path,
            Self::Cloud {
                provider_id,
                file_id,
                ..
            } => format_cloud_uri(*provider_id, file_id) == rom_path,
        }
    }
}

/// Serializes concurrent chunk writes (type alias avoids a `utoipa` derive limitation on `()`).
pub type SessionChunkLock = Arc<Mutex<()>>;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UploadSession {
    pub id: String,
    pub file_name: String,
    pub game_name: Option<String>,
    /// `auto`, or the ID of a console
    #[schema(value_type = String, example = "auto")]
    pub console_id: ConsoleChoice,
    /// The file is complete, and it only waits for its console: `/complete` needs a `console_id`
    #[serde(default)]
    pub awaits_console: bool,
    pub uploaded_bytes: u64,
    pub total_bytes: u64,
    pub chunk_size: u64,
    pub auto_recompile: bool,
    #[serde(skip_serializing, default)]
    #[schema(ignore)]
    pub temp_path: String,
    pub created_at: String,
    /// Where the ROM will be stored: the active scope when the upload was accepted.
    #[serde(skip)]
    pub storage_scope: StorageScope,
    /// When the last data arrived.
    #[serde(skip, default = "Instant::now")]
    pub last_activity: Instant,
    /// Serializes concurrent chunk writes (and coordinates finalization/cancel) for this session.
    #[serde(skip)]
    #[schema(ignore)]
    pub chunk_lock: SessionChunkLock,
    /// Running SHA-256 computed incrementally during sequential `PATCH` uploads.
    #[serde(skip)]
    #[schema(ignore)]
    pub incremental_sha256: Option<IncrementalSha256>,
    /// Tracks in-flight or recently completed finalization for cancellation-safe idempotent retries.
    #[serde(skip)]
    #[schema(ignore)]
    pub finalization: UploadFinalizationState,
    /// Tracks an ambiguous DB commit so `/complete` can reconcile on retry without losing the ROM.
    #[serde(skip)]
    #[schema(ignore)]
    pub pending_commit: Option<PendingUploadCommit>,
    /// Disk space of the file, until it is in its final place or deleted.
    #[serde(skip)]
    #[schema(ignore)]
    pub space: Option<Arc<UploadSpace>>,
}

impl UploadSession {
    pub fn is_in_progress(&self, now: Instant) -> bool {
        if self.pending_commit.is_some() {
            return true;
        }
        match &self.finalization {
            UploadFinalizationState::Completing(_) => true,
            UploadFinalizationState::Completed { .. } => false,
            UploadFinalizationState::Idle => {
                now.saturating_duration_since(self.last_activity) < UPLOAD_IDLE_LIMIT
            }
        }
    }
}
