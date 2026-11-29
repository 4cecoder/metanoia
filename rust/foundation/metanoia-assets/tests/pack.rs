#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use metanoia_assets::{
    desktop_file_name, obb_file_name, AssetError, Pack, PackBuilder, Resolver, Tier,
};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use tempfile::tempdir;

const CORE: &str = "0.1.0";

fn make_src(dir: &Path) {
    fs::create_dir_all(dir.join("voices")).unwrap();
    fs::write(dir.join("bible.db"), b"SQLite format 3\0 fake bible bytes").unwrap();
    fs::write(dir.join("voices/narrator.wav"), vec![7u8; 4096]).unwrap();
    fs::write(dir.join("voices/lexicon.json"), br#"{"a":1}"#).unwrap();
}

fn build(src: &Path, out: &Path, tier: Tier, version: u32) -> PathBuf {
    let builder = PackBuilder::new("com.bytecats.metanoia.test", tier, version).min_core("0.1.0");
    builder.build(src, out).unwrap();
    out.to_path_buf()
}

fn flip_byte_in_entry(pack: &Path, entry: &str, rel: u64) {
    let off = Pack::open(pack).unwrap().entry_offset(entry).unwrap();
    let mut bytes = fs::read(pack).unwrap();
    bytes[(off.offset + rel) as usize] ^= 0xff;
    fs::write(pack, bytes).unwrap();
}

#[test]
fn roundtrip_build_open_verify() {
    let tmp = tempdir().unwrap();
    let src = tmp.path().join("src");
    make_src(&src);
    let out = tmp.path().join("content-1.pack");
    build(&src, &out, Tier::Content, 1);

    let pack = Pack::open(&out).unwrap();
    let m = pack.manifest();
    assert_eq!(m.pack_id, "com.bytecats.metanoia.test");
    assert_eq!(m.tier, Tier::Content);
    assert_eq!(m.version, 1);
    assert_eq!(m.min_core, "0.1.0");
    let paths: Vec<&str> = m.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(
        paths,
        ["bible.db", "voices/lexicon.json", "voices/narrator.wav"]
    );
    assert_eq!(m.files[2].size, 4096);
    assert_eq!(m.files[2].sha256.len(), 64);

    pack.verify(CORE).unwrap();
    assert_eq!(
        pack.read("bible.db").unwrap(),
        fs::read(src.join("bible.db")).unwrap()
    );
}

#[test]
fn manifest_is_first_entry_and_all_entries_stored() {
    let tmp = tempdir().unwrap();
    let src = tmp.path().join("src");
    make_src(&src);
    let out = build(&src, &tmp.path().join("content-1.pack"), Tier::Content, 1);

    let mut archive = zip::ZipArchive::new(fs::File::open(&out).unwrap()).unwrap();
    assert_eq!(
        archive.by_index(0).unwrap().name().unwrap(),
        "manifest.json"
    );
    for i in 0..archive.len() {
        let f = archive.by_index(i).unwrap();
        assert_eq!(
            f.compression(),
            zip::CompressionMethod::Stored,
            "{:?}",
            f.name()
        );
    }
}

#[test]
fn build_is_deterministic() {
    let tmp = tempdir().unwrap();
    let src = tmp.path().join("src");
    make_src(&src);
    let a = build(&src, &tmp.path().join("a.pack"), Tier::Content, 1);
    let b = build(&src, &tmp.path().join("b.pack"), Tier::Content, 1);
    assert_eq!(fs::read(a).unwrap(), fs::read(b).unwrap());
}

#[test]
fn tampered_byte_is_hash_mismatch() {
    let tmp = tempdir().unwrap();
    let src = tmp.path().join("src");
    make_src(&src);
    let out = build(&src, &tmp.path().join("content-1.pack"), Tier::Content, 1);
    flip_byte_in_entry(&out, "voices/narrator.wav", 100);

    let pack = Pack::open(&out).unwrap();
    match pack.verify(CORE) {
        Err(AssetError::HashMismatch { path, .. }) => assert_eq!(path, "voices/narrator.wav"),
        other => panic!("expected HashMismatch, got {other:?}"),
    }
}

#[test]
fn incompatible_core_is_typed_error() {
    let tmp = tempdir().unwrap();
    let src = tmp.path().join("src");
    make_src(&src);
    let out = build(&src, &tmp.path().join("content-1.pack"), Tier::Content, 1);
    let pack = Pack::open(&out).unwrap();
    assert!(matches!(
        pack.verify("0.0.9"),
        Err(AssetError::IncompatibleCore { .. })
    ));
    pack.verify("0.1.0").unwrap();
    pack.verify("2.0.0").unwrap();
}

#[test]
fn missing_entry_is_typed_error() {
    // Manifest lists a file that the zip does not contain.
    let tmp = tempdir().unwrap();
    let src = tmp.path().join("src");
    make_src(&src);
    let out = build(&src, &tmp.path().join("content-1.pack"), Tier::Content, 1);
    let manifest = Pack::open(&out).unwrap().manifest().clone();
    let mut m = manifest;
    m.files = vec![metanoia_assets::FileEntry {
        path: "ghost.db".into(),
        size: 1,
        sha256: "00".repeat(32),
    }];
    let broken = tmp.path().join("broken.pack");
    let file = fs::File::create(&broken).unwrap();
    let mut zw = zip::ZipWriter::new(file);
    let opts =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    use std::io::Write;
    zw.start_file("manifest.json", opts).unwrap();
    zw.write_all(&serde_json::to_vec(&m).unwrap()).unwrap();
    zw.finish().unwrap();

    match Pack::open(&broken).unwrap().verify(CORE) {
        Err(AssetError::Missing(p)) => assert_eq!(p, "ghost.db"),
        other => panic!("expected Missing, got {other:?}"),
    }
}

#[test]
fn entry_offset_points_at_raw_file_bytes() {
    let tmp = tempdir().unwrap();
    let src = tmp.path().join("src");
    make_src(&src);
    let out = build(&src, &tmp.path().join("content-1.pack"), Tier::Content, 1);
    let pack = Pack::open(&out).unwrap();

    for rel in ["bible.db", "voices/narrator.wav", "voices/lexicon.json"] {
        let expected = fs::read(src.join(rel)).unwrap();
        let loc = pack.entry_offset(rel).unwrap();
        assert_eq!(loc.len, expected.len() as u64, "{rel}");
        let mut f = fs::File::open(&out).unwrap();
        f.seek(SeekFrom::Start(loc.offset)).unwrap();
        let mut got = vec![0u8; loc.len as usize];
        f.read_exact(&mut got).unwrap();
        assert_eq!(got, expected, "{rel}");
    }
    assert!(matches!(
        pack.entry_offset("nope.bin"),
        Err(AssetError::Missing(_))
    ));
}

#[test]
fn extract_to_writes_file_atomically() {
    let tmp = tempdir().unwrap();
    let src = tmp.path().join("src");
    make_src(&src);
    let out = build(&src, &tmp.path().join("content-1.pack"), Tier::Content, 1);
    let dest_dir = tmp.path().join("extracted");
    fs::create_dir_all(&dest_dir).unwrap();
    let dest = dest_dir.join("bible.db");

    Pack::open(&out)
        .unwrap()
        .extract_to("bible.db", &dest)
        .unwrap();
    assert_eq!(
        fs::read(&dest).unwrap(),
        fs::read(src.join("bible.db")).unwrap()
    );
    let leftovers: Vec<_> = fs::read_dir(&dest_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(leftovers.len(), 1, "temp file left behind: {leftovers:?}");
}

#[test]
fn resolver_picks_highest_valid_version_and_skips_corrupt() {
    let tmp = tempdir().unwrap();
    let src = tmp.path().join("src");
    make_src(&src);
    let dir = tmp.path().join("packs");
    fs::create_dir_all(&dir).unwrap();
    build(&src, &dir.join("content-1.pack"), Tier::Content, 1);
    build(&src, &dir.join("content-2.pack"), Tier::Content, 2);
    build(&src, &dir.join("content-3.pack"), Tier::Content, 3);
    build(&src, &dir.join("models-9.pack"), Tier::Models, 9);
    flip_byte_in_entry(&dir.join("content-3.pack"), "bible.db", 5);

    let resolver = Resolver {
        search_dirs: vec![dir.clone(), tmp.path().join("does-not-exist")],
    };
    let content = resolver.resolve(Tier::Content, CORE).unwrap();
    assert_eq!(content.manifest().version, 2);
    let models = resolver.resolve(Tier::Models, CORE).unwrap();
    assert_eq!(models.manifest().version, 9);
    assert!(resolver.resolve(Tier::Models, "0.0.1").is_none());
}

#[test]
fn resolver_returns_none_when_no_packs() {
    let tmp = tempdir().unwrap();
    let resolver = Resolver {
        search_dirs: vec![tmp.path().to_path_buf()],
    };
    assert!(resolver.resolve(Tier::Content, CORE).is_none());
}

#[test]
fn open_rejects_non_zip() {
    let tmp = tempdir().unwrap();
    let f = tmp.path().join("junk.pack");
    fs::write(&f, b"not a zip at all").unwrap();
    assert!(Pack::open(&f).is_err());
}

#[test]
fn obb_naming() {
    assert_eq!(
        obb_file_name(Tier::Models, 3, "com.bytecats.metanoia"),
        "main.3.com.bytecats.metanoia.obb"
    );
    assert_eq!(
        obb_file_name(Tier::Content, 12, "com.bytecats.metanoia"),
        "patch.12.com.bytecats.metanoia.obb"
    );
}

#[test]
fn desktop_naming() {
    assert_eq!(desktop_file_name(Tier::Content, 2), "content-2.pack");
    assert_eq!(desktop_file_name(Tier::Models, 7), "models-7.pack");
}
