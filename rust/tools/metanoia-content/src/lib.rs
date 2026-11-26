//! Pure-Rust port of the Python Bible content importers (`tools/bible/`).
//!
//! Modules mirror the Python sources:
//! - [`usfm`]: `parse_usfm` from `import_web.py` (footnote/xref stripping, verse folding).
//! - [`json_book`]: per-book JSON loader (`load_json_book`, `Books.json` ordering).
//! - [`web`]: WEB importer (`import_web.py`), USFM directory or per-book JSON directory.
//! - [`html`] and [`brenton`]: Brenton LXXE importer (`import_brenton_septuagint.py`).
//! - [`modernize`]: deterministic LXXE -> LXXM moderniser (`modernize_brenton.py`).
//! - [`db`]: shared SQLite schema and batched writes.

/// Compile a literal regex pattern once. Every pattern in this crate is a
/// compile-time constant exercised by the test suite, so the failure arm is
/// unreachable in practice.
#[allow(clippy::panic)]
pub(crate) fn literal_regex(pattern: &str) -> regex::Regex {
    match regex::Regex::new(pattern) {
        Ok(re) => re,
        Err(err) => panic!("invalid literal regex {pattern:?}: {err}"),
    }
}

/// `re!(r"...")` yields a cached `&'static Regex` for a literal pattern.
macro_rules! re {
    ($pat:expr) => {{
        static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        RE.get_or_init(|| crate::literal_regex($pat))
    }};
}
pub(crate) use re;

pub mod brenton;
pub mod db;
pub mod error;
pub mod html;
pub mod json_book;
pub mod modernize;
pub mod summary;
pub mod usfm;
pub mod web;

pub use error::ContentError;
pub use summary::{BookCount, Summary};
