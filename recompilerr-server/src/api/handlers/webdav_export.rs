use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;

use crate::api::auth_middleware::AuthUser;
use crate::api::error::ApiError;
use crate::api::handlers::cloud_handler::{build_file_missing, build_in_other_cloud};
use crate::api::handlers::webdav_transfer::{
    run_in_task, wait_for_end, TransferTarget, WebdavTransfer,
};
use crate::data::model::build_artifact::BuildArtifact;
use crate::data::model::cloud_config::CloudConfig;
use crate::data::model::cloud_export::CloudExport;
use crate::data::model::cloud_export_result::CloudExportResult;
use crate::data::model::cloud_import_step::CloudImportStep;
use crate::data::model::cloud_provider_id::CloudProviderId;
use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::user::User;
use crate::data::model::user_role::UserRole;
use crate::di::app_state::AppState;
use crate::engine::cloud::cloud_path::parse_cloud_uri;
use crate::engine::space::space_holder::SpaceHolder;
use crate::engine::storage::build_uses::BuildUse;
use crate::engine::storage::cloud_exports::{ExportRun, ExportStart};
use crate::engine::storage::storage_gate::StorageWork;
use crate::engine::storage::storage_scope::StorageScope;
use crate::engine::storage::webdav_files::{NewFile, WebdavFiles};
use crate::util::app_logger;

/// An export to WebDAV, with all that it needs to go on without its request.
struct WebdavExport {
    transfer: WebdavTransfer,
    run: ExportRun,
    build: BuildArtifact,
    username: String,
}

#[utoipa::path(
    get,
    path = "/api/v1/cloud/exports",
    tag = "Cloud",
    responses(
        (status = 200, description = "The exports to WebDAV that are running and the last ones that ended, the newest first. An administrator sees the ones of every user. Empty after a restart of the server, or if WebDAV is not the active storage mode", body = Vec<CloudExport>)
    )
)]
pub async fn list_cloud_exports(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
) -> Result<Json<Vec<CloudExport>>, ApiError> {
    let settings = state.settings_repo.get_settings().await?;
    let only_of = (user.role != UserRole::Admin).then_some(user.id.as_str());
    Ok(Json(match StorageScope::active(&settings.cloud).webdav_storage() {
        Some(storage_id) => state.cloud_exports.list(storage_id, only_of),
        None => Vec::new(),
    }))
}

/// Puts a build in the folder for exports, or joins the export of the same build that is running. It
/// answers with the file, if it is ready before a proxy would close the request.
pub(super) async fn export_to_webdav(
    state: AppState,
    build: BuildArtifact,
    using: BuildUse,
    is_background: bool,
    cloud: CloudConfig,
    work: StorageWork,
    user: User,
) -> Result<Response, ApiError> {
    let files = WebdavFiles::new(&state.cloud_registry, &state.cloud_deletions, &cloud)?;
    match StorageScope::of_file(&build.file_path) {
        StorageScope::Local if !Path::new(&build.file_path).exists() => return Err(build_file_missing()),
        StorageScope::Local => {}
        scope if scope == StorageScope::active(&cloud) => {}
        _ => return Err(build_in_other_cloud()),
    }
    let client_wait = files.storage().client_wait();
    let export = CloudExport {
        is_delivered: is_background,
        ..CloudExport::new(files.storage().id(), &build, cloud.encrypts_files(), user.id)
    };
    let export = match state.cloud_exports.start(export) {
        ExportStart::Known(export) => export,
        ExportStart::New(run) => {
            let export = run.watch();
            let holder = SpaceHolder::Export { file_name: build.file_name.clone() };
            let transfer = WebdavTransfer { state: state.clone(), files, cloud, holder, work };
            let export_task = WebdavExport { transfer, run, build, username: user.username };
            tokio::spawn(run_to_the_end(export_task, using));
            export
        }
    };

    if is_background {
        let export = export.borrow().clone();
        if !export.is_running() {
            state.cloud_exports.set_delivered(&export.id);
        }
        return Ok((StatusCode::ACCEPTED, Json(export)).into_response());
    }
    let running = export.borrow().clone();
    let Some(export) = wait_for_end(export, client_wait, |export| !export.is_running()).await else {
        return Err(still_running(&running));
    };
    if let Some(error) = export.error {
        return Err(error.into());
    }
    let result = export.result.ok_or_else(|| ApiError::internal("the export has no result"))?;
    state.cloud_exports.set_delivered(&export.id);
    Ok(Json(result).into_response())
}

fn still_running(export: &CloudExport) -> ApiError {
    let message = format!(
        "The export of {} takes long, so it goes on in the server. Export it again later to know how it \
         ended: while it runs, that does not start another one.",
        export.file_name
    );
    ApiError::new(ErrorCode::CloudExportRunning, message).with("export_id", export.id.as_str())
}

async fn run_to_the_end(export: WebdavExport, using: BuildUse) {
    let export = Arc::new(export);
    let result = run_in_task({
        let export = Arc::clone(&export);
        async move {
            let _using = using; // until its file is no longer needed
            export.run().await
        }
    })
    .await;
    export.run.finish(result);
}

impl WebdavExport {
    async fn run(&self) -> Result<CloudExportResult, CodedError> {
        let WebdavTransfer { state, files, cloud, .. } = &self.transfer;
        // A build that has the ZIP password keeps it, also if new files do not get it now
        let needs_password = cloud.encrypts_files() && !self.build.encrypted;
        let stored = match parse_cloud_uri(&self.build.file_path) {
            Some((_, file_id)) => {
                let source = files.storage().resolve(&file_id)?;
                let entry = files.storage().entry(&source).await?;
                self.transfer.store(&entry, needs_password, self).await?
            }
            None => {
                let local = Path::new(&self.build.file_path);
                self.transfer.upload_local(local, needs_password, self).await?
            }
        };
        if let Err(error) = state.cloud_deletions.release(&stored.file.uri).await {
            files.delete(&stored.file).await;
            return Err(error.into());
        }
        app_logger::info(
            "webdav_export::run",
            &format!(
                "user={} exported game={} artifact={} -> {} copied={}",
                self.username, self.build.game_id, self.build.id, stored.file.uri, stored.was_copied
            ),
        );
        Ok(CloudExportResult {
            provider_id: CloudProviderId::Webdav,
            file_id: stored.file.file_id,
            file_name: self.build.file_name.clone(),
            web_view_link: None,
            size_bytes: stored.size_bytes,
            encrypted_aes256: needs_password || self.build.encrypted,
        })
    }
}

#[async_trait]
impl TransferTarget for WebdavExport {
    async fn set_step(&self, step: CloudImportStep) {
        self.run.update(|export| export.step = step);
    }

    async fn new_file(&self, step: CloudImportStep) -> NewFile {
        self.set_step(step).await;
        self.transfer.files.new_export(&self.build.file_name)
    }
}
