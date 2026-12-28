use std::collections::BTreeMap;

use axum::extract::multipart::MultipartError;
use axum::extract::rejection::JsonRejection;
use axum::http::header::RETRY_AFTER;
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Serialize;
use utoipa::ToSchema;

use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::error_param::ErrorParam;
use crate::data::repo::repo_error::RepoError;
use crate::util::app_logger;

const DATABASE_BUSY_RETRY_SECS: u64 = 5;

/// Body of every error. The HTTP status gives its category.
#[derive(Debug, Serialize, ToSchema)]
pub struct ErrorBody {
    /// Text in English, for clients without a message of their own for the code
    pub error: String,
    pub code: ErrorCode,
    /// Values for a translated message. Each code documents its own; absent if it has none.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    #[schema(required = false)]
    pub params: BTreeMap<String, ErrorParam>,
}

/// The error of a request. Its HTTP status depends only on its code.
#[derive(Debug)]
pub struct ApiError {
    error: CodedError,
    retry_after_secs: Option<u64>,
}

impl ApiError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        CodedError::new(code, message).into()
    }

    /// See `CodedError::with`.
    pub fn with(mut self, name: &str, value: impl Into<ErrorParam>) -> Self {
        self.error = self.error.with(name, value);
        self
    }

    pub fn message(&self) -> &str {
        &self.error.message
    }

    pub fn into_coded_error(self) -> CodedError {
        self.error
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InternalError, message)
    }

    pub fn invalid_request(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidRequest, message)
    }

    pub fn cloud_provider(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::CloudProviderError, message)
    }

    pub fn too_many_login_attempts(retry_after_secs: u64) -> Self {
        let message = format!(
            "too many failed login attempts, try again in {} seconds",
            retry_after_secs
        );
        let error = CodedError::new(ErrorCode::TooManyLoginAttempts, message)
            .with("retry_after_secs", retry_after_secs);
        Self { error, retry_after_secs: Some(retry_after_secs) }
    }

    pub fn from_multipart(context: &str, err: MultipartError) -> Self {
        let code = if err.status() == StatusCode::PAYLOAD_TOO_LARGE {
            ErrorCode::RequestTooLarge
        } else {
            ErrorCode::InvalidRequest
        };
        Self::new(code, format!("{}: {}", context, err))
    }
}

impl From<JsonRejection> for ApiError {
    fn from(rejection: JsonRejection) -> Self {
        let code = if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
            ErrorCode::RequestTooLarge
        } else {
            ErrorCode::InvalidRequest
        };
        Self::new(code, rejection.body_text())
    }
}

