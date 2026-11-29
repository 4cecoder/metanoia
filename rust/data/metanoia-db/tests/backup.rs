#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Consistent copies of the user database for the automatic backup.

use metanoia_db::user::UserDb;

#[test]
fn backup_to_writes_a_readable_copy_with_the_same_rows() {
    let dir = tempfile::tempdir().unwrap();
    let db = UserDb::open(dir.path().join("user.db")).unwrap();
    db.add_bookmark("John", 3, 16, None).unwrap();

    let target = dir.path().join("backup.db");
    db.backup_to(&target).unwrap();
    assert!(target.exists());

    let copy = UserDb::open(&target).unwrap();
    assert_eq!(copy.bookmarks().unwrap().len(), 1);
}

#[test]
fn backup_never_overwrites_an_existing_file() {
    let dir = tempfile::tempdir().unwrap();
    let db = UserDb::open(dir.path().join("user.db")).unwrap();
    let target = dir.path().join("backup.db");
    std::fs::write(&target, b"keep me").unwrap();
    assert!(db.backup_to(&target).is_err());
    assert_eq!(std::fs::read(&target).unwrap(), b"keep me");
}
