#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::ffi::OsStr;

use metanoia_harness::loc::{self, Lang};

#[test]
fn zig_counts_code_lines_and_skips_comments_and_blanks() {
    let text = "// header\n\nconst x = 1;\n    /// doc\n//! top\npub fn f() void {} // trailing\n";
    assert_eq!(loc::count_loc(text, Lang::Zig), 2);
}

#[test]
fn block_comments_only_for_c_like_languages() {
    let text = "/* a\n b */\nval x = 1\n/* one */ val y = 2\n/*\n*/\n";
    assert_eq!(loc::count_loc(text, Lang::Kotlin), 2);
    // Zig has no block comments, so the same text counts everything non-blank.
    assert_eq!(loc::count_loc(text, Lang::Zig), 6);
}

#[test]
fn code_after_block_comment_end_counts() {
    let text = "/* start\n end */ let z = 3\n";
    assert_eq!(loc::count_loc(text, Lang::Rust), 1);
}

#[test]
fn collect_skips_excluded_dirs() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("src/nested")).unwrap();
    std::fs::create_dir_all(root.join("target")).unwrap();
    std::fs::create_dir_all(root.join("vendor")).unwrap();
    std::fs::create_dir_all(root.join("node_modules")).unwrap();
    std::fs::write(root.join("src/a.zig"), "const a = 1;\n").unwrap();
    std::fs::write(root.join("src/nested/b.zig"), "const b = 2;\n").unwrap();
    std::fs::write(root.join("src/readme.md"), "not code\n").unwrap();
    std::fs::write(root.join("target/gen.zig"), "const g = 1;\n").unwrap();
    std::fs::write(root.join("vendor/v.zig"), "const v = 1;\n").unwrap();
    std::fs::write(root.join("node_modules/n.zig"), "const n = 1;\n").unwrap();

    let files = loc::collect_files(root, "zig").unwrap();
    let names: Vec<String> = files
        .iter()
        .map(|p| p.strip_prefix(root).unwrap().display().to_string())
        .collect();
    assert_eq!(
        names,
        vec!["src/a.zig".to_string(), "src/nested/b.zig".to_string()]
    );
}

#[test]
fn count_file_and_single_file_root() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("build.zig");
    std::fs::write(&file, "pub fn build() void {}\n\n// c\n").unwrap();
    assert_eq!(loc::count_file(&file, Lang::Zig).unwrap(), 1);
    assert_eq!(
        loc::collect_files(&file, "zig").unwrap(),
        vec![file.clone()]
    );
    assert!(loc::collect_files(&file, "kt").unwrap().is_empty());
}

#[test]
fn missing_root_is_empty_not_error() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("nope");
    assert!(loc::collect_files(&missing, "zig").unwrap().is_empty());
}

#[test]
fn rust_roots_pick_crate_src_dirs() {
    let dir = tempfile::tempdir().unwrap();
    let crates = dir.path().join("crates");
    std::fs::create_dir_all(crates.join("alpha/src")).unwrap();
    std::fs::create_dir_all(crates.join("beta")).unwrap();
    let roots = loc::rust_roots(dir.path()).unwrap();
    assert_eq!(roots, vec![crates.join("alpha/src")]);
    assert!(loc::is_excluded_dir(OsStr::new("target")));
    assert!(!loc::is_excluded_dir(OsStr::new("src")));
}
