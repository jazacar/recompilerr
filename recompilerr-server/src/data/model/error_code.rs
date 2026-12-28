use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Stable identifier of an API error, for clients that react to it or translate it. The HTTP status
/// gives the category, and each code always has the same one. New codes can appear in any version:
/// show the `error` text for the ones that you do not know.
///
/// Codes with values in `params`:
/// - `username_too_short`, `password_too_short`, `zip_password_too_short`: `min` (characters)
/// - `username_taken`: `username`
/// - `too_many_login_attempts`: `retry_after_secs`
/// - `console_not_enabled`: `console` (name)
/// - `firmware_invalid`: `console` (name)
/// - `firmware_too_large`: `max_gib`
/// - `rom_format_unsupported`: `format` (extension of the file, without the dot)
/// - `cover_too_large`: `max_mib`
/// - `chunk_too_large`: `max_mib`
/// - `chunk_offset_invalid`: `offset`, `uploaded_bytes`
/// - `upload_incomplete`: `uploaded_bytes`, `total_bytes`
/// - `target_not_enabled`: `target` (name)
/// - `check_frequency_invalid`, `retention_invalid`: `allowed` (list separated by commas)
/// - `api_token_name_too_long`: `max` (characters)
/// - `cloud_provider_not_enabled`: `provider` (name)
/// - `cloud_server_unsupported`: `step` (what the storage server does not do)
/// - `cloud_root_folder_missing`: `folder` (path in the account)
/// - `cloud_storage_id_missing`: `storage_id` (the one of the last connected storage,
///   only if the folder has some of its ROMs, so it can be restored)
/// - All the errors of a WebDAV connection test: `step` (see `WebdavTestStep`)
/// - `cloud_import_running`: `import_id` (see `GET /api/v1/cloud/imports`)
/// - `cloud_export_running`: `export_id` (see `GET /api/v1/cloud/exports`)
/// - `storage_busy_builds`, `zip_password_in_use`: `count`
/// - `disk_space_insufficient`, `disk_space_reserved`: `missing_bytes`
/// - `language_not_found`: `code` (requested language code)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    // General
    /// The details are only in the `error` text and in the log of the server
    InternalError,
    DatabaseBusy,
    /// Malformed body, form or header
    InvalidRequest,
    RequestTooLarge,
    NotFound,
    /// Requested language translation file is missing or invalid
    LanguageNotFound,
    AlreadyExists,

    // Session and accounts
    SessionMissing,
    SessionInvalid,
    AccountDisabled,
    AdminRequired,
    InvalidCredentials,
    TooManyLoginAttempts,
    CurrentPasswordIncorrect,
    SetupAlreadyDone,
    UsernameTooShort,
    UsernameTaken,
    PasswordTooShort,
    UserNotFound,
    CannotDemoteSelf,
    CannotDisableSelf,
    CannotDeleteSelf,

    // Consoles
    ConsoleNotFound,
    ConsoleUnsupported,
    ConsoleNotEnabled,
    /// `auto` was asked for, and the names in the archive do not tell the console. Send the request again
    /// with one
    ConsoleUndetermined,
    KeysFileMissing,
    KeysFileInvalid,
    KeysFileEmpty,
    FirmwareFileMissing,
    /// The archive has no system files of this console
    FirmwareInvalid,
    /// It has a password
    FirmwareEncrypted,
    /// It has links, paths that lead outside, repeated names, too many files or too much data
    FirmwareUnsafe,
    FirmwareTooLarge,

    // Games and builds
    GameNotFound,
    GameTitleEmpty,
    /// It is being searched or built, or it waits for that
    GameBusy,
    CoverMissing,
    CoverTooLarge,
    CoverFormatUnsupported,
    CoverNotFound,
    /// The online search found nothing
    CoverNotFoundOnline,
    TargetsEmpty,
    TargetNotEnabled,
    TargetsAlreadyBuilt,
    NoActiveBuild,
    BuildNotFound,
    BuildFileMissing,
    /// It is being exported
    BuildInUse,
    BuildLogNotFound,
    PendingUploadNotFound,
    /// The link has expired, is for another file, or its user can no longer download it
    DownloadLinkInvalid,

    // ROM files and uploads
    FileNotZip,
    ZipInvalid,
    ZipEmpty,
    /// Every file in the archive is a document, a picture or something else that is not a game
    ZipWithoutGame,
    /// `auto` was asked for, and the game is of a console that Recompilerr does not know
    RomFormatUnsupported,
    /// The file is encrypted, and Settings has no password for it
    ZipPasswordRequired,
    ZipPasswordIncorrect,
    UploadNotFound,
    UploadEmpty,
    UploadIncomplete,
    /// The upload is already being finalized
    UploadAlreadyCompleting,
    /// The upload has already been completed
    UploadAlreadyCompleted,
    /// The storage mode changed since the upload started
    UploadStorageChanged,
    ChunkTooLarge,
    ChunkOffsetInvalid,
    /// The file does not fit in the disk of the server, not even without build caches
    DiskSpaceInsufficient,
    /// The file does not fit now, because running work or a build that waits needs that space
    DiskSpaceReserved,
    /// Running work changes the space that it needs all the time. It can work at the next try
    DiskBusy,

    // Settings
    OpencodeModelInvalid,
    /// Consumer subscription OAuth tokens (e.g. `sk-ant-oat*`) are prohibited in API mode
    AiConsumerOauthTokenProhibited,
    /// Per-user AI agent settings are disabled while the admin enforces `global` mode
    AiPerUserDisabled,
    /// In `per_user` mode, the requesting user has not configured a valid personal AI agent
    UserAiNotConfigured,
    CheckFrequencyInvalid,
    RetentionInvalid,
    TargetOsRequired,
    ZipPasswordTooShort,
    /// Games in WebDAV need the current ZIP password
    ZipPasswordInUse,
    ApiTokenNameEmpty,
    ApiTokenNameTooLong,
    ApiTokenExpirationInvalid,
    ApiTokenNotFound,
    /// `RECOMPILERR_FORCE_AUTH=true` prevents disabling API authentication
    ApiAuthLockedByConfig,

    // Cloud and storage mode
    CloudProviderUnavailable,
    CloudProviderNotEnabled,
    /// The provider refused the operation or could not be reached. Its answer is in the `error` text
    CloudProviderError,
    CloudClientIdMissing,
    CloudClientSecretMissing,
    CloudRefreshTokenMissing,
    /// Managed one-click OAuth broker is not configured or disabled on this server
    CloudOauthBrokerUnavailable,
    /// OAuth authorization state is missing, expired, or has already been consumed
    CloudOauthStateInvalid,
    /// Google Picker is not configured for the active cloud connection
    CloudPickerUnavailable,
    CloudNotConnected,
    /// Files are stored in the cloud only with this password, which is not configured
    CloudZipPasswordMissing,
    /// The storage server rejects the user or the password
    CloudCredentialsRejected,
    /// The user of the storage server cannot do this there
    CloudPermissionDenied,
    CloudFileNotFound,
    /// The storage server limits the size of an upload
    CloudFileTooLarge,
    CloudFileLocked,
    CloudStorageFull,
    /// No answer, or one that says to try later
    CloudUnreachable,
    /// The address leads to another one, which is never followed
    CloudRedirectRefused,
    CloudUrlInvalid,
    /// The address works, but it is not of a WebDAV folder
    CloudUrlNotWebdav,
    /// The address of a Nextcloud server without the user whose files they are
    CloudUrlIncomplete,
    /// The saved password is only for the server and the user that it was typed for
    CloudPasswordRequired,
    /// Files can be uploaded but not renamed. A proxy that adds HTTPS usually causes it
    CloudRenameFailed,
    CloudServerUnsupported,
    /// Repeat the request with `create_root_folder` to create it
    CloudRootFolderMissing,
    /// A file belongs to another storage, or the server now has another one
    CloudStorageMismatch,
    /// A storage in use has lost its `storage-id` file, or its disk is not mounted
    CloudStorageIdMissing,
    /// The `storage-id` file has other content
    CloudStorageIdInvalid,
    CloudStorageInactive,
    /// Not a failure: the import takes long and goes on without the request
    CloudImportRunning,
    /// Not a failure: the export takes long and goes on without the request
    CloudExportRunning,
    BuildInOtherCloud,
    StorageBusyBuilds,
    StorageBusyUpload,
    /// A search, an import, an export or a change to a game is running
    StorageBusyWork,
}
