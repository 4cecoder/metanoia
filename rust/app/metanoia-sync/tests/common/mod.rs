#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use metanoia_sync::{DeviceId, Entity, Fields, Op, OpKind, OpLog};
use rusqlite::Connection;
use serde_json::json;

/// Copy of the v1 user schema from `data/metanoia-db/src/user.rs` (MIGRATIONS[0]).
/// Kept in sync by hand. metanoia-db is deliberately not a dependency.
pub const USER_SCHEMA_V1: &str = "
    CREATE TABLE bookmarks (
        id INTEGER PRIMARY KEY,
        book TEXT, chapter INTEGER, verse INTEGER, note TEXT,
        created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
    );
    CREATE TABLE highlights (
        book TEXT, chapter INTEGER, verse INTEGER, color TEXT,
        PRIMARY KEY (book, chapter, verse)
    );
    CREATE TABLE notes (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        book TEXT, chapter INTEGER, verse INTEGER, content TEXT,
        created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
    );
    CREATE TABLE lexical_favorites (
        strongs TEXT PRIMARY KEY, lemma TEXT, definition TEXT
    );
    CREATE TABLE vocab_list (
        id INTEGER PRIMARY KEY, word TEXT, language TEXT, strongs TEXT, definition TEXT
    );
    CREATE TABLE reading_progress (
        book TEXT, chapter INTEGER, first_read_at INTEGER, last_read_at INTEGER,
        read_count INTEGER, reading_time_seconds INTEGER DEFAULT 0,
        PRIMARY KEY (book, chapter)
    );
    CREATE TABLE reading_events (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        book TEXT, chapter INTEGER, timestamp INTEGER
    );
    CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT);
";

pub fn user_db() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(USER_SCHEMA_V1).unwrap();
    conn
}

pub fn dev(name: &str) -> DeviceId {
    DeviceId::new(name).unwrap()
}

pub fn fields(value: serde_json::Value) -> Fields {
    value.as_object().unwrap().clone()
}

pub fn note(id: &str) -> Entity {
    Entity::Note { id: id.into() }
}

pub fn highlight(verse: u32) -> Entity {
    Entity::Highlight {
        book: "Gen".into(),
        chapter: 1,
        verse,
    }
}

pub fn upsert(log: &mut OpLog, at: u64, entity: Entity, value: serde_json::Value) -> Op {
    log.append_local(
        at,
        entity,
        OpKind::Upsert {
            fields: fields(value),
        },
    )
}

pub fn delete(log: &mut OpLog, at: u64, entity: Entity) -> Op {
    log.append_local(at, entity, OpKind::Delete)
}

pub fn set_add(log: &mut OpLog, at: u64, entity: Entity, value: serde_json::Value) -> Op {
    log.append_local(
        at,
        entity,
        OpKind::SetAdd {
            fields: fields(json!(value)),
        },
    )
}

/// Removes every add this log currently observes for `entity`.
pub fn set_remove_observed(log: &mut OpLog, at: u64, entity: Entity) -> Op {
    let observed = log.observed_adds(&entity);
    log.append_local(at, entity, OpKind::SetRemove { observed })
}

/// Copies everything `to` lacks from `from`.
pub fn sync_one_way(from: &OpLog, to: &mut OpLog, at: u64) -> Vec<Op> {
    let missing = from.ops_since(&to.version_vector());
    to.apply_remote(at, missing).unwrap()
}
