use std::sync::Arc;

use async_trait::async_trait;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;

use crate::api::auth_middleware::AdminUser;
use crate::api::error::ApiError;
use crate::api::handlers::cloud_handler::CloudImportRomRequest;
use crate::api::handlers::new_game::{self, NewGameResponse};
use crate::api::handlers::webdav_transfer::{
    run_in_task, wait_for_end, TransferTarget, Transferred, WebdavTransfer,
};
use crate::data::model::cloud_config::CloudConfig;
use crate::data::model::cloud_import::CloudImport;
use crate::data::model::cloud_import_status::CloudImportStatus;
use crate::data::model::cloud_import_step::CloudImportStep;
use crate::data::model::coded_error::CodedError;
use crate::data::model::console_choice::ConsoleChoice;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::game::Game;
use crate::data::model::job_log::JobLog;
use crate::di::app_state::AppState;
use crate::engine::cloud::webdav::account_path::AccountPath;
use crate::engine::console::rom_intake::RomIntake;
use crate::engine::space::space_holder::SpaceHolder;
use crate::engine::storage::cloud_imports::{ImportRun, ImportStart};
use crate::engine::storage::storage_gate::StorageWork;
use crate::engine::storage::storage_scope::StorageScope;
use crate::engine::storage::webdav_files::{NewFile, WebdavFiles};
use crate::util::app_logger;
use crate::util::secret::Secret;

/// An import from the WebDAV account, with all that it needs to go on without its request.
struct WebdavImport {
    transfer: WebdavTransfer,
    run: ImportRun,
    console: ConsoleChoice,
    source: AccountPath,
    file_name: String,
    game_name: Option<String>,
    auto_recompile: bool,
}

/// The ROM of an import, once the name of its game is known.
struct NewRom<'a> {
    import: &'a WebdavImport,
    slug: String,
}

#[utoipa::path(
    get,
    path = "/api/v1/cloud/imports",
    tag = "Cloud",
    responses(
        (status = 200, description = "The imports that are running and the last ones that ended, the newest first. Empty if WebDAV is not the active storage mode", body = Vec<CloudImport>)
    )
)]
pub async fn list_cloud_imports(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
) -> Result<Json<Vec<CloudImport>>, ApiError> {
    let settings = state.settings_repo.get_settings().await?;
    Ok(Json(match StorageScope::active(&settings.cloud).webdav_storage() {
        Some(storage_id) => state.cloud_imports.list(storage_id).await?,
        None => Vec::new(),
    }))
}

/// Imports a file of the WebDAV account, or joins the import of the same file that is running. It
/// answers with the game, if it is ready before a proxy would close the request.
pub(super) async fn import_from_webdav(
    state: AppState,
    file_name: String,
    req: CloudImportRomRequest,
    cloud: CloudConfig,
    work: StorageWork,
) -> Result<Response, ApiError> {
    let roms = WebdavFiles::new(&state.cloud_registry, &state.cloud_deletions, &cloud)?;
    let source = AccountPath::parse(&req.file_id)?;
    let client_wait = roms.storage().client_wait();
    let is_background = req.background.unwrap_or(false);
    let import = CloudImport {
        is_delivered: is_background,
        ..CloudImport::new(roms.storage().id(), source.to_string(), file_name.clone())
    };
    let import = match state.cloud_imports.start(import).await? {
        ImportStart::Known(import) => import,
        ImportStart::New(run) => {
            let import = run.watch();
            let auto_recompile = req.auto_recompile.unwrap_or(false);
            let holder = SpaceHolder::Import { file_name: file_name.clone() };
            let transfer = WebdavTransfer { state: state.clone(), files: roms, cloud, holder, work };
            let (console, game_name) = (req.console_id, req.game_name);
            tokio::spawn(run_to_the_end(WebdavImport {
                transfer, run, console, source, file_name, game_name, auto_recompile,
            }));
            import
        }
    };

    if is_background {
        let import = import.borrow().clone();
        if import.status == CloudImportStatus::Completed {
            state.cloud_imports.set_delivered(import.clone()).await;
        }
        return Ok((StatusCode::ACCEPTED, Json(import)).into_response());
    }
    let running = import.borrow().clone();
    let has_ended = |import: &CloudImport| import.status != CloudImportStatus::Running;
    let Some(import) = wait_for_end(import, client_wait, has_ended).await else {
        return Err(still_running(&running));
    };
    if let Some(error) = import.error {
        return Err(error.into());
    }
    let game = match &import.game_id {
        Some(id) => state.game_repo.find_by_id(id).await?,
        None => None,
    };
    let game = game.ok_or_else(|| {
        ApiError::new(ErrorCode::GameNotFound, "The file was imported, but its game was deleted.")
    })?;
    state.cloud_imports.set_delivered(import).await;
    Ok((StatusCode::CREATED, Json(NewGameResponse::from(game))).into_response())
}

