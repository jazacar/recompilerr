use axum::extract::State;
use axum::Json;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::api::auth_middleware::AdminUser;
use crate::api::error::ApiError;
use crate::api::handlers::cloud_handler::enabled_provider;
use crate::data::model::app_settings::AppSettings;
use crate::data::model::cloud_config::CloudConfig;
use crate::data::model::cloud_provider_id::CloudProviderId;
use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::webdav_config::WebdavConfig;
use crate::data::model::webdav_test_step::WebdavTestStep;
use crate::di::app_state::AppState;
use crate::engine::cloud::webdav::account_path::AccountPath;
use crate::engine::cloud::webdav::storage_path::StorageRoot;
use crate::engine::cloud::webdav::webdav_credentials::WebdavCredentials;
use crate::engine::cloud::webdav::webdav_provider::{cannot_export_yet, WebdavTarget};
use crate::engine::cloud::webdav::webdav_storage::{KnownRom, MissingStorageId, WebdavStorage};
use crate::engine::storage::storage_scope::StorageScope;
use crate::engine::storage::storage_switch::WEBDAV_FILES;
use crate::util::app_logger;
use crate::util::secret::Secret;

const DEFAULT_ROOT_FOLDER: &str = "Recompilerr";

/// The optional fields keep the saved value if the address has the same server as the saved one and
/// the user is also the same.
#[derive(Deserialize, ToSchema)]
pub struct WebdavConnectRequest {
    /// Address of the files of the user. `http://` is allowed, but it has no encryption
    pub url: String,
    pub username: String,
    /// It must be typed again if the server or the user change (`cloud_password_required`)
    pub password: Option<String>,
    /// Path of the folder of Recompilerr in the account. `Recompilerr` if there is no saved one
    pub root_folder: Option<String>,
    /// PEM text of the authority that signed the certificate of the server. Empty to remove it
    pub ca_certificate: Option<String>,
    /// Stores new files with the ZIP password, which must be set to use the storage. False if there is
    /// no saved value
    pub encrypt_files: Option<bool>,
    /// Without it, a root folder that does not exist is an error (`cloud_root_folder_missing`)
    #[serde(default)]
    pub create_root_folder: bool,
    /// Answer to `cloud_storage_id_missing`
    pub missing_id_action: Option<WebdavMissingIdAction>,
}

/// What to do with a storage in use that has lost its `storage-id` file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum WebdavMissingIdAction {
    /// It is the storage of the `storage_id` parameter of the error: its games are shown again. Without
    /// that parameter, the answer is the same error
    Restore,
    /// Use it as a new storage. The files in it stay, but their games are not shown
    StartNew,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct WebdavConnectResponse {
    pub settings: AppSettings,
    /// False if this server already knew the storage, or if it has files of Recompilerr
    pub is_new_storage: bool,
    /// The address has no encryption: show a warning, because the password can be read in the network
    pub insecure_http: bool,
    /// The steps of the connection test, in order. All of them worked
    pub steps: Vec<WebdavTestStep>,
    pub storage_used_bytes: Option<u64>,
    /// Null if there is no limit, or if the server does not say it
    pub storage_limit_bytes: Option<u64>,
}

