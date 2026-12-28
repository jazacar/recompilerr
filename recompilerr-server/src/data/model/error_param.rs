use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Value of an error message that changes each time
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(untagged)]
pub enum ErrorParam {
    Number(u64),
    Text(String),
}

impl From<u64> for ErrorParam {
    fn from(value: u64) -> Self {
        Self::Number(value)
    }
}

impl From<usize> for ErrorParam {
    fn from(value: usize) -> Self {
        Self::Number(value as u64)
    }
}

impl From<&str> for ErrorParam {
    fn from(value: &str) -> Self {
        Self::Text(value.to_string())
    }
}
