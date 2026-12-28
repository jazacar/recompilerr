use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::io::{ErrorKind, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use axum::body::Bytes;
use axum::extract::{Path as AxumPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use tokio::sync::{watch, Mutex, OwnedMutexGuard, RwLock};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::api::auth_middleware::AdminUser;
use crate::api::error::ApiError;
use crate::api::handlers::cloud_handler::cloud_provider_unavailable;
use crate::api::handlers::new_game::{self, NewGameResponse};
use crate::data::model::cloud_config::CloudConfig;
use crate::data::model::cloud_provider_id::CloudProviderId;
use crate::data::model::coded_error::CodedError;
use crate::data::model::console_choice::ConsoleChoice;
use crate::data::model::console_id::ConsoleId;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::game::Game;
use crate::data::model::job_log::JobLog;
use crate::data::model::trash_use::TrashUse;
use crate::data::model::upload_session::{
    IncrementalSha256, PendingUploadCommit, UploadFinalizationError, UploadFinalizationState,
    UploadSession, UPLOAD_ABANDONED_TTL, UPLOAD_AWAITS_CONSOLE_TTL,
    UPLOAD_COMPLETED_CACHE_TTL, UPLOAD_IDLE_LIMIT,
};
use crate::data::repo::game_repository::GameRepository;
use crate::data::repo::repo_error::RepoError;
use crate::di::app_state::AppState;
use crate::engine::cloud::cloud_path::format_cloud_uri;
use crate::engine::console::rom_intake::RomIntake;
use crate::engine::space::space_holder::SpaceHolder;
use crate::engine::space::upload_space::{UploadSpace, UploadTarget};
use crate::engine::storage::cloud_folder::CloudFolder;
use crate::engine::storage::storage_gate::StorageWork;
use crate::engine::storage::storage_scope::StorageScope;
use crate::engine::storage::webdav_roms::WebdavRoms;
use crate::util::app_logger;
use crate::util::zip_crypto::{encrypt_zip_aes256_streaming, inspect_zip_archive};

pub const DEFAULT_CHUNK_SIZE: u64 = 16 * 1024 * 1024;
pub const MAX_CHUNK_SIZE: usize = 64 * 1024 * 1024;

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateUploadRequest {
    pub file_name: String,
    pub total_bytes: u64,
    /// The ID of a console, or `auto` to deduce it from the names in the archive
    #[schema(value_type = String, example = "auto")]
    pub console_id: ConsoleChoice,
    pub game_name: Option<String>,
    pub auto_recompile: bool,
}

#[derive(Debug, Deserialize, Default, ToSchema)]
pub struct CompleteUploadRequest {
    /// Replaces the console of the upload, for example after `console_undetermined`
    pub console_id: Option<ConsoleId>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CancelUploadResponse {
    pub canceled: bool,
}

const LOOKUP_RETRY_DELAYS_MS: [u64; 3] = [25, 50, 100];

#[derive(Debug, Clone)]
struct FinalizationSnapshot {
    id: String,
    file_name: String,
    game_name: Option<String>,
    console_id: ConsoleChoice,
    uploaded_bytes: u64,
    auto_recompile: bool,
    temp_path: PathBuf,
    storage_scope: StorageScope,
    rom_sha256: Option<String>,
    pending_commit: Option<PendingUploadCommit>,
    space: Option<Arc<UploadSpace>>,
}

struct FinalizeFailure {
    error: ApiError,
    pending_commit: Option<Box<PendingUploadCommit>>,
}

impl From<ApiError> for FinalizeFailure {
    fn from(error: ApiError) -> Self {
        Self {
            error,
            pending_commit: None,
        }
    }
}

impl From<RepoError> for FinalizeFailure {
    fn from(error: RepoError) -> Self {
        Self::from(ApiError::from(error))
    }
}

impl From<CodedError> for FinalizeFailure {
    fn from(error: CodedError) -> Self {
        Self::from(ApiError::from(error))
    }
}

enum LocalMoveOutcome {
    MovedByRename,
    CopiedFromTemp,
}

/// A stored file, by its provider and its ID there
type CloudRollbackTarget = (CloudProviderId, String);

/// Removes a temporary staging file unless explicitly kept, holding `StorageWork` until cleanup
/// completes so a storage mode switch cannot observe half-cleaned files.
pub(super) struct UploadRemoveOnDrop {
    pub(super) path: Option<PathBuf>,
    // Field drop order runs after `Drop::drop`, so `work` outlives file removal.
    _work: StorageWork,
}

impl UploadRemoveOnDrop {
    pub(super) fn new(path: PathBuf, work: StorageWork) -> Self {
        Self {
            path: Some(path),
            _work: work,
        }
    }

    fn keep(&mut self) {
        self.path = None;
    }

    /// Deletes the file now, without blocking the runtime.
    pub(super) async fn remove(self) {
        let _ = tokio::task::spawn_blocking(move || drop(self)).await;
    }
}

impl Drop for UploadRemoveOnDrop {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            if let Err(err) = std::fs::remove_file(&path) {
                if err.kind() != ErrorKind::NotFound {
                    app_logger::warn(
                        "upload_handler::UploadRemoveOnDrop",
                        &format!("failed to remove temporary file {:?}: {}", path, err),
                    );
                }
            }
        }
    }
}

/// Guarantees that a session never stays stuck in `Completing` if the detached task unwinds: it ends
/// as `Completed` if its game was already committed, and otherwise goes back to `Idle`.
struct FinalizationResetGuard {
    sessions: Arc<RwLock<HashMap<String, UploadSession>>>,
    id: String,
    tx: watch::Sender<Option<Result<Game, UploadFinalizationError>>>,
    committed: Option<Game>,
    finished: bool,
}

impl FinalizationResetGuard {
    fn new(
        state: &AppState,
        id: &str,
        tx: watch::Sender<Option<Result<Game, UploadFinalizationError>>>,
    ) -> Self {
        Self {
            sessions: Arc::clone(&state.upload_sessions),
            id: id.to_string(),
            tx,
            committed: None,
            finished: false,
        }
    }

    /// Stores the result in the session, and then gives it to every waiting `/complete`.
    async fn finish(mut self, outcome: Result<Game, UploadFinalizationError>) {
        settle_finalization(&mut *self.sessions.write().await, &self.id, &outcome);
        self.finished = true;
        let _ = self.tx.send(Some(outcome));
    }
}

impl Drop for FinalizationResetGuard {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        let outcome = self.committed.take().ok_or_else(|| {
            UploadFinalizationError::from(CodedError::internal(
                "upload finalization task terminated unexpectedly",
            ))
        });
        if let Ok(mut guard) = self.sessions.try_write() {
            settle_finalization(&mut guard, &self.id, &outcome);
            drop(guard);
            let _ = self.tx.send(Some(outcome));
        } else {
            let sessions = Arc::clone(&self.sessions);
            let id = self.id.clone();
            let tx = self.tx.clone();
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    settle_finalization(&mut *sessions.write().await, &id, &outcome);
                    let _ = tx.send(Some(outcome));
                });
            } else {
                let _ = self.tx.send(Some(outcome));
            }
        }
    }
}

