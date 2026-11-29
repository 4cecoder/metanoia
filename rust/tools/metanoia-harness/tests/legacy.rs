#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Unit and integration tests for `metanoia_harness::legacy` (`LEG1.gate-tooling`).

use std::fs;
use std::path::Path;

use metanoia_harness::legacy::{
    count_python_loc, is_permanent_kotlin, render_report, scan_legacy, GateVerdict, LegacyKind,
};
use metanoia_harness::parity;
use tempfile::tempdir;

fn write(root: &Path, rel: &str, body: &str) {
    let path = root.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("mkdir");
    }
    fs::write(path, body).expect("write");
}

#[test]
fn python_loc_ignores_blanks_and_comments() {
    let src = "\n# header\nimport os\n\n  # indented\nx = 1\n";
    assert_eq!(count_python_loc(src), 2);
}

#[test]
fn permanent_kotlin_excludes_ui_core_and_main_activity() {
    assert!(is_permanent_kotlin(
        "mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/BibleScreen.kt"
    ));
    assert!(is_permanent_kotlin(
        "mobile/app/src/main/java/com/bytecats/metanoia/core/NativeCore.kt"
    ));
    assert!(is_permanent_kotlin(
        "mobile/app/src/main/java/com/bytecats/metanoia/MainActivity.kt"
    ));
    assert!(!is_permanent_kotlin(
        "mobile/app/src/main/java/com/bytecats/metanoia/bible/BibleDatabase.kt"
    ));
}

#[test]
fn gate_marks_verified_documented_file_removable_and_blocks_others() {
    let dir = tempdir().expect("tempdir");
    let root = dir.path();

    // Legacy files across Zig, Python, Kotlin + permanent Kotlin UI/core that must be ignored.
    write(root, "src/reader.zig", "pub fn read() void {}\n");
    write(root, "src/unmapped.zig", "pub fn orphan() void {}\n");
    write(
        root,
        "tools/bible/import_web.py",
        "def run():\n    return 1\n",
    );
    write(
        root,
        "mobile/app/src/main/java/com/bytecats/metanoia/bible/BibleDatabase.kt",
        "class BibleDatabase\n",
    );
    write(
        root,
        "mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/BibleScreen.kt",
        "fun BibleScreen() {}\n",
    );
    write(
        root,
        "mobile/app/src/main/java/com/bytecats/metanoia/core/NativeCore.kt",
        "object NativeCore\n",
    );
    write(
        root,
        "docs/legacy/LESSONS.md",
        "# Lessons\n- Covered `src/reader.zig` and `tools/bible/import_web.py`.\n",
    );

    let manifest = parity::parse_manifest(
        r#"
[[feature]]
id = "reader.chapter"
title = "Read a chapter"
zig = ["src/reader.zig"]
kotlin = ["mobile/app/src/main/java/com/bytecats/metanoia/bible/BibleDatabase.kt"]
tests = ["metanoia-db::content"]
status = "verified"

[[feature]]
id = "content.web"
title = "Import WEB"
python = ["tools/bible/import_web.py"]
tests = ["metanoia-content::web"]
status = "ported"
"#,
    )
    .expect("parse manifest");

    let report = scan_legacy(root, &manifest, None, None).expect("scan");
    assert!(report.lessons_exists);
    // Permanent Kotlin files (ui/ and core/) must not appear in legacy inventory.
    assert_eq!(report.total_files, 4);
    assert_eq!(report.unmapped_files, 1);
    assert!(!report.gate_clean());

    let reader = report
        .files
        .iter()
        .find(|f| f.path == "src/reader.zig")
        .expect("reader.zig");
    assert_eq!(reader.verdict, GateVerdict::Removable);
    assert!(
        reader.mapped
            && reader.parity_verified
            && reader.behaviour_captured
            && reader.lessons_captured
    );

    // BibleDatabase.kt is mapped & verified, but not mentioned by filename/path;
    // however its feature id `reader.chapter` is NOT in LESSONS.md -> blocked on lessons.
    let kt = report
        .files
        .iter()
        .find(|f| f.kind == LegacyKind::Kotlin)
        .expect("BibleDatabase.kt");
    assert_eq!(kt.verdict, GateVerdict::Blocked);
    assert!(kt
        .blockers
        .iter()
        .any(|b| b.contains("docs/legacy/LESSONS.md")));

    // import_web.py is ported (not verified) -> blocked on parity.
    let py = report
        .files
        .iter()
        .find(|f| f.kind == LegacyKind::Python)
        .expect("import_web.py");
    assert_eq!(py.verdict, GateVerdict::Blocked);
    assert!(py.parity_ported);
    assert!(!py.parity_verified);
    assert!(py.blockers.iter().any(|b| b.contains("needs verified")));

    // Filtering to only Zig + reader.chapter yields a clean gate!
    let scoped = scan_legacy(
        root,
        &manifest,
        Some(LegacyKind::Zig),
        Some("reader.chapter"),
    )
    .expect("scoped scan");
    assert_eq!(scoped.total_files, 1);
    assert_eq!(scoped.removable_files, 1);
    assert!(scoped.gate_clean());

    let rendered = render_report(&report);
    assert!(rendered.contains("Removable (1):"));
    assert!(rendered.contains("Blocked (3):"));
    assert!(rendered.contains("src/reader.zig"));
}

#[test]
fn missing_lessons_doc_blocks_gate_even_for_verified_files() {
    let dir = tempdir().expect("tempdir");
    let root = dir.path();
    write(root, "src/reader.zig", "pub fn read() void {}\n");
    let manifest = parity::parse_manifest(
        r#"
[[feature]]
id = "reader.chapter"
title = "Read a chapter"
zig = ["src/reader.zig"]
tests = ["metanoia-db::content"]
status = "verified"
"#,
    )
    .expect("parse");

    let report = scan_legacy(root, &manifest, None, None).expect("scan");
    assert!(!report.lessons_exists);
    assert!(!report.gate_clean());
    assert_eq!(report.blocked_files, 1);
    assert!(report.files[0]
        .blockers
        .iter()
        .any(|b| b.contains("LESSONS.md missing")));
}
