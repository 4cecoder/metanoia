//! SQLite persistence for the op log and peer bookkeeping. Lives in the same
//! database file as the user tables (`user.db`).

use crate::error::SyncError;
use crate::hlc::DeviceId;
use crate::log::{OpLog, VersionVector};
use crate::op::Op;
use rusqlite::{params, Connection, OptionalExtension, Transaction};

const SYNC_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS ops (
    device      TEXT    NOT NULL,
    seq         INTEGER NOT NULL,
    hlc_ms      INTEGER NOT NULL,
    hlc_counter INTEGER NOT NULL,
    body        TEXT    NOT NULL,
    PRIMARY KEY (device, seq)
);
CREATE INDEX IF NOT EXISTS ops_hlc ON ops (hlc_ms, hlc_counter, device);
CREATE TABLE IF NOT EXISTS sync_peers (
    device          TEXT PRIMARY KEY,
    label           TEXT NOT NULL,
    vv              TEXT NOT NULL,
    last_synced_ms  INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS sync_ids (
    entity_key TEXT PRIMARY KEY,
    local_id   INTEGER
);
";

/// Creates the sync tables if missing. Idempotent. Safe to call on every open.
pub fn ensure_sync_schema(conn: &Connection) -> Result<(), SyncError> {
    conn.execute_batch(SYNC_SCHEMA)?;
    Ok(())
}

/// Persists ops in one transaction. Returns how many rows were new.
/// Re-persisting an identical op is a no-op. A different body under the same
/// id is a `Conflict` and aborts the whole batch.
pub fn persist_ops(conn: &mut Connection, ops: &[Op]) -> Result<usize, SyncError> {
    let tx = conn.transaction()?;
    let inserted = insert_ops(&tx, ops)?;
    tx.commit()?;
    Ok(inserted)
}

fn insert_ops(tx: &Transaction<'_>, ops: &[Op]) -> Result<usize, SyncError> {
    let mut inserted = 0;
    for op in ops {
        op.validate()?;
        let body = serde_json::to_string(op)?;
        let seq =
            i64::try_from(op.id.seq).map_err(|_| SyncError::Invalid("seq overflow".into()))?;
        let ms = i64::try_from(op.hlc.ms).map_err(|_| SyncError::Invalid("hlc overflow".into()))?;
        let n = tx.execute(
            "INSERT OR IGNORE INTO ops (device, seq, hlc_ms, hlc_counter, body) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                op.id.device.as_str(),
                seq,
                ms,
                i64::from(op.hlc.counter),
                body
            ],
        )?;
        if n == 0 {
            let stored: String = tx.query_row(
                "SELECT body FROM ops WHERE device = ?1 AND seq = ?2",
                params![op.id.device.as_str(), seq],
                |r| r.get(0),
            )?;
            if stored != body {
                return Err(SyncError::Conflict(op.id.clone()));
            }
        }
        inserted += n;
    }
    Ok(inserted)
}

/// Loads every persisted op in (device, seq) order.
pub fn load_ops(conn: &Connection) -> Result<Vec<Op>, SyncError> {
    let mut stmt = conn.prepare("SELECT body FROM ops ORDER BY device, seq")?;
    let bodies = stmt.query_map([], |r| r.get::<_, String>(0))?;
    let mut ops = Vec::new();
    for body in bodies {
        let op: Op = serde_json::from_str(&body?)?;
        op.validate()?;
        ops.push(op);
    }
    Ok(ops)
}

/// Reloads the log for `device`, restoring clock and sequence state.
pub fn open_log(conn: &Connection, device: DeviceId) -> Result<OpLog, SyncError> {
    OpLog::from_ops(device, load_ops(conn)?)
}

/// Records that a sync with `peer` completed, along with the vector we
/// exchanged, so the UI can say "Last synced 2 min ago".
pub fn record_peer_sync(
    conn: &Connection,
    peer: &DeviceId,
    label: &str,
    vv: &VersionVector,
    now_ms: i64,
) -> Result<(), SyncError> {
    let vv_json = serde_json::to_string(vv)?;
    conn.execute(
        "INSERT INTO sync_peers (device, label, vv, last_synced_ms) VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT(device) DO UPDATE SET label = excluded.label, vv = excluded.vv, \
         last_synced_ms = excluded.last_synced_ms",
        params![peer.as_str(), label, vv_json, now_ms],
    )?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerRecord {
    pub device: DeviceId,
    pub label: String,
    pub vv: VersionVector,
    pub last_synced_ms: i64,
}

pub fn peer_record(conn: &Connection, peer: &DeviceId) -> Result<Option<PeerRecord>, SyncError> {
    let row: Option<(String, String, i64)> = conn
        .query_row(
            "SELECT label, vv, last_synced_ms FROM sync_peers WHERE device = ?1",
            [peer.as_str()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    match row {
        None => Ok(None),
        Some((label, vv_json, last_synced_ms)) => Ok(Some(PeerRecord {
            device: peer.clone(),
            label,
            vv: serde_json::from_str(&vv_json)?,
            last_synced_ms,
        })),
    }
}