fn settle_finalization(
    sessions: &mut HashMap<String, UploadSession>,
    id: &str,
    outcome: &Result<Game, UploadFinalizationError>,
) {
    let Some(session) = sessions.get_mut(id) else {
        return;
    };
    if !matches!(session.finalization, UploadFinalizationState::Completing(_)) {
        return;
    }
    match outcome {
        Ok(game) => {
            session.pending_commit = None;
            session.space = None;
            session.finalization = UploadFinalizationState::Completed {
                game: Box::new(game.clone()),
                completed_at: Instant::now(),
            };
        }
        Err(_) => {
            session.finalization = UploadFinalizationState::Idle;
            session.last_activity = Instant::now();
        }
    }
}

/// Formats the local-storage ingest log entry, omitting the SHA-256 snippet when incremental
/// hashing was invalidated (for example after a rewound chunk write).
pub fn format_local_ingest_log(
    file_name: &str,
    uploaded_bytes: u64,
    sha256_hex: Option<&str>,
) -> String {
    match sha256_hex {
        Some(digest) => format!(
            "[Ingest] Stored {} ({} bytes, SHA-256 {}...).",
            file_name,
            uploaded_bytes,
            &digest[..12.min(digest.len())]
        ),
        None => format!("[Ingest] Stored {} ({} bytes).", file_name, uploaded_bytes),
    }
}

/// Returns whether a filename inside `uploads_dir` is a server-owned temporary upload artifact.
pub fn is_orphan_upload_file_name(name: &str) -> bool {
    (name.starts_with("up-") && name.ends_with(".part"))
        || (name.starts_with("cloud_upload_enc_") && name.ends_with(".zip"))
}

#[utoipa::path(
    post,
    path = "/api/v1/uploads",
    tag = "Uploads",
    request_body = CreateUploadRequest,
    responses(
        (status = 201, description = "Upload session created, with its disk space reserved", body = UploadSession),
        (status = 409, description = "The storage mode has just changed: try again"),
        (status = 400, description = "Invalid value, or the WebDAV server does not accept a file of this size (`cloud_file_too_large`)"),
        (status = 507, description = "Not enough disk space: `disk_space_insufficient` if the file cannot fit, or `disk_space_reserved` if running work or a build that waits needs that space")
    )
)]
pub async fn create_upload(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Json(req): Json<CreateUploadRequest>,
) -> Result<(StatusCode, Json<UploadSession>), ApiError> {
    if let ConsoleChoice::Console(id) = req.console_id {
        state.console_registry.enabled(id)?;
    }

    let file_name = req.file_name.trim().to_string();
    if file_name.is_empty() || !file_name.to_ascii_lowercase().ends_with(".zip") {
        return Err(ApiError::new(
            ErrorCode::FileNotZip,
            "uploaded game dump must be a .zip archive",
        ));
    }

    // Before the storage gate, because a WebDAV server, or deleting caches to make room, can take a while
    let cloud = state.settings_repo.get_settings().await?.cloud;
    let storage_scope = StorageScope::active(&cloud);
    if storage_scope.webdav_storage().is_some() {
        let roms = WebdavRoms::new(&state.cloud_registry, &state.cloud_deletions, &cloud)?;
        roms.storage().check_upload_size(req.total_bytes).await?;
    }
    let target = if storage_scope != StorageScope::Local {
        UploadTarget::in_cloud(&cloud)
    } else {
        local_target(&state, req.console_id).await
    };
    let holder = SpaceHolder::Upload { file_name: file_name.clone() };
    let space = UploadSpace::reserve(&state.space, holder, target, req.total_bytes)
        .await
        .map_err(|refusal| refusal.file_error())?;

    // Lock order: storage_gate first, then upload_sessions.
    let _entry = state.storage_gate.enter().await;
    if state.active_games.scope().await? != storage_scope {
        return Err(ApiError::new(
            ErrorCode::UploadStorageChanged,
            "The storage mode has just changed. Upload the file again.",
        ));
    }

    let id = format!("up-{}", Uuid::new_v4().simple());
    let uploads_dir = state.config.uploads_dir();
    std::fs::create_dir_all(&uploads_dir)
        .map_err(|e| ApiError::internal(format!("failed to create uploads dir: {}", e)))?;

    let temp_path = uploads_dir.join(format!("{}.part", id));
    tokio::fs::File::create(&temp_path)
        .await
        .map_err(|e| ApiError::internal(format!("failed to create temp upload file: {}", e)))?;

    let session = UploadSession {
        id: id.clone(),
        file_name,
        game_name: req
            .game_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from),
        console_id: req.console_id,
        awaits_console: false,
        uploaded_bytes: 0,
        total_bytes: req.total_bytes,
        chunk_size: DEFAULT_CHUNK_SIZE,
        auto_recompile: req.auto_recompile,
        temp_path: temp_path.to_string_lossy().to_string(),
        created_at: Utc::now().to_rfc3339(),
        storage_scope,
        last_activity: Instant::now(),
        chunk_lock: Arc::new(Mutex::new(())),
        incremental_sha256: Some(IncrementalSha256::new()),
        finalization: UploadFinalizationState::Idle,
        pending_commit: None,
        space: Some(Arc::new(space)),
    };

    state
        .upload_sessions
        .write()
        .await
        .insert(id.clone(), session.clone());

    app_logger::info(
        "upload_handler::create_upload",
        &format!(
            "started upload id={} file={} total_bytes={}",
            session.id, session.file_name, session.total_bytes
        ),
    );

    Ok((StatusCode::CREATED, Json(session)))
}

/// How the file of an upload gets to the ROM folder of its console, or of any of them.
async fn local_target(state: &AppState, choice: ConsoleChoice) -> UploadTarget {
    let consoles = match choice {
        ConsoleChoice::Console(id) => vec![id],
        ConsoleChoice::Auto => state.console_registry.enabled_ids(),
    };
    for id in consoles {
        if !state.space.can_move_to(state.config.roms_dir.join(id.as_str())).await {
            return UploadTarget::CopiedRom;
        }
    }
    UploadTarget::MovedRom
}

#[utoipa::path(
    get,
    path = "/api/v1/uploads",
    tag = "Uploads",
    responses((status = 200, description = "Uploads that did not end, the oldest first. One with `awaits_console` is complete, and is kept for 24 hours until `/complete` gets its console or it is canceled", body = Vec<UploadSession>))
)]
pub async fn list_uploads(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
) -> Json<Vec<UploadSession>> {
    let is_open = |session: &&UploadSession| {
        !matches!(session.finalization, UploadFinalizationState::Completed { .. })
    };
    let mut uploads: Vec<_> =
        state.upload_sessions.read().await.values().filter(is_open).cloned().collect();
    uploads.sort_by(|a, b| a.created_at.cmp(&b.created_at));
    Json(uploads)
}

