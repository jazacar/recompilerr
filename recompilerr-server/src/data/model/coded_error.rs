use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use utoipa::ToSchema;

use crate::data::model::error_code::ErrorCode;
use crate::data::model::error_param::ErrorParam;

/// An error that can reach a client: its code and its English text. Where only the text matters,
/// `?` turns it into a `String`. In JSON it is as the body of an error of the API.
#[derive(Debug, Clone, PartialEq, Eq, Error, Serialize, Deserialize, ToSchema)]
#[error("{message}")]
pub struct CodedError {
    pub code: ErrorCode,
    #[serde(rename = "error")]
    pub message: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[schema(required = false)]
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
