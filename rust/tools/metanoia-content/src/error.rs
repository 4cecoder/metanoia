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
    #[error("unknown work {0:?} (not in the canon table)")]
    UnknownWork(String),
    #[error("file not found: {0}")]
    FileNotFound(String),
    #[error("witness {0:?} is not in the corpus witness registry")]
    UnknownWitness(String),
    #[error("witness {0:?} does not ship (its license does not allow redistribution)")]
    LicenseRefused(String),
    #[error("shard not found: {0}")]
    ShardNotFound(String),
    #[error("invalid shard {path}: {message}")]
    InvalidShard { path: String, message: String },
    #[error("json error: {0}")]
    Serde(#[from] serde_json::Error),
    #[error("asset pack error: {0}")]
    Asset(#[from] metanoia_assets::AssetError),
    #[error("user database error: {0}")]
    UserDb(#[from] metanoia_db::user::UserDbError),
    #[error("checksum mismatch for {id} at {path}: expected {expected}, got {actual}")]
    ChecksumMismatch {
        id: String,
        path: String,
        expected: String,
        actual: String,
    },
    #[error("offline mode: cached source {id:?} not found under {cache_dir}")]
    OfflineCacheMiss { id: String, cache_dir: String },
    #[error("download failed for {id} ({url}): {message}")]
    Download {
        id: String,
        url: String,
        message: String,
    },
    #[error("archive error at {path}: {message}")]
    Archive { path: String, message: String },
    #[error("manifest toml error: {0}")]
    Toml(#[from] toml::de::Error),
    #[error("sync pipeline error: {0}")]
    Sync(String),
}

impl From<metanoia_db::corpus::CorpusError> for ContentError {
    fn from(err: metanoia_db::corpus::CorpusError) -> Self {
        use metanoia_db::corpus::CorpusError as C;
        match err {
            C::Io { path, source } => ContentError::Io { path, source },
            C::Sql(e) => ContentError::Sql(e),
            C::ShardNotFound(p) => ContentError::ShardNotFound(p),
            C::InvalidShard { path, message } => ContentError::InvalidShard { path, message },
            C::UnknownWitness(w) => ContentError::UnknownWitness(w),
        }
    }
}

pub type Result<T> = std::result::Result<T, ContentError>;

pub(crate) fn io_err(path: &Path) -> impl FnOnce(std::io::Error) -> ContentError + '_ {
    move |source| ContentError::Io {
        path: path.display().to_string(),
        source,
    }
}
