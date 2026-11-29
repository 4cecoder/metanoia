#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use metanoia_content::swete_proof::{write_crops, QueueItem};
use metanoia_content::swete_run::{leaf_stem, looks_like_jp2, volume_id, VOLUMES};
use std::process::Command;

#[test]
fn volumes_and_leaf_names_match_the_documented_scans() {
    assert_eq!(volume_id(1), Some("oldtestamentingr01swetuoft"));
    assert_eq!(volume_id(3), Some("theoldtestamenti03swetuoft"));
    assert_eq!(volume_id(4), None);
    assert_eq!(VOLUMES.iter().map(|v| v.2).sum::<u32>(), 868 + 904 + 936);
    assert_eq!(
        leaf_stem("oldtestamentingr01swetuoft", 33),
        "oldtestamentingr01swetuoft_0033"
    );
}

#[test]
fn jp2_magic_check_rejects_html_error_pages() {
    let jp2 = [0, 0, 0, 12, b'j', b'P', b' ', b' ', 13, 10, 0x87, 10];
    assert!(looks_like_jp2(&jp2));
    assert!(looks_like_jp2(&[0xFF, 0x4F, 0xFF, 0x51, 0, 0]));
    assert!(!looks_like_jp2(b"<html><body>404 Not Found</body></html>"));
}

#[test]
fn line_crops_are_cut_per_flagged_word_with_the_box_inside_the_crop() {
    if Command::new("magick").arg("-version").output().is_err() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let pre = dir.path().join("pre");
    std::fs::create_dir_all(&pre).unwrap();
    let png = pre.join("scan_0001.png");
    let ok = Command::new("magick")
        .args(["-size", "600x400", "xc:white"])
        .arg(&png)
        .status()
        .unwrap()
        .success();
    assert!(ok);
    let item = |idx: usize, top: i32| QueueItem {
        id: format!("Genesis/1:1/{idx}"),
        work: "Genesis".into(),
        chapter: 1,
        verse: 1,
        word_index: idx,
        page_id: "scan_0001".into(),
        bbox: [100, top, 80, 30],
        line_crop: None,
        bbox_in_crop: [0; 4],
        ocr_text: "x".into(),
        confidence: 50.0,
        reasons: vec![],
        verse_text: String::new(),
    };
    let mut items = vec![item(0, 200), item(1, 10)];
    let n = write_crops(&mut items, &pre, &dir.path().join("crops")).unwrap();
    assert_eq!(n, 2);
    let c0 = items[0].line_crop.clone().unwrap();
    assert!(std::path::Path::new(&c0).exists());
    // Full-width strip: word box plus 28 px padding; near the top the padding is clipped.
    assert_eq!(items[0].bbox_in_crop, [100, 28, 80, 30]);
    assert_eq!(items[1].bbox_in_crop, [100, 10, 80, 30]);
    let dims = Command::new("magick")
        .args(["identify", "-format", "%wx%h"])
        .arg(&c0)
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&dims.stdout), "600x86");
}