#[utoipa::path(
    patch,
    path = "/api/v1/uploads/{id}",
    tag = "Uploads",
    params(("id" = String, Path, description = "Upload session ID")),
    request_body(content = Vec<u8>, content_type = "application/octet-stream", description = "Raw binary chunk"),
    responses(
        (status = 200, description = "Updated upload progress", body = UploadSession),
        (status = 409, description = "The upload is already finalizing or completed"),
        (status = 507, description = "Not enough disk space, only for an upload that is bigger than announced or that was idle for more than 10 minutes. The upload goes on if the chunk is sent again when there is space")
    )
)]
pub async fn upload_chunk(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    AxumPath(id): AxumPath<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<UploadSession>, ApiError> {
    if body.len() > MAX_CHUNK_SIZE {
        return Err(ApiError::new(
            ErrorCode::ChunkTooLarge,
            format!("chunk exceeds maximum allowed size of {} bytes", MAX_CHUNK_SIZE),
        )
        .with("max_mib", MAX_CHUNK_SIZE / (1024 * 1024)));
    }

    let explicit_offset: Option<u64> = match headers.get("x-chunk-offset") {
        Some(val) => Some(
            val.to_str()
                .map_err(|_| ApiError::invalid_request("invalid X-Chunk-Offset header"))?
                .trim()
                .parse::<u64>()
                .map_err(|_| {
                    ApiError::invalid_request("X-Chunk-Offset must be a non-negative integer")
                })?,
        ),
        None => None,
    };

    // Phase A: read chunk_lock without holding upload_sessions across the mutex await.
    let chunk_lock = {
        let sessions = state.upload_sessions.read().await;
        let session = sessions.get(&id).ok_or_else(|| upload_not_found(&id))?;
        ensure_upload_mutable(session)?;
        Arc::clone(&session.chunk_lock)
    };

    // Lock order: chunk_lock -> upload_sessions. Hold an owned guard inside a detached task so
    // disconnecting mid-write never unlocks the file early or drops the incremental digest.
    let chunk_guard = chunk_lock.lock_owned().await;
    let sessions = Arc::clone(&state.upload_sessions);
    let task = tokio::spawn(async move {
        let (temp_path, offset, hasher, space, total_bytes) = {
            let mut guard = sessions.write().await;
            let session = guard.get_mut(&id).ok_or_else(|| upload_not_found(&id))?;
            ensure_upload_mutable(session)?;
            session.last_activity = Instant::now();
            let current_uploaded = session.uploaded_bytes;
            let offset = explicit_offset.unwrap_or(current_uploaded);
            if offset > current_uploaded {
                return Err(ApiError::new(
                    ErrorCode::ChunkOffsetInvalid,
                    format!(
                        "chunk offset {} exceeds current uploaded_bytes {}",
                        offset, current_uploaded
                    ),
                )
                .with("offset", offset)
                .with("uploaded_bytes", current_uploaded));
            }
            // The session keeps its digest until the chunk is written, so that a failed write can be
            // retried. A rewind can damage bytes that it already covers, even if the write fails.
            if offset < current_uploaded {
                session.incremental_sha256 = None;
            }
            (
                PathBuf::from(&session.temp_path),
                offset,
                session.incremental_sha256.clone(),
                session.space.clone(),
                session.total_bytes,
            )
        };

        let chunk_len = body.len() as u64;
        let new_end = offset.saturating_add(chunk_len);
        if let Some(space) = &space {
            let refused = space.ensure(total_bytes.max(new_end)).await;
            refused.map_err(|refusal| refusal.file_error())?;
        }
        let next_hasher =
            tokio::task::spawn_blocking(move || -> Result<Option<IncrementalSha256>, String> {
                let mut file = std::fs::OpenOptions::new()
                    .write(true)
                    .open(&temp_path)
                    .map_err(|e| format!("failed to open temp upload file: {}", e))?;
                file.seek(SeekFrom::Start(offset))
                    .map_err(|e| format!("seek failed: {}", e))?;
                file.write_all(&body)
                    .map_err(|e| format!("write chunk failed: {}", e))?;
                file.flush()
                    .map_err(|e| format!("flush chunk failed: {}", e))?;
                Ok(hasher.and_then(|mut h| h.update_at(offset, &body).then_some(h)))
            })
            .await
            .map_err(|e| ApiError::internal(format!("chunk write task failed: {}", e)))?
            .map_err(ApiError::internal)?;

        let updated = {
            let mut guard = sessions.write().await;
            let session = guard.get_mut(&id).ok_or_else(|| upload_not_found(&id))?;
            ensure_upload_mutable(session)?;
            session.uploaded_bytes = session.uploaded_bytes.max(new_end);
            session.incremental_sha256 = next_hasher;
            session.last_activity = Instant::now();
            session.clone()
        };
        if let Some(space) = &space {
            space.set_written(updated.uploaded_bytes);
        }

        drop(chunk_guard);
        Ok(Json(updated))
    });

    task.await
        .map_err(|e| ApiError::internal(format!("chunk write task failed: {}", e)))?
}

#[utoipa::path(
    post,
    path = "/api/v1/uploads/{id}/complete",
    tag = "Uploads",
    params(("id" = String, Path, description = "Upload session ID")),
    request_body(content = Option<CompleteUploadRequest>, description = "Optional console"),
    responses(
        (status = 201, description = "Upload completed and game created", body = NewGameResponse),
        (status = 400, description = "The archive has no game (`zip_without_game`) or, with `auto`, one of a console that is not supported"),
        (status = 409, description = "The names in the archive do not tell the console of an upload with `auto` (`console_undetermined`): the file is kept, so send this again with `console_id`. Or the storage mode changed since the upload started, or the upload is already finalizing or completed"),
        (status = 507, description = "Not enough disk space to process an upload that was idle for more than 10 minutes. It can be completed later")
    )
)]
pub async fn complete_upload(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    AxumPath(id): AxumPath<String>,
    body: Bytes,
) -> Result<(StatusCode, Json<NewGameResponse>), ApiError> {
    let req: CompleteUploadRequest = if body.is_empty() {
        CompleteUploadRequest::default()
    } else {
        serde_json::from_slice(&body)
            .map_err(|e| ApiError::invalid_request(format!("invalid JSON body: {}", e)))?
    };
    if let Some(id) = req.console_id {
        state.console_registry.enabled(id)?;
    }

    // Lock order: storage_gate -> chunk_lock -> upload_sessions.
    let entry = state.storage_gate.enter().await;

    let chunk_lock = {
        let sessions = state.upload_sessions.read().await;
        let session = sessions.get(&id).ok_or_else(|| upload_not_found(&id))?;
        match &session.finalization {
            UploadFinalizationState::Completed { game, .. } => {
                return Ok((StatusCode::CREATED, Json((**game).clone().into())));
            }
            UploadFinalizationState::Completing(rx) => {
                let rx = rx.clone();
                drop(sessions);
                drop(entry);
                return await_finalization(rx).await;
            }
            UploadFinalizationState::Idle => Arc::clone(&session.chunk_lock),
        }
    };

    // Wait for any in-flight chunk write on this session before snapshotting bytes and digest.
    let chunk_guard = chunk_lock.lock().await;

    let settings = state.settings_repo.get_settings().await?;
    let active_scope = StorageScope::active(&settings.cloud);

    let (rx, snapshot, work) = {
        let mut sessions = state.upload_sessions.write().await;
        let session = sessions.get_mut(&id).ok_or_else(|| upload_not_found(&id))?;
        match &session.finalization {
            UploadFinalizationState::Completed { game, .. } => {
                return Ok((StatusCode::CREATED, Json((**game).clone().into())));
            }
            UploadFinalizationState::Completing(rx) => {
                let rx = rx.clone();
                drop(sessions);
                drop(chunk_guard);
                drop(entry);
                return await_finalization(rx).await;
            }
            UploadFinalizationState::Idle => {}
        }

        if session.uploaded_bytes == 0 {
            return Err(ApiError::new(
                ErrorCode::UploadEmpty,
                "cannot complete an empty upload",
            ));
        }

        if session.total_bytes > 0 && session.uploaded_bytes < session.total_bytes {
            return Err(ApiError::new(
                ErrorCode::UploadIncomplete,
                format!(
                    "upload incomplete: received {} of {} bytes",
                    session.uploaded_bytes, session.total_bytes
                ),
            )
            .with("uploaded_bytes", session.uploaded_bytes)
            .with("total_bytes", session.total_bytes));
        }

        if session.storage_scope != active_scope {
            return Err(ApiError::new(
                ErrorCode::UploadStorageChanged,
                "The storage mode changed since this upload started. Change it back to complete \
                 the upload, or cancel it and upload the file again.",
            ));
        }

        if let Some(id) = req.console_id {
            session.console_id = id.into();
        }
        session.awaits_console = false;

        let rom_sha256 = session
            .incremental_sha256
            .as_ref()
            .and_then(|h| h.finalize_if_complete(session.uploaded_bytes));

        let (tx, rx) = watch::channel(None);
        session.finalization = UploadFinalizationState::Completing(rx.clone());
        let snapshot = FinalizationSnapshot {
            id: session.id.clone(),
            file_name: session.file_name.clone(),
            game_name: session.game_name.clone(),
            console_id: session.console_id,
            uploaded_bytes: session.uploaded_bytes,
            auto_recompile: session.auto_recompile,
            temp_path: PathBuf::from(&session.temp_path),
            storage_scope: session.storage_scope,
            rom_sha256,
            pending_commit: session.pending_commit.clone(),
            space: session.space.clone(),
        };
        let work = entry.start_work();
        ((tx, rx), snapshot, work)
    };
    // `finalization == Completing` blocks chunk writes and cancels now, so drop all outer locks.
    let (tx, rx) = rx;
    drop(chunk_guard);
    drop(entry);

    // Run finalization in a detached task so HTTP timeouts/disconnects never orphan files or DB rows.
    tokio::spawn(async move {
        let reset_guard = FinalizationResetGuard::new(&state, &snapshot.id, tx);

        let result = finalize_or_reconcile_upload(
            state.clone(),
            snapshot.clone(),
            settings,
            work.clone(),
        )
        .await;

        match result {
            Ok(created) => {
                publish_completed_upload(&state, reset_guard, created, snapshot.auto_recompile)
                    .await;
            }
            Err(failure) => {
                let error = UploadFinalizationError::from(failure.error.into_coded_error());
                if let Some(session) = state.upload_sessions.write().await.get_mut(&snapshot.id) {
                    session.pending_commit = failure.pending_commit.map(|p| *p);
                    session.awaits_console = error.code == ErrorCode::ConsoleUndetermined;
                }
                reset_guard.finish(Err(error)).await;
            }
        }

        // Release the storage-mode hold last, after session state and follow-up notifications settle.
        drop(work);
    });

    await_finalization(rx).await
}

