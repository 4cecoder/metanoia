//! Offline-first sync core for one user across many devices.
//!
//! Pure logic: hybrid logical clocks, an append-only op log, a deterministic
//! fold to current state, version-vector anti-entropy, a wire format, SQLite
//! persistence and an adapter that writes state into the user tables. No
//! networking. Transports live in `adapters/metanoia-sync-net`.
//!
//! Merge rules are documented in `state.rs`. The spec is
//! `docs/RUST_MIGRATION.md`, section "Sync: one user, many devices".

pub mod adapter;
pub mod error;
pub mod hlc;
pub mod log;
pub mod op;
pub mod state;
pub mod store;
pub mod wire;

pub use adapter::{apply_to_user_db, ApplyReport};
pub use error::SyncError;
pub use hlc::{DeviceId, Hlc, HybridClock};
pub use log::{OpLog, VersionVector};
pub use op::{Entity, Fields, Op, OpId, OpKind};
pub use state::{materialize, State};
pub use store::{
    ensure_sync_schema, load_ops, open_log, peer_record, persist_ops, record_peer_sync, PeerRecord,
};
