use thiserror::Error;

/// Failures surfaced to callers. Scrapers never swallow fetch errors.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum Error {
    #[error("HTTP {status} fetching {url}")]
    Http { status: u16, url: String },
    #[error("network failure fetching {url}: {message}")]
    Network { url: String, message: String },
    #[error("no definition found for Strong's {0}")]
    NoDefinition(String),
}

pub type Result<T> = std::result::Result<T, Error>;
