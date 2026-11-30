//! Host-side tests of the full core path (thread, runtime, fixture shards).
//! They need no JVM. Run with `cargo test -p metanoia-jni`.
//!
//! `WRITE_FIXTURES=1` regenerates `tests/fixtures/state_default.json`, which the
//! Kotlin JVM tests read. The default run only checks that the file is current.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use metanoia_jni::core_thread::CoreThread;
use metanoia_jni::error::JniError;
use metanoia_jni::handles::{self, HandleTable};
use metanoia_runtime::Paths;

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[allow(clippy::expect_used)] // test setup: no fixture, no test
fn content_dir(root: &Path) -> PathBuf {
    let dir = root.join("content");
    metanoia_db::corpus::fixture::write_fixture(&dir).expect("fixture shards");
    dir
}

fn paths_in(dir: &Path) -> Paths {
    Paths {
        content_dir: content_dir(dir),
        content_db: None,
        user_db: dir.join("user.db"),
        settings_json: dir.join("settings.json"),
    }
}

fn wait_for(
    table: &HandleTable<CoreThread>,
    id: i64,
    pred: impl Fn(&str) -> bool,
) -> Result<String, JniError> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        handles::poll(table, id)?;
        let snap = handles::snapshot(table, id)?;
        if pred(&snap) || Instant::now() > deadline {
            return Ok(snap);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn default_snapshot_matches_fixture() -> TestResult {
    let dir = tempfile::tempdir()?;
    let table = HandleTable::new();
    let id = handles::open(&table, paths_in(dir.path()))?;
    let snap = handles::snapshot(&table, id)?;
    handles::close(&table, id)?;

    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/state_default.json");
    if std::env::var("WRITE_FIXTURES").is_ok() {
        fs::write(&fixture, format!("{snap}\n"))?;
    }
    let expected = fs::read_to_string(&fixture)?;
    assert_eq!(
        expected.trim_end(),
        snap,
        "fixture stale: rerun with WRITE_FIXTURES=1"
    );
    Ok(())
}

#[test]
fn navigate_loads_john_3_from_fixture_shards() -> TestResult {
    let dir = tempfile::tempdir()?;
    let table = HandleTable::new();
    let id = handles::open(&table, paths_in(dir.path()))?;
    let action = r#"{"type":"navigate","passage":{"version":"eng-web","book":"John","chapter":3,"verse":null}}"#;
    handles::dispatch(&table, id, action)?;
    let snap = wait_for(&table, id, |s| s.contains(r#""chapter":{"ready""#))?;
    assert!(
        snap.contains("For God so loved"),
        "snapshot: {}",
        &snap[..snap.len().min(400)]
    );
    handles::close(&table, id)?;
    Ok(())
}

#[test]
fn bad_action_json_is_bad_json_and_state_is_untouched() -> TestResult {
    let dir = tempfile::tempdir()?;
    let table = HandleTable::new();
    let id = handles::open(&table, paths_in(dir.path()))?;
    let before = handles::snapshot(&table, id)?;
    let err = handles::dispatch(&table, id, "{not json");
    assert!(matches!(err, Err(JniError::BadJson(_))), "{err:?}");
    assert_eq!(handles::snapshot(&table, id)?, before);
    handles::close(&table, id)?;
    Ok(())
}

#[test]
fn released_handle_is_invalid() -> TestResult {
    let dir = tempfile::tempdir()?;
    let table = HandleTable::new();
    let id = handles::open(&table, paths_in(dir.path()))?;
    handles::close(&table, id)?;
    assert_eq!(
        handles::snapshot(&table, id),
        Err(JniError::InvalidHandle(id))
    );
    assert_eq!(handles::close(&table, id), Err(JniError::InvalidHandle(id)));
    Ok(())
}

#[test]
fn missing_content_db_is_init_error() -> TestResult {
    let dir = tempfile::tempdir()?;
    let table = HandleTable::new();
    let paths = Paths {
        content_dir: dir.path().join("absent"),
        content_db: None,
        user_db: dir.path().join("user.db"),
        settings_json: dir.path().join("settings.json"),
    };
    assert!(matches!(
        handles::open(&table, paths),
        Err(JniError::Init(_))
    ));
    assert!(table.is_empty());
    Ok(())
}

#[test]
fn waker_fires_when_a_worker_result_is_ready() -> TestResult {
    let dir = tempfile::tempdir()?;
    let table = HandleTable::new();
    let id = handles::open(&table, paths_in(dir.path()))?;
    let wakes = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&wakes);
    handles::set_waker(
        &table,
        id,
        Box::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        }),
    )?;
    let action = r#"{"type":"navigate","passage":{"version":"eng-web","book":"John","chapter":1,"verse":null}}"#;
    handles::dispatch(&table, id, action)?;
    let deadline = Instant::now() + Duration::from_secs(10);
    while wakes.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        wakes.load(Ordering::SeqCst) > 0,
        "no wake callback received"
    );
    // A navigate yields several worker results; the first wake can arrive before the chapter
    // itself, so poll (as the Android UI does on every wake) until it reports the change.
    let mut changed = false;
    while !changed && Instant::now() < deadline + Duration::from_secs(5) {
        changed = handles::poll(&table, id)?;
        if !changed {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    assert!(changed, "poll should report the loaded chapter");
    handles::close(&table, id)?;
    Ok(())
}