/// Announces a committed upload and ends its session as `Completed`. The session stays `Completing`
/// until the discovery has started, so that every `/complete` gets the same updated game. From here
/// on nothing can turn the upload into a failed one: see `FinalizationResetGuard`.
///
/// Call it without `StorageEntry` or `chunk_lock`: the discovery enters the storage gate.
async fn publish_completed_upload(
    state: &AppState,
    mut reset_guard: FinalizationResetGuard,
    game: Game,
    auto_recompile: bool,
) {
    reset_guard.committed = Some(game.clone());
    state.cloud_deletions.keep_rom(&game).await;

    let game = new_game::announce(state, game, auto_recompile).await;

    app_logger::info(
        "upload_handler::publish_completed_upload",
        &format!(
            "completed upload id={} -> game={} title_id={}",
            reset_guard.id, game.id, game.title_id
        ),
    );
    reset_guard.finish(Ok(game)).await;
}

async fn finalize_or_reconcile_upload(
    state: AppState,
    mut snapshot: FinalizationSnapshot,
    settings: crate::data::model::app_settings::AppSettings,
    work: StorageWork,
) -> Result<Game, FinalizeFailure> {
    if let Some(pending) = snapshot.pending_commit.take() {
        match find_committed_game(state.game_repo.as_ref(), &pending).await {
            Ok(Some(persisted)) => {
                remove_temp_upload_async(snapshot.temp_path, work).await;
                return Ok(persisted);
            }
            Ok(None) => {
                rollback_pending_commit(&state, &settings, pending, &snapshot.temp_path, &work)
                    .await;
                {
                    let mut sessions = state.upload_sessions.write().await;
                    if let Some(session) = sessions.get_mut(&snapshot.id) {
                        session.pending_commit = None;
                    }
                }
            }
            Err(err) => {
                return Err(FinalizeFailure {
                    error: commit_unconfirmed(&snapshot.id, &err),
                    pending_commit: Some(Box::new(pending)),
                });
            }
        }
    }

    finalize_upload_task(state, snapshot, settings, work).await
}

