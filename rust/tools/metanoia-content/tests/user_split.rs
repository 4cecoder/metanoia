#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use metanoia_content::dump::dump_db;
use metanoia_content::user_split::{split_user_data, USER_TABLES};
use serde_json::Value;

/// Column names of `table` in a DB.
fn columns(path: &std::path::Path, table: &str) -> Vec<String> {
    let conn = rusqlite::Connection::open(path).unwrap();
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .unwrap();
    stmt.query_map([], |r| r.get::<_, String>(1))
        .unwrap()
        .map(|r| r.unwrap())
        .collect()
}

#[test]
fn user_tables_move_out_of_content_and_rows_match_python_oracle() {
    let tmp = tempfile::tempdir().unwrap();
    let content = common::copy_fixture(tmp.path(), "content.db");
    let library = tmp.path().join("library.db");
    let report = split_user_data(&content, &library).unwrap();

    let golden: Value = common::golden("db/split_user.json");
    let expected_stdout = golden["stdout"].as_str().unwrap();
    assert_eq!(report.stdout(), expected_stdout);

    let lib_dump = dump_db(&library).unwrap();
    for table in USER_TABLES {
        assert_eq!(
            lib_dump["tables"][table], golden["library"]["tables"][table],
            "library table {table} differs from Python oracle"
        );
    }

    let content_dump = dump_db(&content).unwrap();
    assert_eq!(content_dump, golden["content_after"]);
    for table in USER_TABLES {
        assert!(
            content_dump["tables"].get(table).is_none(),
            "{table} left in content"
        );
    }
}

#[test]
fn library_schema_is_the_metanoia_db_user_schema() {
    let tmp = tempfile::tempdir().unwrap();
    let content = common::copy_fixture(tmp.path(), "content.db");
    let library = tmp.path().join("library.db");
    split_user_data(&content, &library).unwrap();

    // Python DDL columns for each user table must be identical to the
    // metanoia-db v1 migration (the Rust app opens this file with it).
    let py = tmp.path().join("py_ddl.db");
    {
        let conn = rusqlite::Connection::open(&py).unwrap();
        for sql in metanoia_content::user_split::PYTHON_DDL
            .iter()
            .map(|(_, s)| *s)
        {
            conn.execute_batch(sql).unwrap();
        }
    }
    for table in USER_TABLES {
        assert_eq!(
            columns(&library, table),
            columns(&py, table),
            "{table} columns"
        );
    }

    let db = metanoia_db::user::UserDb::open(&library).unwrap();
    assert_eq!(
        db.schema_version().unwrap(),
        metanoia_db::user::SCHEMA_VERSION
    );
    assert_eq!(db.notes("John", 4, 10).unwrap().len(), 0);
}

#[test]
fn split_user_is_idempotent() {
    let tmp = tempfile::tempdir().unwrap();
    let content = common::copy_fixture(tmp.path(), "content.db");
    let library = tmp.path().join("library.db");
    split_user_data(&content, &library).unwrap();
    let first = dump_db(&library).unwrap();
    // Second run: content tables are already gone, so nothing is copied twice.
    let again = split_user_data(&content, &library).unwrap();
    assert_eq!(dump_db(&library).unwrap(), first);
    assert!(again.stdout().contains("not in data/bible.db"));
}