#[utoipa::path(
    post,
    path = "/api/v1/cloud/webdav/connect",
    tag = "Cloud",
    request_body = WebdavConnectRequest,
    responses(
        (status = 200, description = "Tested, saved and active. The storage mode does not change, and the connection with another provider stays saved", body = WebdavConnectResponse),
        (status = 400, description = "The connection test failed and nothing was saved. `step` says where. Or the storage would be in use with encryption and without a ZIP password (`cloud_zip_password_missing`)"),
        (status = 409, description = "It needs an answer (`cloud_root_folder_missing`, `cloud_storage_id_missing`), or the storage would change while there is work in progress (`storage_busy_builds`, `storage_busy_upload`, `storage_busy_work`). If the work starts during the connection test, an empty storage can stay on the WebDAV server: the next try uses it")
    )
)]
pub async fn connect_webdav(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Json(req): Json<WebdavConnectRequest>,
) -> Result<Json<WebdavConnectResponse>, ApiError> {
    let provider = enabled_provider(&state, CloudProviderId::Webdav)?;
    let provider = provider
        .webdav()
        .ok_or_else(|| ApiError::internal("the WebDAV provider is not the expected one"))?;
    let cloud = state.settings_repo.get_settings().await?.cloud;
    let scope = StorageScope::active(&cloud);
    let known_id = cloud.webdav.as_ref().map(|saved| saved.storage_id);
    let restores = req.missing_id_action == Some(WebdavMissingIdAction::Restore);
    let (mut target, config) = target_of(req, cloud.webdav.clone())?;
    // Of any storage, also one from before the last. A new ID would hide them without a word
    if target.if_missing == (MissingStorageId::CreateIfUnused { known: None })
        && !known_roms(&state, WEBDAV_FILES).await?.is_empty()
    {
        target.if_missing = MissingStorageId::Ask;
    }
    // Before the test. Again when it is saved, because the settings can change meanwhile
    let active_provider = CloudProviderId::Webdav;
    CloudConfig { active_provider, webdav: Some(config.clone()), ..cloud }.require_zip_password()?;
    // Before the server has anything new. If work starts during the test, or the settings cannot be
    // saved, an empty storage stays there: deleting it is not safe, because another server can already
    // use it. The next try finds it
    let is_active = target.if_missing.known().is_some_and(|id| scope == StorageScope::Webdav(id));
    if scope != StorageScope::Local && !is_active {
        state.storage_switch.require_no_work().await?;
    }

    let password = config.password.clone();
    let report = match (provider.connect(target.clone()).await, known_id) {
        (Err(error), Some(id)) if error.code == ErrorCode::CloudStorageIdMissing => {
            let storage = provider.open(&target.credentials, &target.root, id)?;
            let is_same = is_last_storage(&state, &storage).await?;
            if !(is_same && restores) {
                return Err(missing_id_of(error, is_same.then_some(id)).into());
            }
            let if_missing = MissingStorageId::Restore(id);
            provider.connect(WebdavTarget { if_missing, ..target }).await?
        }
        (result, _) => result?,
    };

    let is_new_storage = report.is_new_storage && known_id != Some(report.storage_id);
    let config = WebdavConfig { storage_id: report.storage_id, password, ..config };
    let insecure_http = config.is_insecure_http();
    let settings = state
        .storage_switch
        .update_settings(|settings| {
            settings.cloud.webdav = Some(config);
            settings.cloud.activate(CloudProviderId::Webdav);
            settings.cloud.require_zip_password()
        })
        .await?;
    app_logger::info(
        "webdav_handler::connect_webdav",
        &format!(
            "connected provider=webdav storage={} new={}",
            report.storage_id, is_new_storage
        ),
    );
    if insecure_http {
        app_logger::warn(
            "webdav_handler::connect_webdav",
            "the address of the WebDAV server is http://, so its password is sent without encryption",
        );
    }
    Ok(Json(WebdavConnectResponse {
        settings,
        is_new_storage,
        insecure_http,
        steps: report.steps,
        storage_used_bytes: report.used_bytes,
        storage_limit_bytes: report.limit_bytes,
    }))
}

/// Whether the folder has files of the last storage. Its ID alone says nothing: the folder can be another
/// one, or one where a disk is not mounted.
pub(super) async fn is_last_storage(
    state: &AppState,
    storage: &WebdavStorage,
) -> Result<bool, CodedError> {
    let scope = StorageScope::Webdav(storage.id());
    let roms = known_roms(state, &scope.uri_prefix().unwrap_or_default()).await?;
    let step = |error: CodedError| error.with("step", WebdavTestStep::StorageId.as_str());
    storage.has_any_rom(&roms).await.map_err(step)
}

/// The ROMs of the database whose URI starts with `prefix`, with their path after it.
async fn known_roms(state: &AppState, prefix: &str) -> Result<Vec<KnownRom>, CodedError> {
    let games = state.game_repo.list(None, None, None, None).await;
    let games = games.map_err(|e| CodedError::internal(format!("could not read the games: {e}")))?;
    let roms = games
        .iter()
        .filter_map(|game| {
            let relative_path = game.rom_path.as_deref()?.strip_prefix(prefix)?.to_string();
            let size_bytes = (!game.rom_encrypted).then_some(game.rom_size_bytes);
            Some(KnownRom { relative_path, size_bytes })
        })
        .collect();
    Ok(roms)
}