async fn finalize_upload_task(
    state: AppState,
    snapshot: FinalizationSnapshot,
    settings: crate::data::model::app_settings::AppSettings,
    work: StorageWork,
) -> Result<Game, FinalizeFailure> {
    if let Some(space) = &snapshot.space {
        let bytes = snapshot.uploaded_bytes;
        let refused = match snapshot.storage_scope {
            // The console can have changed since the upload started
            StorageScope::Local => {
                space.ensure_for(local_target(&state, snapshot.console_id).await, bytes).await
            }
            // The encryption of WebDAV can have changed since the upload started
            _ => space.ensure_for(UploadTarget::in_cloud(&settings.cloud), bytes).await,
        };
        refused.map_err(|refusal| refusal.file_error())?;
    }

    let zip_pw = settings.cloud.zip_password().map(String::from);

    let zip = tokio::task::spawn_blocking({
        let temp_path = snapshot.temp_path.clone();
        let zip_pw = zip_pw.clone();
        let hold = work.clone();
        move || {
            let zip = inspect_zip_archive(&temp_path, zip_pw.as_deref());
            drop(hold);
            zip
        }
    })
    .await
    .map_err(|e| ApiError::internal(format!("ROM inspection task failed: {}", e)))??;
    let RomIntake { adapter, inspection, mut logs } =
        RomIntake::new(&state.console_registry, snapshot.console_id, &snapshot.file_name, &zip)?;

    let title = snapshot
        .game_name
        .or(inspection.inferred_title)
        .unwrap_or_else(|| snapshot.file_name.clone());

    let safe_name: String = snapshot
        .file_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let console_roms_dir = state.config.roms_dir.join(adapter.id().as_str());

    let mut game_id = new_game::free_id(state.game_repo.as_ref(), &title).await?;

    let mut local_rollback: Option<(PathBuf, LocalMoveOutcome)> = None;
    let mut cloud_rollback: Option<CloudRollbackTarget> = None;

    let (stored_rom_path, rom_encrypted, storage_log) =
        if snapshot.storage_scope.webdav_storage().is_some() {
            let roms = WebdavRoms::new(&state.cloud_registry, &state.cloud_deletions, &settings.cloud)?;
            // A file that has the ZIP password already is stored as it is
            let encrypts = settings.cloud.encrypts_files() && !inspection.encrypted;
            let copy = match zip_pw.filter(|_| encrypts) {
                Some(password) => Some(encrypt_upload(&state, &snapshot.temp_path, password, &work).await?),
                None => None,
            };
            let zip = copy.as_ref().and_then(|copy| copy.path.as_deref()).unwrap_or(&snapshot.temp_path);
            let rom = roms.new_rom(&game_id, &snapshot.file_name);
            let uploaded = roms.upload(zip, &rom).await;
            if let Some(copy) = copy {
                copy.remove().await;
            }
            // If upload failed, `temp_path` stays intact so the client can retry `/complete`.
            uploaded?;
            cloud_rollback = Some((CloudProviderId::Webdav, rom.file_id));
            let is_encrypted = encrypts || inspection.encrypted;
            let encryption = if is_encrypted { "with the ZIP password" } else { "without encryption" };
            (
                rom.uri,
                is_encrypted,
                format!(
                    "[Cloud] Uploaded to WebDAV {encryption} ({} bytes) — no permanent copy on local disk.",
                    snapshot.uploaded_bytes
                ),
            )
        } else if let Some(provider_id) = snapshot.storage_scope.cloud_provider() {
            let pw = zip_pw.ok_or_else(|| {
                ApiError::new(
                    ErrorCode::CloudZipPasswordMissing,
                    "Cloud storage is active, but the ZIP password (AES-256) is missing in Settings → Storage.",
                )
            })?;
            let provider = state
                .cloud_registry
                .get(provider_id)
                .ok_or_else(cloud_provider_unavailable)?;
            let creds = state.cloud_registry.credentials_for(&settings.cloud)?;

            let encrypted = encrypt_upload(&state, &snapshot.temp_path, pw, &work).await?;
            let cloud_name = format!("{}_{}", game_id, safe_name);
            let uploaded = CloudFolder::Roms
                .publish(
                    provider.as_ref(),
                    &creds,
                    &settings.cloud,
                    state.settings_repo.as_ref(),
                    encrypted.path.as_deref().unwrap_or(&snapshot.temp_path),
                    &cloud_name,
                )
                .await;
            encrypted.remove().await;
            // If upload failed, `temp_path` stays intact so the client can retry `/complete`.
            let uploaded = uploaded?;
            cloud_rollback = Some((provider_id, uploaded.file_id.clone()));

            (
                format_cloud_uri(provider_id, &uploaded.file_id),
                true,
                format!(
                    "[Cloud] Uploaded with AES-256 encryption to {} ({}, {} bytes) — no permanent copy on local disk.",
                    provider.name(),
                    settings.cloud.roms_folder_name,
                    uploaded.size_bytes
                ),
            )
        } else {
            let slug = Game::slugify(&title);
            let (final_rom_path, outcome);
            (game_id, final_rom_path, outcome) = tokio::task::spawn_blocking({
                let temp_path = snapshot.temp_path.clone();
                let work = work.clone();
                move || {
                    let (game_id, final_rom_path) =
                        claim_rom_path(&console_roms_dir, game_id, &slug, &safe_name)?;
                    match move_rom_atomically(&console_roms_dir, &temp_path, &final_rom_path, work) {
                        Ok(outcome) => Ok((game_id, final_rom_path, outcome)),
                        Err(err) => {
                            remove_file_if_present(&final_rom_path, "claimed ROM path");
                            Err(err)
                        }
                    }
                }
            })
            .await
            .map_err(|e| ApiError::internal(format!("ROM move task failed: {}", e)))?
            .map_err(ApiError::internal)?;

            local_rollback = Some((final_rom_path.clone(), outcome));
            (
                final_rom_path.to_string_lossy().to_string(),
                false,
                format_local_ingest_log(
                    &snapshot.file_name,
                    snapshot.uploaded_bytes,
                    snapshot.rom_sha256.as_deref(),
                ),
            )
        };

    logs.push(JobLog::now("info", storage_log));
    let mut game = Game {
        title_id: inspection.title_id,
        rom_path: Some(stored_rom_path),
        rom_file_name: Some(snapshot.file_name),
        rom_size_bytes: snapshot.uploaded_bytes,
        rom_encrypted,
        improvements: vec![
            "Archive verified successfully. Start an OpenCode discovery scan to locate a static recompilation project.".to_string(),
        ],
        logs,
        ..Game::new(game_id, adapter.id(), title)
    };

    let created = match new_game::save(state.game_repo.as_ref(), &mut game).await {
        Ok(created) => created,
        Err(err) => match find_game_with_retries(state.game_repo.as_ref(), &game.id).await {
            // One with another ROM is the game of somebody else that took the ID
            Ok(Some(persisted)) if persisted.rom_path == game.rom_path => {
                app_logger::warn(
                    "upload_handler::complete_upload",
                    &format!(
                        "the save returned an error for game={} ({}), but row is persisted; completing normally",
                        game.id, err
                    ),
                );
                persisted
            }
            Ok(_) => {
                if let Some(rollback) = local_rollback {
                    rollback_local_rom_async(rollback, &snapshot.temp_path, &work).await;
                }
                if let Some(rollback) = cloud_rollback {
                    delete_unsaved_rom(&state, &settings.cloud, rollback).await;
                }
                return Err(err.into());
            }
            Err(lookup_err) => {
                app_logger::warn(
                    "upload_handler::complete_upload",
                    &format!(
                        "the save failed ({}) and follow-up lookup failed ({}) for game={}; preserving staged ROM for recovery",
                        err, lookup_err, game.id
                    ),
                );
                let pending_commit =
                    build_pending_commit(&game.id, local_rollback, cloud_rollback).map(Box::new);
                return Err(FinalizeFailure {
                    error: err.into(),
                    pending_commit,
                });
            }
        },
    };

    // Only delete `temp_path` after the game row is persisted.
    remove_temp_upload_async(snapshot.temp_path, work).await;

    Ok(created)
}

