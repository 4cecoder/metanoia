//! `mh qa`: seeded, adversarial, headed end-to-end QA of the desktop app over the
//! control socket. See `docs/RUST_MIGRATION.md` ("App control protocol").
//!
//! Pieces: [`rng`] (seeded PRNG), [`gen`] (step generator and corpus),
//! [`invariants`] (checkers), [`shrink`] (ddmin), [`report`] (scenario and report
//! files), [`run`] (the driver), [`sqlite`] (read-only queries via the sqlite3 CLI).

pub mod gen;
pub mod invariants;
pub mod report;
pub mod rng;
pub mod run;
pub mod shrink;
pub mod sqlite;
