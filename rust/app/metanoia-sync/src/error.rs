use crate::op::OpId;

/// Errors from the sync core. Every variant is recoverable by the caller;
/// none of them leave a log or database half-written.
#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error("invalid sync data: {0}")]
    Invalid(String),
    #[error("op {0:?} already exists with different content")]
    Conflict(OpId),
    #[error("malformed frame: {0}")]
    Frame(String),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Sql(#[from] rusqlite::Error),
}
