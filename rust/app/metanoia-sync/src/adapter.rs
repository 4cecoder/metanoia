//! Writes materialized state into the user tables of `user.db`.
//!
//! Scope and rules:
//! * Only rows that sync manages are touched. Each managed entity is tracked
//!   in `sync_ids`. Rows the log never produced are left alone.
//! * Integer-keyed tables (notes, bookmarks, vocab, reading events) map each
//!   entity to a stable local rowid, so re-applying never renumbers rows.
//! * Entities that were managed but are absent from `state` are deleted.
//! * Everything runs in one transaction. A failure leaves the DB unchanged.
//! * The user schema must already exist (metanoia-db runs its migrations).
//!   The sync bookkeeping tables are created here if missing.

use crate::error::SyncError;
use crate::op::{Entity, Fields};
use crate::state::State;
use crate::store::ensure_sync_schema;
use rusqlite::types::Value as Sql;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension, Transaction};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ApplyReport {
    /// Entities written (inserted or updated).
    pub written: usize,
    /// Rows deleted because their entity is gone from the state.
    pub removed: usize,
}

/// Applies `state` to the user tables in a single transaction.
pub fn apply_to_user_db(conn: &mut Connection, state: &State) -> Result<ApplyReport, SyncError> {
    let tx = conn.transaction()?;
    ensure_sync_schema(&tx)?;
    let known: Vec<String> = {
        let mut stmt = tx.prepare("SELECT entity_key FROM sync_ids")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        rows.collect::<Result<_, _>>()?
    };
    let mut report = ApplyReport::default();
    for key in known {
        let entity: Entity = serde_json::from_str(&key)?;
        if state.get(&entity).is_none() {
            report.removed += delete_entity(&tx, &entity, &key)?;
            tx.execute("DELETE FROM sync_ids WHERE entity_key = ?1", [&key])?;
        }
    }
    for (entity, fields) in state.iter() {
        write_entity(&tx, entity, fields)?;
        report.written += 1;
    }
    tx.commit()?;
    Ok(report)
}

/// Tables whose rows are keyed by a local integer id mapped through `sync_ids`.
fn rowid_table(entity: &Entity) -> Option<&'static str> {
    match entity {
        Entity::Note { .. } => Some("notes"),
        Entity::Bookmark { .. } => Some("bookmarks"),
        Entity::Vocab { .. } => Some("vocab_list"),
        Entity::ReadingEvent { .. } => Some("reading_events"),
        _ => None,
    }
}

fn meta_key(prefix: &str, key: &str) -> String {
    format!("{prefix}:{key}")
}

fn write_entity(tx: &Transaction<'_>, entity: &Entity, fields: &Fields) -> Result<(), SyncError> {
    let key = entity.key()?;
    match entity {
        Entity::Note { .. } => write_rowid(
            tx,
            &key,
            "notes",
            &[
                ("book", "book"),
                ("chapter", "chapter"),
                ("verse", "verse"),
                ("content", "content"),
                ("created_at", "created_at"),
            ],
            fields,
        ),
        Entity::Bookmark { .. } => write_rowid(
            tx,
            &key,
            "bookmarks",
            &[
                ("book", "book"),
                ("chapter", "chapter"),
                ("verse", "verse"),
                ("note", "note"),
                ("created_at", "created_at"),
            ],
            fields,
        ),
        Entity::Vocab { .. } => write_rowid(
            tx,
            &key,
            "vocab_list",
            &[
                ("word", "word"),
                ("language", "language"),
                ("strongs", "strongs"),
                ("definition", "definition"),
            ],
            fields,
        ),
        Entity::ReadingEvent { .. } => write_rowid(
            tx,
            &key,
            "reading_events",
            &[
                ("book", "book"),
                ("chapter", "chapter"),
                ("timestamp", "timestamp"),
            ],
            fields,
        ),
        Entity::Highlight {
            book,
            chapter,
            verse,
        } => {
            write_row(
                tx,
                "highlights",
                &[
                    ("book", Sql::Text(book.clone())),
                    ("chapter", Sql::Integer(i64::from(*chapter))),
                    ("verse", Sql::Integer(i64::from(*verse))),
                ],
                &["book", "chapter", "verse"],
                &[("color", "color")],
                fields,
            )?;
            record_key(tx, &key)
        }
        Entity::Favorite { strongs } => {
            write_row(
                tx,
                "lexical_favorites",
                &[("strongs", Sql::Text(strongs.clone()))],
                &["strongs"],
                &[("lemma", "lemma"), ("definition", "definition")],
                fields,
            )?;
            record_key(tx, &key)
        }
        Entity::Setting { key: name } => write_meta(tx, &key, &meta_key("setting", name), fields),
        Entity::InsightsGoal { key: name } => {
            write_meta(tx, &key, &meta_key("insights_goal", name), fields)
        }
    }
}

/// Settings and goals are stored in the `meta` key/value table.
fn write_meta(
    tx: &Transaction<'_>,
    entity_key: &str,
    meta: &str,
    fields: &Fields,
) -> Result<(), SyncError> {
    write_row(
        tx,
        "meta",
        &[("key", Sql::Text(meta.to_string()))],
        &["key"],
        &[("value", "value")],
        fields,
    )?;
    record_key(tx, entity_key)
}

