use thiserror::Error;

use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;
use crate::util::app_logger;

#[derive(Debug, Error)]
pub enum RepoError {
    #[error("not found: {0}")]
    NotFound(String),
    #[error("not found: {0}")]
    GameNotFound(String),
    #[error("conflict: {0}")]
    Conflict(String),
    /// The database could not be locked in time. The same operation can succeed later.
    #[error("database busy: {0}")]
    Busy(String),
    #[error("database error: {0}")]
    Database(String),
}

const SQLITE_BUSY: i32 = 5;
const SQLITE_LOCKED: i32 = 6;

fn is_busy_code(code: &str) -> bool {
    // The low byte of an extended SQLite code is its primary code
    code.parse::<i32>()
        .is_ok_and(|c| matches!(c & 0xff, SQLITE_BUSY | SQLITE_LOCKED))
}

impl From<RepoError> for CodedError {
    fn from(err: RepoError) -> Self {
        match err {
            RepoError::GameNotFound(m) => Self::new(ErrorCode::GameNotFound, m),
            RepoError::NotFound(m) => Self::new(ErrorCode::NotFound, m),
            RepoError::Conflict(m) => Self::new(ErrorCode::AlreadyExists, m),
            RepoError::Busy(m) => {
                app_logger::warn("CodedError::from", &m);
                let message = "the server is busy, please try again in a few seconds";
                Self::new(ErrorCode::DatabaseBusy, message)
            }
            RepoError::Database(m) => Self::internal(m),
        }
    }
}

impl From<sqlx::Error> for RepoError {
    fn from(err: sqlx::Error) -> Self {
        match &err {
            sqlx::Error::Database(db_err) if db_err.is_unique_violation() => {
                RepoError::Conflict(db_err.message().to_string())
            }
            sqlx::Error::Database(db_err) if db_err.code().is_some_and(|c| is_busy_code(&c)) => {
                RepoError::Busy(err.to_string())
            }
            // Every connection is waiting for the same lock
            sqlx::Error::PoolTimedOut => RepoError::Busy(err.to_string()),
            sqlx::Error::RowNotFound => RepoError::NotFound("record not found".to_string()),
            _ => RepoError::Database(err.to_string()),
        }
    }
}
