//! Pure-Rust port of the Python Bible content importers (`tools/bible/`).
//!
//! Modules mirror the Python sources:
//! - [`usfm`]: `parse_usfm` from `import_web.py` (footnote/xref stripping, verse folding).
//! - [`json_book`]: per-book JSON loader (`load_json_book`, `Books.json` ordering).
//! - [`web`]: WEB importer (`import_web.py`), USFM directory or per-book JSON directory.
//! - [`html`] and [`brenton`]: Brenton LXXE importer (`import_brenton_septuagint.py`).
//! - [`modernize`]: deterministic LXXE -> LXXM moderniser (`modernize_brenton.py`).
//! - [`db`]: shared SQLite schema and batched writes.
//! - [`split`], [`user_split`], [`migrate`], [`recover`], [`fts`], [`strongs`]:
//!   DB-side tools (`split_db.py`, `split_user_data_db.py`,
//!   `migrate_add_interlinear_source.py`, `recover_missing.py`, plus new FTS and
//!   strongs normalisation). Goldens: `tests/golden/db/`.
//! - [`pack`]: versioned content pack (`bible.db` + voices + WAVs) via `metanoia-assets`.
//! - [`shard`]: volatility-split corpus shards (`core.db`, `witness-<id>.db`, `analysis.db`)
//!   and the runtime [`shard::ShardSet`] helper; [`index`]: derived FTS/token index;
//!   [`lexicon`]: Strong's Greek import; [`layer_pack`]: packs by layer with `shards.json`.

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
pub mod corpus;
pub mod db;
pub mod dump;
pub mod error;
pub mod fts;
pub mod html;
pub mod index;
pub mod json_book;
pub mod layer_pack;
pub mod lexicon;
pub mod log;
pub mod migrate;
pub mod modernize;
pub mod pack;
pub mod recover;
pub mod rp;
pub mod shard;
pub mod split;
pub mod strongs;
pub mod summary;
pub mod swete;
pub mod swete_align;
pub mod swete_assemble;
pub mod swete_books;
pub mod swete_margin;
pub mod swete_proof;
pub mod swete_run;
pub mod sync;
pub mod user_split;
pub mod usfm;
pub mod web;
pub mod witness_usfm;

pub use error::ContentError;
pub use summary::{BookCount, Summary};
