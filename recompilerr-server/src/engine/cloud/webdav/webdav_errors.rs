use std::error::Error;

use reqwest::StatusCode;

use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;

/// The error of an answer that is not a success. What the server wrote in it is left out: it can
/// repeat the request, and nobody would translate it.
pub(super) fn status_error(method: &str, status: StatusCode) -> CodedError {
    let (code, message) = match status.as_u16() {
        300..=399 => (
            ErrorCode::CloudRedirectRefused,
            "The WebDAV address leads to another one. Enter the final address of the server",
        ),
        401 => (ErrorCode::CloudCredentialsRejected, "The WebDAV server rejected the user or the password"),
        403 => (ErrorCode::CloudPermissionDenied, "The WebDAV user has no permission to do this"),
        404 | 410 => (ErrorCode::CloudFileNotFound, "The file does not exist on the WebDAV server"),
        405 | 501 => {
            let message = format!("The WebDAV server does not accept {method} (HTTP {})", status.as_u16());
            return CodedError::new(ErrorCode::CloudServerUnsupported, message).with("step", method);
        }
        413 => (
            ErrorCode::CloudFileTooLarge,
            "The file is larger than what the WebDAV server accepts in one upload. Raise the limit in the server and in its proxy (APACHE_BODY_LIMIT in the image of Nextcloud), or put the file in the account in another way and import it without encryption",
        ),
        423 => (ErrorCode::CloudFileLocked, "The file is locked on the WebDAV server"),
        507 => (ErrorCode::CloudStorageFull, "The WebDAV server has no space left for this file"),
        408 | 429 | 502..=504 => {
            (ErrorCode::CloudUnreachable, "The WebDAV server is not available now")
        }
        _ => (ErrorCode::CloudProviderError, "The WebDAV server could not complete the request"),
    };
    CodedError::new(code, format!("{message} ({method}: HTTP {}).", status.as_u16()))
}

/// The error of a request without a complete answer.
pub(super) fn no_answer(method: &str, reason: &str) -> CodedError {
    CodedError::new(
        ErrorCode::CloudUnreachable,
        format!("The WebDAV server did not answer ({method}: {reason})."),
    )
}

/// `no_answer`, with the cause that the HTTP client gives. It never has the address, which includes
/// the name of the user on some servers.
pub(super) fn transport_error(method: &str, error: reqwest::Error) -> CodedError {
    let error = error.without_url();
    let mut reason = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        let text = cause.to_string();
        if !reason.contains(&text) {
            reason = format!("{reason}: {text}");
        }
        source = cause.source();
    }
    no_answer(method, &reason)
}

/// An answer that breaks the rules of the protocol, or that the server cannot work without.
pub(super) fn unsupported(step: &str, message: &str) -> CodedError {
    CodedError::new(ErrorCode::CloudServerUnsupported, message).with("step", step)
}

pub(super) fn provider_error(message: &str) -> CodedError {
    CodedError::new(ErrorCode::CloudProviderError, message)
}
