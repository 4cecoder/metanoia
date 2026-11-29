/// Errors from folding events or from the insights database.
#[derive(Debug, thiserror::Error)]
pub enum InsightsError {
    #[error("insights database: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("insights state json: {0}")]
    Json(#[from] serde_json::Error),
    /// Incremental events must not precede the stored high-water mark.
    #[error("event at {got} ms precedes the high-water mark {last} ms")]
    OutOfOrder { last: i64, got: i64 },
}