/// Encrypts a new ROM with the ZIP password into a second file.
pub(super) async fn encrypt_upload(
    state: &AppState,
    upload: &Path,
    password: String,
    work: &StorageWork,
) -> Result<UploadRemoveOnDrop, CodedError> {
    let name = format!("cloud_upload_enc_{}.zip", Uuid::new_v4().simple());
    let encrypted = state.config.uploads_dir().join(name);
    let guard = UploadRemoveOnDrop::new(encrypted.clone(), work.clone());
    let upload = upload.to_path_buf();
    let task = tokio::task::spawn_blocking(move || {
        encrypt_zip_aes256_streaming(&upload, &encrypted, Some(&password), &password).map(|()| guard)
    });
    task.await.map_err(|e| CodedError::internal(format!("encrypt task failed: {}", e)))?
}

async fn find_game_with_retries(
    repo: &dyn GameRepository,
    game_id: &str,
) -> Result<Option<Game>, RepoError> {
    let mut last_err = None;
    for delay_ms in std::iter::once(0).chain(LOOKUP_RETRY_DELAYS_MS) {
        if delay_ms > 0 {
            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
        }
        match repo.find_by_id(game_id).await {
            Ok(found) => return Ok(found),
            Err(err) => last_err = Some(err),
        }
    }
    Err(last_err.expect("at least one lookup attempt runs"))
}

/// The game of an unconfirmed commit, or `None` if it was certainly not saved. A game with the same
/// ID but another ROM came from a different upload.
async fn find_committed_game(
    repo: &dyn GameRepository,
    pending: &PendingUploadCommit,
) -> Result<Option<Game>, RepoError> {
    let found = find_game_with_retries(repo, pending.game_id()).await?;
    Ok(found.filter(|game| pending.is_rom_of(game)))
}

/// The database cannot tell yet if the game of an upload was saved. The client can try again.
fn commit_unconfirmed(upload_id: &str, err: &RepoError) -> ApiError {
    app_logger::warn(
        "upload_handler::commit_unconfirmed",
        &format!("cannot confirm the commit of upload id={}: {}", upload_id, err),
    );
    ApiError::new(
        ErrorCode::DatabaseBusy,
        "the database cannot confirm yet whether this upload was saved, please try again in a few seconds",
    )
}

/// Settles an upload whose commit was left unconfirmed, without its client: as `Completed` if the
/// game was saved, or else back to a plain `Idle` upload, with its ROM returned to `temp_path`. If
/// the database cannot answer, it changes nothing and fails with a retryable error.
///
/// Holds `chunk_lock` while it decides, so a concurrent `/complete` waits and then sees the result.
/// It runs in its own task, so that it reaches its end even if the client goes away.
async fn reconcile_pending_commit(
    state: &AppState,
    id: &str,
    work: StorageWork,
    chunk_guard: OwnedMutexGuard<()>,
    start_discovery: bool,
) -> Result<(), ApiError> {
    let state = state.clone();
    let id = id.to_string();
    let task = tokio::spawn(async move {
        let (pending, temp_path, auto_recompile) = {
            let sessions = state.upload_sessions.read().await;
            let session = sessions.get(&id).ok_or_else(|| upload_not_found(&id))?;
            match (&session.finalization, &session.pending_commit) {
                (UploadFinalizationState::Idle, Some(pending)) => (
                    pending.clone(),
                    PathBuf::from(&session.temp_path),
                    session.auto_recompile,
                ),
                // Somebody else settled it, or is doing it now
                _ => return Ok(()),
            }
        };

        let unconfirmed = |err: RepoError| commit_unconfirmed(&id, &err);
        let committed = find_committed_game(state.game_repo.as_ref(), &pending)
            .await
            .map_err(unconfirmed)?;

        let Some(game) = committed else {
            let settings = state.settings_repo.get_settings().await.map_err(unconfirmed)?;
            rollback_pending_commit(&state, &settings, pending, &temp_path, &work).await;
            if let Some(session) = state.upload_sessions.write().await.get_mut(&id) {
                session.pending_commit = None;
            }
            app_logger::info(
                "upload_handler::reconcile_pending_commit",
                &format!("upload id={} was not saved; its ROM was rolled back", id),
            );
            return Ok(());
        };

        let (tx, rx) = watch::channel(None);
        {
            let mut sessions = state.upload_sessions.write().await;
            let session = sessions.get_mut(&id).ok_or_else(|| upload_not_found(&id))?;
            session.finalization = UploadFinalizationState::Completing(rx);
        }
        let reset_guard = FinalizationResetGuard::new(&state, &id, tx);
        drop(chunk_guard);
        remove_temp_upload_async(temp_path, work.clone()).await;
        let auto_recompile = auto_recompile && start_discovery;
        publish_completed_upload(&state, reset_guard, game, auto_recompile).await;
        drop(work);
        Ok(())
    });
    task.await
        .map_err(|e| ApiError::internal(format!("upload reconciliation task failed: {}", e)))?
}

fn build_pending_commit(
    game_id: &str,
    local_rollback: Option<(PathBuf, LocalMoveOutcome)>,
    cloud_rollback: Option<CloudRollbackTarget>,
) -> Option<PendingUploadCommit> {
    if let Some((final_rom_path, outcome)) = local_rollback {
        return Some(PendingUploadCommit::Local {
            game_id: game_id.to_string(),
            final_rom_path,
            moved_by_rename: matches!(outcome, LocalMoveOutcome::MovedByRename),
        });
    }
    cloud_rollback.map(|(provider_id, file_id)| PendingUploadCommit::Cloud {
        game_id: game_id.to_string(),
        provider_id,
        file_id,
    })
}

async fn rollback_local_rom_async(
    (final_rom_path, outcome): (PathBuf, LocalMoveOutcome),
    temp_path: &Path,
    work: &StorageWork,
) {
    let temp_path = temp_path.to_path_buf();
    let hold = work.clone();
    let _ = tokio::task::spawn_blocking(move || {
        rollback_local_rom(&final_rom_path, &temp_path, outcome);
        drop(hold);
    })
    .await;
}

/// Deletes the ROM of an upload whose game was not saved.
async fn delete_unsaved_rom(
    state: &AppState,
    cloud: &CloudConfig,
    (provider_id, file_id): CloudRollbackTarget,
) {
    let uri = format_cloud_uri(provider_id, &file_id);
    state.cloud_deletions.delete(&uri, TrashUse::Skip, cloud).await;
}

async fn rollback_pending_commit(
    state: &AppState,
    settings: &crate::data::model::app_settings::AppSettings,
    pending: PendingUploadCommit,
    temp_path: &Path,
    work: &StorageWork,
) {
    match pending {
        PendingUploadCommit::Local {
            final_rom_path,
            moved_by_rename,
            ..
        } => {
            let outcome = if moved_by_rename {
                LocalMoveOutcome::MovedByRename
            } else {
                LocalMoveOutcome::CopiedFromTemp
            };
            rollback_local_rom_async((final_rom_path, outcome), temp_path, work).await;
        }
        PendingUploadCommit::Cloud {
            provider_id,
            file_id,
            ..
        } => delete_unsaved_rom(state, &settings.cloud, (provider_id, file_id)).await,
    }
}