fn still_running(import: &CloudImport) -> ApiError {
    let message = format!(
        "The import of {} takes long, so it goes on in the server. The game appears in the library when \
         it ends: you do not need to import it again. If it fails, the log of the server says why.",
        import.file_name
    );
    ApiError::new(ErrorCode::CloudImportRunning, message).with("import_id", import.id.as_str())
}

async fn run_to_the_end(import: WebdavImport) {
    let import = Arc::new(import);
    let result = run_in_task({
        let import = Arc::clone(&import);
        async move { import.run().await }
    })
    .await;
    import.run.finish(result).await;
}

impl WebdavImport {
    /// Returns the ID of the game.
    async fn run(&self) -> Result<String, CodedError> {
        let WebdavTransfer { state, files, cloud, .. } = &self.transfer;
        // First, because a wrong password or another kind of file need no copy
        let password = cloud.zip_password().map(Secret::new);
        let (entry, zip) = files.storage().inspect(&self.source, password).await?;
        let size_bytes = entry.size_bytes.unwrap_or(0);
        self.run.update(|import| import.size_bytes = Some(size_bytes)).await;
        let RomIntake { adapter, inspection, mut logs } =
            RomIntake::new(&state.console_registry, self.console, &self.file_name, &zip)?;
        let given_name = self.game_name.as_deref().map(str::trim).filter(|name| !name.is_empty());
        let title = given_name
            .map(String::from)
            .or(inspection.inferred_title)
            .unwrap_or_else(|| self.file_name.clone());

        // A file that has the ZIP password already is stored as it is
        let needs_password = cloud.encrypts_files() && !inspection.encrypted;
        let new_rom = NewRom { import: self, slug: Game::slugify(&title) };
        let Transferred { file: rom, was_copied, .. } =
            self.transfer.store(&entry, needs_password, &new_rom).await?;

        let is_encrypted = needs_password || inspection.encrypted;
        let encryption = if is_encrypted { "with the ZIP password" } else { "without encryption" };
        let how = if was_copied {
            format!("Copied inside WebDAV {encryption} ({size_bytes} bytes), without a download.")
        } else {
            format!(
                "Downloaded and uploaded to WebDAV {encryption} ({size_bytes} bytes) — no permanent copy on local disk."
            )
        };
        logs.push(JobLog::now("info", format!("[Cloud] {how}")));
        let game_repo = state.game_repo.as_ref();
        let saved = async {
            // Now, because another game can have taken the ID during the copy. The ROM does not have it
            let id = new_game::free_id(game_repo, &title).await?;
            let mut game = Game {
                title_id: inspection.title_id,
                rom_path: Some(rom.uri.clone()),
                rom_file_name: Some(self.file_name.clone()),
                rom_size_bytes: size_bytes,
                rom_encrypted: is_encrypted,
                improvements: vec![new_game::CLOUD_HINT.to_string()],
                logs,
                ..Game::new(id, adapter.id(), title)
            };
            new_game::save(game_repo, &mut game).await
        }
        .await;
        match &saved {
            Ok(game) => state.cloud_deletions.keep_rom(game).await,
            // It keeps the file if the game was saved in spite of the error
            Err(_) => files.delete(&rom).await,
        }
        let game = new_game::announce(state, saved?, self.auto_recompile).await;
        app_logger::info(
            "webdav_import::run",
            &format!("imported {} -> game={} title_id={}. {how}", self.source, game.id, game.title_id),
        );
        Ok(game.id)
    }
}

#[async_trait]
impl TransferTarget for NewRom<'_> {
    async fn set_step(&self, step: CloudImportStep) {
        self.import.run.update(|import| import.step = step).await;
    }

    async fn new_file(&self, step: CloudImportStep) -> NewFile {
        let rom = self.import.transfer.files.new_rom(&self.slug, &self.import.file_name);
        self.import
            .run
            .update(|import| {
                import.step = step;
                import.rom_path = Some(rom.uri.clone());
            })
            .await;
        rom
    }
}
