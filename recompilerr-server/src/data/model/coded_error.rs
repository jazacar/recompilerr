use std::collections::BTreeMap;

use thiserror::Error;

use crate::data::model::error_code::ErrorCode;
use crate::data::model::error_param::ErrorParam;

/// An error that can reach a client: its code and its English text. Where only the text matters,
/// `?` turns it into a `String`.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{message}")]
pub struct CodedError {
    pub code: ErrorCode,
    pub message: String,
    pub params: BTreeMap<String, ErrorParam>,
}

impl CodedError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            params: BTreeMap::new(),
        }
    }

    /// An error without a cause that the user can fix. The API writes its text to the log.
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InternalError, message)
    }

    /// Adds a value for the translated message. Never a secret, a token or a path of the server.
    pub fn with(mut self, name: &str, value: impl Into<ErrorParam>) -> Self {
        self.params.insert(name.to_string(), value.into());
        self
    }
}

impl From<CodedError> for String {
    fn from(err: CodedError) -> Self {
        err.message
    }
}