async fn remove_temp_upload_async(temp_path: PathBuf, work: StorageWork) {
    let _ = tokio::task::spawn_blocking(move || {
        remove_file_if_present(&temp_path, "temp upload file");
        drop(work);
    })
    .await;
}

/// Takes the path of a new local ROM with an empty file, so that no other upload can take it too. A
/// file without a game can belong to an upload with an unconfirmed commit, whose rollback would take
/// the file of this one: then the game gets another ID.
fn claim_rom_path(
    console_roms_dir: &Path,
    mut game_id: String,
    slug: &str,
    safe_name: &str,
) -> Result<(String, PathBuf), String> {
    std::fs::create_dir_all(console_roms_dir)
        .map_err(|e| format!("failed to create roms dir: {}", e))?;
    loop {
        let path = console_roms_dir.join(format!("{}_{}", game_id, safe_name));
        match std::fs::File::create_new(&path) {
            Ok(_) => return Ok((game_id, path)),
            Err(err) if err.kind() == ErrorKind::AlreadyExists => game_id = new_game::another_id(slug),
            Err(err) => return Err(format!("failed to create the ROM file: {}", err)),
        }
    }
}

fn move_rom_atomically(
    console_roms_dir: &Path,
    temp_path: &Path,
    final_rom_path: &Path,
    work: StorageWork,
) -> Result<LocalMoveOutcome, String> {
    match std::fs::rename(temp_path, final_rom_path) {
        Ok(()) => Ok(LocalMoveOutcome::MovedByRename),
        Err(err) if is_cross_device_error(&err) => {
            let part_name = format!(
                "{}.part",
                final_rom_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("rom.zip")
            );
            let staging_path = console_roms_dir.join(part_name);
            let mut staging_guard = UploadRemoveOnDrop::new(staging_path.clone(), work);
            std::fs::copy(temp_path, &staging_path)
                .map_err(|e| format!("failed copying uploaded ROM: {}", e))?;
            std::fs::rename(&staging_path, final_rom_path)
                .map_err(|e| format!("failed moving staged ROM into place: {}", e))?;
            staging_guard.keep();
            Ok(LocalMoveOutcome::CopiedFromTemp)
        }
        Err(err) => Err(format!("failed moving uploaded ROM: {}", err)),
    }
}

fn rollback_local_rom(final_rom_path: &Path, temp_path: &Path, outcome: LocalMoveOutcome) {
    match outcome {
        LocalMoveOutcome::MovedByRename => {
            if let Err(err) = std::fs::rename(final_rom_path, temp_path) {
                app_logger::warn(
                    "upload_handler::complete_upload",
                    &format!(
                        "failed to rename {:?} back to {:?} after DB error ({}); removing ROM",
                        final_rom_path, temp_path, err
                    ),
                );
                remove_file_if_present(final_rom_path, "orphaned ROM file");
            }
        }
        LocalMoveOutcome::CopiedFromTemp => {
            remove_file_if_present(final_rom_path, "orphaned ROM copy");
        }
    }
}

fn is_cross_device_error(err: &std::io::Error) -> bool {
    #[cfg(unix)]
    {
        err.raw_os_error() == Some(libc::EXDEV)
    }
    #[cfg(not(unix))]
    {
        err.kind() == ErrorKind::CrossesDevices
    }
}

