use std::path::Path;

#[derive(Debug, thiserror::Error)]
pub enum ContentError {
    #[error("io error at {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("sqlite error: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("invalid JSON in {path}: {message}")]
    Json { path: String, message: String },
    #[error("not a directory: {0}")]
    NotADirectory(String),
    #[error("invalid number {value:?} in {context}")]
    InvalidNumber { context: String, value: String },
    #[error("missing field {field} in {path}")]
    MissingField { path: String, field: &'static str },
    #[error("no rows with version {version:?} in {path}")]
    NoSourceRows { path: String, version: String },
    #[error("source database not found: {0}")]
    SourceNotFound(String),
}

pub type Result<T> = std::result::Result<T, ContentError>;

pub(crate) fn io_err(path: &Path) -> impl FnOnce(std::io::Error) -> ContentError + '_ {
    move |source| ContentError::Io {
        path: path.display().to_string(),
        source,
    }
}