fn write_rowid(
    tx: &Transaction<'_>,
    entity_key: &str,
    table: &str,
    cols: &[(&str, &str)],
    fields: &Fields,
) -> Result<(), SyncError> {
    match local_id(tx, entity_key)? {
        Some(id) => {
            write_row(
                tx,
                table,
                &[("id", Sql::Integer(id))],
                &["id"],
                cols,
                fields,
            )?;
        }
        None => {
            let rowid = write_row(tx, table, &[], &[], cols, fields)?;
            tx.execute(
                "INSERT INTO sync_ids (entity_key, local_id) VALUES (?1, ?2)",
                params![entity_key, rowid],
            )?;
        }
    }
    Ok(())
}

fn record_key(tx: &Transaction<'_>, entity_key: &str) -> Result<(), SyncError> {
    tx.execute(
        "INSERT INTO sync_ids (entity_key, local_id) VALUES (?1, NULL) \
         ON CONFLICT(entity_key) DO NOTHING",
        [entity_key],
    )?;
    Ok(())
}

fn local_id(tx: &Transaction<'_>, entity_key: &str) -> Result<Option<i64>, SyncError> {
    let id = tx
        .query_row(
            "SELECT local_id FROM sync_ids WHERE entity_key = ?1",
            [entity_key],
            |r| r.get::<_, Option<i64>>(0),
        )
        .optional()?
        .flatten();
    Ok(id)
}

/// Inserts or updates one row. `key` columns identify the row; `cols` maps
/// payload field names to column names. Only fields present in `fields` are
/// written, so a partial upsert leaves other columns alone. Table and column
/// names are fixed strings from this module, never from op data.
fn write_row(
    tx: &Transaction<'_>,
    table: &str,
    key: &[(&str, Sql)],
    conflict: &[&str],
    cols: &[(&str, &str)],
    fields: &Fields,
) -> Result<i64, SyncError> {
    let mut names: Vec<&str> = Vec::new();
    let mut values: Vec<Sql> = Vec::new();
    for (name, value) in key {
        names.push(name);
        values.push(value.clone());
    }
    let mut updates: Vec<&str> = Vec::new();
    for (field, column) in cols {
        if let Some(value) = fields.get(*field) {
            names.push(column);
            values.push(to_sql(value));
            updates.push(column);
        }
    }
    let mut sql = if names.is_empty() {
        format!("INSERT INTO {table} DEFAULT VALUES")
    } else {
        let placeholders = (1..=names.len())
            .map(|i| format!("?{i}"))
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "INSERT INTO {table} ({}) VALUES ({placeholders})",
            names.join(", ")
        )
    };
    if !conflict.is_empty() {
        let target = conflict.join(", ");
        if updates.is_empty() {
            sql.push_str(&format!(" ON CONFLICT({target}) DO NOTHING"));
        } else {
            let set = updates
                .iter()
                .map(|c| format!("{c} = excluded.{c}"))
                .collect::<Vec<_>>()
                .join(", ");
            sql.push_str(&format!(" ON CONFLICT({target}) DO UPDATE SET {set}"));
        }
    }
    tx.execute(&sql, params_from_iter(values))?;
    Ok(tx.last_insert_rowid())
}

fn to_sql(value: &Value) -> Sql {
    match value {
        Value::Null => Sql::Null,
        Value::Bool(b) => Sql::Integer(i64::from(*b)),
        Value::Number(n) => match n.as_i64() {
            Some(i) => Sql::Integer(i),
            None => n.as_f64().map_or(Sql::Null, Sql::Real),
        },
        Value::String(s) => Sql::Text(s.clone()),
        other => Sql::Text(other.to_string()),
    }
}

/// Deletes the user-table row for a managed entity. Returns rows removed.
fn delete_entity(
    tx: &Transaction<'_>,
    entity: &Entity,
    entity_key: &str,
) -> Result<usize, SyncError> {
    let n = if let Some(table) = rowid_table(entity) {
        match local_id(tx, entity_key)? {
            Some(id) => tx.execute(&format!("DELETE FROM {table} WHERE id = ?1"), [id])?,
            None => 0,
        }
    } else {
        match entity {
            Entity::Highlight {
                book,
                chapter,
                verse,
            } => tx.execute(
                "DELETE FROM highlights WHERE book = ?1 AND chapter = ?2 AND verse = ?3",
                params![book, i64::from(*chapter), i64::from(*verse)],
            )?,
            Entity::Favorite { strongs } => tx.execute(
                "DELETE FROM lexical_favorites WHERE strongs = ?1",
                [strongs],
            )?,
            Entity::Setting { key } => tx.execute(
                "DELETE FROM meta WHERE key = ?1",
                [meta_key("setting", key)],
            )?,
            Entity::InsightsGoal { key } => tx.execute(
                "DELETE FROM meta WHERE key = ?1",
                [meta_key("insights_goal", key)],
            )?,
            _ => 0,
        }
    };
    Ok(n)
}