/// `cloud_storage_id_missing` with the ID that can be restored, if there is one.
pub(super) fn missing_id_of(error: CodedError, restorable: Option<Uuid>) -> CodedError {
    match restorable {
        Some(id) => error.with("storage_id", id.to_string().as_str()),
        None => error,
    }
}

/// For the exports, until the server can do them in WebDAV (#163).
pub(super) fn refuse_games_in_webdav(scope: StorageScope) -> Result<(), CodedError> {
    match scope.webdav_storage() {
        Some(_) => Err(cannot_export_yet()),
        None => Ok(()),
    }
}

/// What to connect, and what to save if it works. The ID in the second one is still the old one.
fn target_of(
    req: WebdavConnectRequest,
    saved: Option<WebdavConfig>,
) -> Result<(WebdavTarget, WebdavConfig), CodedError> {
    let username = req.username.trim();
    if username.is_empty() {
        return Err(CodedError::new(ErrorCode::InvalidRequest, "Enter the user of the WebDAV server."));
    }
    let credentials = |password: Secret, certificate: Option<String>| {
        WebdavCredentials::new(&req.url, username, password, certificate)
    };
    let url = credentials(Secret::new(""), None)?.url().clone();
    // The password that the server keeps is only for where it was typed: with another address, whoever
    // can change the settings could send it to a server of their own
    let known_id = saved.as_ref().map(|saved| saved.storage_id);
    let same = saved.filter(|saved| {
        let saved_url = reqwest::Url::parse(&saved.url);
        saved.username == username && saved_url.is_ok_and(|saved| saved.origin() == url.origin())
    });

    let typed = req.password.filter(|password| !password.is_empty()).map(Secret::new);
    let saved_password = || same.as_ref().and_then(|saved| saved.password.clone());
    let password = typed.or_else(saved_password).ok_or_else(|| {
        CodedError::new(
            ErrorCode::CloudPasswordRequired,
            "Enter the password. The saved one is only used with the server and the user that it was typed for.",
        )
    })?;
    let certificate = match req.ca_certificate.as_deref().map(str::trim) {
        Some("") => None,
        Some(pem) => Some(pem.to_string()),
        None => same.as_ref().and_then(|saved| saved.ca_certificate.clone()),
    };
    let root = match req.root_folder.as_deref().map(str::trim).filter(|folder| !folder.is_empty()) {
        Some(folder) => AccountPath::parse(folder)?,
        None => {
            let saved_root = same.as_ref().map(|saved| saved.root_folder.as_str());
            AccountPath::parse(saved_root.unwrap_or(DEFAULT_ROOT_FOLDER))?
        }
    };

    let saved_encryption = same.as_ref().is_some_and(|saved| saved.encrypt_files);

    let if_missing = match (req.missing_id_action, known_id) {
        (Some(WebdavMissingIdAction::StartNew), _) => MissingStorageId::StartNew,
        // Only after looking for the files of that storage in the folder
        (Some(WebdavMissingIdAction::Restore), Some(id)) => {
            MissingStorageId::CreateIfUnused { known: Some(id) }
        }
        (Some(WebdavMissingIdAction::Restore), None) => {
            return Err(CodedError::new(
                ErrorCode::InvalidRequest,
                "The server does not know the ID of this storage, so it cannot restore it.",
            ))
        }
        (None, _) => {
            // An empty folder in the place of a storage means that its disk is not mounted. In another
            // place, that depends on the games
            let known = same.filter(|saved| {
                saved.url == url.as_str() && saved.root_folder == root.to_string()
            });
            MissingStorageId::CreateIfUnused { known: known.map(|saved| saved.storage_id) }
        }
    };
    let credentials = credentials(password.clone(), certificate.clone())?;
    let config = WebdavConfig {
        url: url.to_string(),
        username: username.to_string(),
        root_folder: root.to_string(),
        storage_id: known_id.unwrap_or_default(),
        ca_certificate: certificate,
        encrypt_files: req.encrypt_files.unwrap_or(saved_encryption),
        password: Some(password),
    };
    let target = WebdavTarget {
        credentials,
        root: StorageRoot::new(root),
        can_create_root: req.create_root_folder,
        if_missing,
    };
    Ok((target, config))
}
