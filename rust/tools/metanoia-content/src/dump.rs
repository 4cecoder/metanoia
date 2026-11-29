//! Canonical schema + row digests of a SQLite file. The JSON layout matches
//! the golden generator (`tests/golden/db/make_db_goldens.py`) exactly, so
//! tests can compare a Rust-written DB with the Python oracle's output.

use std::path::Path;

use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::error::Result;

fn sql_to_json(v: SqlValue) -> Value {
    match v {
        SqlValue::Null => Value::Null,
        SqlValue::Integer(i) => json!(i),
        SqlValue::Real(f) => json!(f),
        SqlValue::Text(t) => Value::String(t),
        SqlValue::Blob(b) => Value::String(hex::encode(b)),
    }
}

/// `{ "schema": [...], "tables": { name: {count, digest, first, last} } }`.
/// `digest` is sha256 over the compact JSON of each row (ORDER BY rowid) joined by `\n`.
pub fn dump_db(path: &Path) -> Result<Value> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let schema: Vec<String> = conn
        .prepare("SELECT sql FROM sqlite_master WHERE sql IS NOT NULL ORDER BY name")?
        .query_map([], |r| r.get(0))?
        .collect::<std::result::Result<_, _>>()?;
    let names: Vec<String> = conn
        .prepare(
            "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )?
        .query_map([], |r| r.get(0))?
        .collect::<std::result::Result<_, _>>()?;

    let mut tables = Map::new();
    for name in names {
        let mut stmt = conn.prepare(&format!("SELECT * FROM \"{name}\" ORDER BY rowid"))?;
        let width = stmt.column_count();
        let rows: Vec<Vec<Value>> = stmt
            .query_map([], |r| {
                (0..width)
                    .map(|i| r.get::<_, SqlValue>(i).map(sql_to_json))
                    .collect::<std::result::Result<Vec<_>, _>>()
            })?
            .collect::<std::result::Result<_, _>>()?;
        let mut hasher = Sha256::new();
        for (i, row) in rows.iter().enumerate() {
            if i > 0 {
                hasher.update(b"\n");
            }
            hasher.update(serde_json::to_string(row).unwrap_or_default().as_bytes());
        }
        let first: Vec<&Vec<Value>> = rows.iter().take(2).collect();
        let last: Vec<&Vec<Value>> = rows.iter().skip(rows.len().saturating_sub(1)).collect();
        tables.insert(
            name,
            json!({
                "count": rows.len(),
                "digest": hex::encode(hasher.finalize()),
                "first": first,
                "last": last,
            }),
        );
    }
    Ok(json!({ "schema": schema, "tables": tables }))
}
