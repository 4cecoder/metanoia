#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use metanoia_assets::{Pack, Tier};
use metanoia_content::pack::{build_content_pack, ContentPackOptions};

/// A 44-byte-header PCM WAV with a few samples, enough to be a real file.
fn tiny_wav() -> Vec<u8> {
    let samples: [i16; 4] = [0, 1000, -1000, 0];
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24000u32.to_le_bytes());
    out.extend_from_slice(&48000u32.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

struct Layout {
    _tmp: tempfile::TempDir,
    db: std::path::PathBuf,
    root: std::path::PathBuf,
    voices: std::path::PathBuf,
    out: std::path::PathBuf,
}

fn layout() -> Layout {
    let tmp = tempfile::tempdir().unwrap();
    let db = common::copy_fixture(tmp.path(), "bible.db");
    let root = tmp.path().join("repo");
    std::fs::create_dir_all(root.join("data")).unwrap();
    std::fs::write(root.join("data/tone.wav"), tiny_wav()).unwrap();
    let voices = root.join("data/voices.json");
    std::fs::write(
        &voices,
        r#"{"tone": {"audio": "data/tone.wav", "text": "Hello.", "mode": "speedy"}}"#,
    )
    .unwrap();
    let out = tmp.path().join("out");
    Layout {
        _tmp: tmp,
        db,
        root,
        voices,
        out,
    }
}

#[test]
fn content_pack_round_trips_with_fts_voices_and_wavs() {
    let l = layout();
    let opts = ContentPackOptions {
        db: l.db.clone(),
        version: 7,
        out_dir: l.out.clone(),
        voices: l.voices.clone(),
        root: l.root.clone(),
        obb_package: None,
        min_core: "0.1.0".to_string(),
    };
    let out = build_content_pack(&opts).unwrap();
    assert_eq!(out.file_name().unwrap(), "content-7.pack");

    let pack = Pack::open(&out).unwrap();
    assert_eq!(pack.manifest().tier, Tier::Content);
    assert_eq!(pack.manifest().version, 7);
    pack.verify("0.1.0").unwrap();
    let paths: Vec<&str> = pack
        .manifest()
        .files
        .iter()
        .map(|f| f.path.as_str())
        .collect();
    assert_eq!(paths, vec!["bible.db", "voices.json", "wav/tone.wav"]);

    let extracted = l.out.join("bible.extracted.db");
    pack.extract_to("bible.db", &extracted).unwrap();
    let conn = rusqlite::Connection::open(&extracted).unwrap();
    let hits: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM verses_fts WHERE verses_fts MATCH '\"living water\"'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(hits, 2, "fixture has John 4:10 and 4:11");
    let norm: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM interlinear WHERE strongs_norm IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(norm > 0);

    let voices: serde_json::Value =
        serde_json::from_slice(&pack.read("voices.json").unwrap()).unwrap();
    assert_eq!(voices["tone"]["audio"], "wav/tone.wav");
    assert_eq!(pack.read("wav/tone.wav").unwrap(), tiny_wav());
}

#[test]
fn obb_output_uses_android_patch_name() {
    let l = layout();
    let opts = ContentPackOptions {
        db: l.db.clone(),
        version: 3,
        out_dir: l.out.clone(),
        voices: l.voices.clone(),
        root: l.root.clone(),
        obb_package: Some("com.bytecats.metanoia".to_string()),
        min_core: "0.1.0".to_string(),
    };
    let out = build_content_pack(&opts).unwrap();
    assert_eq!(
        out.file_name().unwrap(),
        "patch.3.com.bytecats.metanoia.obb"
    );
    Pack::open(&out).unwrap().verify("0.1.0").unwrap();
}

#[test]
fn missing_referenced_wav_is_an_error() {
    let l = layout();
    std::fs::remove_file(l.root.join("data/tone.wav")).unwrap();
    let opts = ContentPackOptions {
        db: l.db.clone(),
        version: 1,
        out_dir: l.out.clone(),
        voices: l.voices.clone(),
        root: l.root.clone(),
        obb_package: None,
        min_core: "0.1.0".to_string(),
    };
    let err = build_content_pack(&opts).unwrap_err();
    assert!(matches!(
        err,
        metanoia_content::ContentError::FileNotFound(_)
    ));
}