#[utoipa::path(
    delete,
    path = "/api/v1/uploads/{id}",
    tag = "Uploads",
    params(("id" = String, Path, description = "Upload session ID")),
    responses(
        (status = 200, description = "Upload canceled", body = CancelUploadResponse),
        (status = 409, description = "The upload is currently finalizing, or its game turned out to be saved already"),
        (status = 503, description = "The database cannot confirm yet whether the game was saved; retry after the seconds in Retry-After")
    )
)]
pub async fn cancel_upload(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<CancelUploadResponse>, ApiError> {
    let (chunk_lock, was_pending) = {
        let sessions = state.upload_sessions.read().await;
        let session = sessions.get(&id).ok_or_else(|| upload_not_found(&id))?;
        if matches!(session.finalization, UploadFinalizationState::Completing(_)) {
            return Err(upload_already_completing());
        }
        (Arc::clone(&session.chunk_lock), session.pending_commit.is_some())
    };

    if was_pending {
        // Lock order: storage_gate -> chunk_lock -> upload_sessions.
        let work = state.storage_gate.enter().await.start_work();
        let chunk_guard = Arc::clone(&chunk_lock).lock_owned().await;
        // The user does not want this upload any more, so it must not start a build
        reconcile_pending_commit(&state, &id, work, chunk_guard, false).await?;
    }

    // Lock order: chunk_lock -> upload_sessions.
    let _chunk_guard = chunk_lock.lock().await;

    // Its disk space is released when this is dropped, after deleting the file
    let removed = {
        let mut sessions = state.upload_sessions.write().await;
        let Some(session) = sessions.get(&id) else {
            return Err(upload_not_found(&id));
        };
        match &session.finalization {
            UploadFinalizationState::Completing(_) => {
                return Err(upload_already_completing());
            }
            // Its game is in the library, which is not what the user asked for
            UploadFinalizationState::Completed { .. } if was_pending => {
                return Err(upload_already_completed());
            }
            UploadFinalizationState::Completed { .. } => {
                sessions.remove(&id);
                None
            }
            // A `/complete` in between left its commit unconfirmed again
            UploadFinalizationState::Idle if session.pending_commit.is_some() => {
                return Err(upload_already_completing());
            }
            UploadFinalizationState::Idle => sessions.remove(&id),
        }
    };

    if let Some(session) = &removed {
        let temp_path = PathBuf::from(&session.temp_path);
        let _ = tokio::task::spawn_blocking(move || {
            remove_file_if_present(&temp_path, "canceled upload file");
        })
        .await;
    }

    app_logger::info(
        "upload_handler::cancel_upload",
        &format!("canceled upload session id={}", id),
    );
    Ok(Json(CancelUploadResponse { canceled: true }))
}

/// Periodic cleanup of the uploads. Settles the ones with an unconfirmed commit first, because their
/// clients may never come back, so that they can expire and stop blocking a storage mode switch.
pub async fn reap_uploads(state: &AppState, now: Instant) {
    let pending: Vec<_> = state
        .upload_sessions
        .read()
        .await
        .values()
        .filter(|session| session.pending_commit.is_some())
        .map(|session| (session.id.clone(), Arc::clone(&session.chunk_lock)))
        .collect();
    for (id, chunk_lock) in pending {
        // Lock order: storage_gate -> chunk_lock -> upload_sessions.
        let work = state.storage_gate.enter().await.start_work();
        let Ok(chunk_guard) = chunk_lock.try_lock_owned() else {
            continue; // a client is completing or canceling it now
        };
        if let Err(err) = reconcile_pending_commit(state, &id, work, chunk_guard, true).await {
            app_logger::warn(
                "upload_handler::reap_uploads",
                &format!("upload id={} stays unconfirmed: {}", id, err.message()),
            );
        }
    }

    release_idle_space(state, now).await;

    sweep_expired_uploads(
        &state.upload_sessions,
        &state.config.uploads_dir(),
        now,
        UPLOAD_ABANDONED_TTL,
        UPLOAD_COMPLETED_CACHE_TTL,
    )
    .await;
}

/// Lets others use the space that idle uploads have reserved and not written: their clients may be
/// gone. They ask for it again if they go on.
async fn release_idle_space(state: &AppState, now: Instant) {
    let is_idle = |session: &UploadSession| {
        matches!(session.finalization, UploadFinalizationState::Idle)
            && session.pending_commit.is_none()
            && now.saturating_duration_since(session.last_activity) >= UPLOAD_IDLE_LIMIT
    };
    let idle: Vec<_> = state
        .upload_sessions
        .read()
        .await
        .values()
        .filter(|session| is_idle(session))
        .map(|session| (session.id.clone(), Arc::clone(&session.chunk_lock)))
        .collect();
    for (id, chunk_lock) in idle {
        let Ok(_chunk_guard) = chunk_lock.try_lock_owned() else {
            continue; // it goes on
        };
        let session = state.upload_sessions.read().await.get(&id).cloned();
        let Some(session) = session.filter(|session| is_idle(session)) else {
            continue;
        };
        if let Some(space) = &session.space {
            space.release_unwritten(session.uploaded_bytes).await;
        }
    }
}

/// Evicts stale `Completed` cache entries, removes abandoned `Idle` sessions and their `.part`
/// files, and sweeps unreferenced orphaned temp artifacts older than `abandoned_ttl` from
/// `uploads_dir`. Never touches sessions in `Completing` or with an unconfirmed commit.
pub async fn sweep_expired_uploads(
    upload_sessions: &RwLock<HashMap<String, UploadSession>>,
    uploads_dir: &Path,
    now: Instant,
    abandoned_ttl: Duration,
    completed_ttl: Duration,
) {
    let mut expired_part_paths = Vec::new();
    // Released after deleting the files
    let mut expired_space = Vec::new();
    let mut active_paths: HashSet<PathBuf> = HashSet::new();
    let mut active_names: HashSet<OsString> = HashSet::new();
    let mut evicted_completed = 0usize;
    let mut evicted_idle = 0usize;

    {
        let mut sessions = upload_sessions.write().await;
        sessions.retain(|_, session| match &session.finalization {
            UploadFinalizationState::Completing(_) => {
                record_active_temp(&session.temp_path, &mut active_paths, &mut active_names);
                true
            }
            UploadFinalizationState::Completed { completed_at, .. } => {
                if now.saturating_duration_since(*completed_at) >= completed_ttl {
                    evicted_completed += 1;
                    false
                } else {
                    record_active_temp(&session.temp_path, &mut active_paths, &mut active_names);
                    true
                }
            }
            UploadFinalizationState::Idle => {
                let ttl = if session.awaits_console { UPLOAD_AWAITS_CONSOLE_TTL } else { abandoned_ttl };
                if session.pending_commit.is_none()
                    && now.saturating_duration_since(session.last_activity) >= ttl
                    && session.chunk_lock.try_lock().is_ok()
                {
                    expired_part_paths.push(PathBuf::from(&session.temp_path));
                    expired_space.extend(session.space.take());
                    evicted_idle += 1;
                    false
                } else {
                    record_active_temp(&session.temp_path, &mut active_paths, &mut active_names);
                    true
                }
            }
        });
    }

    let uploads_dir = uploads_dir.to_path_buf();
    let swept_orphans = tokio::task::spawn_blocking(move || {
        for path in expired_part_paths {
            remove_file_if_present(&path, "expired upload part file");
        }

        let mut removed = 0usize;
        let Ok(entries) = std::fs::read_dir(&uploads_dir) else {
            return removed;
        };
        let wall_now = SystemTime::now();
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if !file_type.is_file() {
                continue;
            }
            let file_name = entry.file_name();
            let Some(name_str) = file_name.to_str() else {
                continue;
            };
            if !is_orphan_upload_file_name(name_str) {
                continue;
            }
            let path = entry.path();
            if active_paths.contains(&path) || active_names.contains(&file_name) {
                continue;
            }
            let is_old = entry
                .metadata()
                .ok()
                .and_then(|meta| meta.modified().ok())
                .and_then(|modified| wall_now.duration_since(modified).ok())
                .is_some_and(|age| age >= abandoned_ttl);
            if is_old {
                remove_file_if_present(&path, "orphaned upload temp file");
                removed += 1;
            }
        }
        removed
    })
    .await
    .unwrap_or(0);
    drop(expired_space);

    if evicted_completed > 0 || evicted_idle > 0 || swept_orphans > 0 {
        app_logger::info(
            "upload_handler::sweep_expired_uploads",
            &format!(
                "swept completed={} abandoned={} orphan_files={}",
                evicted_completed, evicted_idle, swept_orphans
            ),
        );
    }
}

fn record_active_temp(
    temp_path: &str,
    active_paths: &mut HashSet<PathBuf>,
    active_names: &mut HashSet<OsString>,
) {
    let path = PathBuf::from(temp_path);
    if let Some(name) = path.file_name() {
        active_names.insert(name.to_os_string());
    }
    active_paths.insert(path);
}

fn remove_file_if_present(path: &Path, label: &str) {
    if let Err(err) = std::fs::remove_file(path) {
        if err.kind() != ErrorKind::NotFound {
            app_logger::warn(
                "upload_handler::remove_file_if_present",
                &format!("failed to remove {} {:?}: {}", label, path, err),
            );
        }
    }
}

async fn await_finalization(
    mut rx: watch::Receiver<Option<Result<Game, UploadFinalizationError>>>,
) -> Result<(StatusCode, Json<NewGameResponse>), ApiError> {
    let outcome = rx
        .wait_for(|v| v.is_some())
        .await
        .map_err(|_| ApiError::internal("upload finalization task terminated unexpectedly"))?;
    match outcome.as_ref().expect("wait_for ensured Some") {
        Ok(game) => Ok((StatusCode::CREATED, Json(game.clone().into()))),
        Err(err) => Err(ApiError::from(err.to_coded_error())),
    }
}

fn ensure_upload_mutable(session: &UploadSession) -> Result<(), ApiError> {
    if session.pending_commit.is_some() {
        return Err(upload_already_completing());
    }
    match &session.finalization {
        UploadFinalizationState::Idle => Ok(()),
        UploadFinalizationState::Completing(_) => Err(upload_already_completing()),
        UploadFinalizationState::Completed { .. } => Err(upload_already_completed()),
    }
}

fn upload_already_completed() -> ApiError {
    ApiError::new(
        ErrorCode::UploadAlreadyCompleted,
        "upload has already been completed",
    )
}

fn upload_already_completing() -> ApiError {
    ApiError::new(
        ErrorCode::UploadAlreadyCompleting,
        "upload is currently being finalized",
    )
}

fn upload_not_found(id: &str) -> ApiError {
    ApiError::new(
        ErrorCode::UploadNotFound,
        format!("upload session '{}' not found", id),
    )
}