fn status_of(code: ErrorCode) -> StatusCode {
    match code {
        ErrorCode::InvalidRequest
        | ErrorCode::UsernameTooShort
        | ErrorCode::PasswordTooShort
        | ErrorCode::CannotDemoteSelf
        | ErrorCode::CannotDisableSelf
        | ErrorCode::CannotDeleteSelf
        | ErrorCode::ConsoleUnsupported
        | ErrorCode::ConsoleNotEnabled
        | ErrorCode::KeysFileMissing
        | ErrorCode::KeysFileInvalid
        | ErrorCode::KeysFileEmpty
        | ErrorCode::FirmwareFileMissing
        | ErrorCode::FirmwareInvalid
        | ErrorCode::FirmwareEncrypted
        | ErrorCode::FirmwareUnsafe
        | ErrorCode::GameTitleEmpty
        | ErrorCode::CoverMissing
        | ErrorCode::CoverFormatUnsupported
        | ErrorCode::TargetsEmpty
        | ErrorCode::TargetNotEnabled
        | ErrorCode::FileNotZip
        | ErrorCode::ZipInvalid
        | ErrorCode::ZipEmpty
        | ErrorCode::ZipWithoutGame
        | ErrorCode::RomFormatUnsupported
        | ErrorCode::ZipPasswordRequired
        | ErrorCode::ZipPasswordIncorrect
        | ErrorCode::UploadEmpty
        | ErrorCode::UploadIncomplete
        | ErrorCode::ChunkOffsetInvalid
        | ErrorCode::OpencodeModelInvalid
        | ErrorCode::AiConsumerOauthTokenProhibited
        | ErrorCode::UserAiNotConfigured
        | ErrorCode::CheckFrequencyInvalid
        | ErrorCode::RetentionInvalid
        | ErrorCode::TargetOsRequired
        | ErrorCode::ZipPasswordTooShort
        | ErrorCode::ApiTokenNameEmpty
        | ErrorCode::ApiTokenNameTooLong
        | ErrorCode::ApiTokenExpirationInvalid
        | ErrorCode::CloudProviderUnavailable
        | ErrorCode::CloudProviderNotEnabled
        | ErrorCode::CloudProviderError
        | ErrorCode::CloudClientIdMissing
        | ErrorCode::CloudClientSecretMissing
        | ErrorCode::CloudRefreshTokenMissing
        | ErrorCode::CloudOauthBrokerUnavailable
        | ErrorCode::CloudOauthStateInvalid
        | ErrorCode::CloudPickerUnavailable
        | ErrorCode::CloudNotConnected
        | ErrorCode::CloudZipPasswordMissing
        | ErrorCode::BuildInOtherCloud
        // Also when the storage server answers 401: for a client, that status ends its session
        | ErrorCode::CloudCredentialsRejected
        | ErrorCode::CloudPermissionDenied
        | ErrorCode::CloudFileNotFound
        | ErrorCode::CloudFileTooLarge
        | ErrorCode::CloudFileLocked
        | ErrorCode::CloudStorageFull
        | ErrorCode::CloudUnreachable
        | ErrorCode::CloudRedirectRefused
        | ErrorCode::CloudUrlInvalid
        | ErrorCode::CloudUrlNotWebdav
        | ErrorCode::CloudUrlIncomplete
        | ErrorCode::CloudPasswordRequired
        | ErrorCode::CloudRenameFailed
        | ErrorCode::CloudServerUnsupported => StatusCode::BAD_REQUEST,

        ErrorCode::SessionMissing
        | ErrorCode::SessionInvalid
        | ErrorCode::AccountDisabled
        | ErrorCode::InvalidCredentials
        | ErrorCode::CurrentPasswordIncorrect => StatusCode::UNAUTHORIZED,

        ErrorCode::AdminRequired
        | ErrorCode::AiPerUserDisabled
        | ErrorCode::DownloadLinkInvalid => StatusCode::FORBIDDEN,

        ErrorCode::NotFound
        | ErrorCode::LanguageNotFound
        | ErrorCode::UserNotFound
        | ErrorCode::ConsoleNotFound
        | ErrorCode::GameNotFound
        | ErrorCode::CoverNotFound
        | ErrorCode::CoverNotFoundOnline
        | ErrorCode::BuildNotFound
        | ErrorCode::BuildFileMissing
        | ErrorCode::BuildLogNotFound
        | ErrorCode::PendingUploadNotFound
        | ErrorCode::UploadNotFound
        | ErrorCode::ApiTokenNotFound => StatusCode::NOT_FOUND,

        ErrorCode::AlreadyExists
        | ErrorCode::SetupAlreadyDone
        | ErrorCode::UsernameTaken
        | ErrorCode::GameBusy
        | ErrorCode::BuildInUse
        | ErrorCode::ConsoleUndetermined
        | ErrorCode::TargetsAlreadyBuilt
        | ErrorCode::NoActiveBuild
        | ErrorCode::UploadAlreadyCompleting
        | ErrorCode::UploadAlreadyCompleted
        | ErrorCode::UploadStorageChanged
        | ErrorCode::CloudStorageInactive
        | ErrorCode::CloudImportRunning
        | ErrorCode::CloudExportRunning
        | ErrorCode::CloudRootFolderMissing
        | ErrorCode::CloudStorageMismatch
        | ErrorCode::CloudStorageIdMissing
        | ErrorCode::CloudStorageIdInvalid
        | ErrorCode::StorageBusyBuilds
        | ErrorCode::StorageBusyUpload
        | ErrorCode::StorageBusyWork
        | ErrorCode::ZipPasswordInUse
        | ErrorCode::ApiAuthLockedByConfig => StatusCode::CONFLICT,

        ErrorCode::RequestTooLarge
        | ErrorCode::CoverTooLarge
        | ErrorCode::ChunkTooLarge
        | ErrorCode::FirmwareTooLarge => StatusCode::PAYLOAD_TOO_LARGE,
        ErrorCode::TooManyLoginAttempts => StatusCode::TOO_MANY_REQUESTS,
        ErrorCode::DatabaseBusy => StatusCode::SERVICE_UNAVAILABLE,
        ErrorCode::DiskSpaceInsufficient | ErrorCode::DiskSpaceReserved | ErrorCode::DiskBusy => {
            StatusCode::INSUFFICIENT_STORAGE
        }
        ErrorCode::InternalError => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let CodedError { code, message, params } = self.error;
        if code == ErrorCode::InternalError {
            // Clients can show a general message instead of this text
            app_logger::error("ApiError::into_response", &message);
        }
        let body = ErrorBody { error: message, code, params };
        let mut response = (status_of(code), Json(body)).into_response();
        if let Some(secs) = self.retry_after_secs {
            response.headers_mut().insert(RETRY_AFTER, HeaderValue::from(secs));
        }
        response
    }
}

impl From<CodedError> for ApiError {
    fn from(error: CodedError) -> Self {
        let is_busy = error.code == ErrorCode::DatabaseBusy;
        Self { error, retry_after_secs: is_busy.then_some(DATABASE_BUSY_RETRY_SECS) }
    }
}

impl From<RepoError> for ApiError {
    fn from(err: RepoError) -> Self {
        CodedError::from(err).into()
    }
}
