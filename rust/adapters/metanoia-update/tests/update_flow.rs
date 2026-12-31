#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Full update flow against a local mock of GitHub (API + asset downloads) and temp dirs.
//! No real network; nothing outside the temp dirs is touched.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

use metanoia_update::fetch::{self, Limits};
use metanoia_update::plan::{InstallKind, UpdateState};
use metanoia_update::updater::{self, Config, Outcome, StartupOutcome, Status};
use sha2::{Digest, Sha256};

/// path -> body. Supports `Range: bytes=N-`.
fn serve(routes: HashMap<String, Vec<u8>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    serve_on(listener, routes);
    base
}

fn sha(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// A release zip holding `Metanoia.app/Contents/{MacOS/metanoia,Info.plist}`.
fn bundle_zip(marker: &str) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    let mut zw = zip::ZipWriter::new(&mut buf);
    let exec = zip::write::SimpleFileOptions::default().unix_permissions(0o755);
    let plain = zip::write::SimpleFileOptions::default().unix_permissions(0o644);
    zw.start_file("Metanoia.app/Contents/MacOS/metanoia", exec)
        .unwrap();
    zw.write_all(marker.as_bytes()).unwrap();
    zw.start_file("Metanoia.app/Contents/Info.plist", plain)
        .unwrap();
    zw.write_all(b"<plist/>").unwrap();
    zw.finish().unwrap();
    buf.into_inner()
}

fn release_json(
    base: &str,
    tag: &str,
    zip: &[u8],
    digest: Option<&str>,
    with_sums: bool,
) -> Vec<u8> {
    let name = format!("Metanoia-{tag}-macos-arm64.zip");
    let digest = digest.map_or(String::new(), |d| format!(r#","digest":"sha256:{d}""#));
    let mut assets = vec![format!(
        r#"{{"name":"{name}","browser_download_url":"{base}/dl/{name}","size":{}{digest}}}"#,
        zip.len()
    )];
    if with_sums {
        assets.push(format!(
            r#"{{"name":"SHA256SUMS","browser_download_url":"{base}/dl/SHA256SUMS","size":1}}"#
        ));
    }
    format!(
        r#"{{"tag_name":"{tag}","html_url":"https://github.com/4cecoder/metanoia/releases/tag/{tag}","prerelease":false,"assets":[{}]}}"#,
        assets.join(",")
    )
    .into_bytes()
}

struct Env {
    _dir: tempfile::TempDir,
    updates: PathBuf,
    app: PathBuf,
}

fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("Applications/Metanoia.app");
    std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
    std::fs::write(app.join("Contents/MacOS/metanoia"), "old").unwrap();
    std::fs::write(app.join("Contents/Info.plist"), "<plist/>").unwrap();
    // user data next to the app's world: must survive everything
    std::fs::create_dir_all(dir.path().join("data")).unwrap();
    std::fs::write(dir.path().join("data/user.db"), "precious").unwrap();
    Env {
        updates: dir.path().join("data/updates"),
        app,
        _dir: dir,
    }
}

fn cfg(env: &Env, base: &str) -> Config {
    let mut c = Config::production(
        env.updates.clone(),
        "2026.11.30".into(),
        InstallKind::MacBundle {
            app: env.app.clone(),
        },
    );
    c.api_base = base.to_string();
    c.os = "macos".into();
    c.arch = "aarch64".into();
    c.allow_local_http = true;
    c
}

/// Serves GET /repos/.../releases/latest plus the downloads, with a base known up front.
fn serve_release(tag: &str, zip: &[u8], digest_in_api: bool, sums_hash: Option<String>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let name = format!("Metanoia-{tag}-macos-arm64.zip");
    let digest = digest_in_api.then(|| sha(zip));
    let mut routes = HashMap::new();
    routes.insert(
        "/repos/4cecoder/metanoia/releases/latest".to_string(),
        release_json(&base, tag, zip, digest.as_deref(), sums_hash.is_some()),
    );
    routes.insert(format!("/dl/{name}"), zip.to_vec());
    if let Some(h) = sums_hash {
        routes.insert(
            "/dl/SHA256SUMS".into(),
            format!("{h}  {name}\n").into_bytes(),
        );
    }
    serve_on(listener, routes);
    base
}

fn serve_on(listener: TcpListener, routes: HashMap<String, Vec<u8>>) {
    let routes = Arc::new(routes);
    thread::spawn(move || {
        for stream in listener.incoming() {
            let routes = routes.clone();
            let Ok(stream) = stream else { continue };
            thread::spawn(move || handle(stream, &routes));
        }
    });
}

fn handle(stream: std::net::TcpStream, routes: &HashMap<String, Vec<u8>>) {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let path = line.split_whitespace().nth(1).unwrap_or("/").to_string();
    let mut range = None;
    loop {
        let mut h = String::new();
        reader.read_line(&mut h).unwrap();
        if h == "\r\n" || h.is_empty() {
            break;
        }
        if let Some(v) = h.to_ascii_lowercase().strip_prefix("range: bytes=") {
            range = v.trim().trim_end_matches('-').parse::<usize>().ok();
        }
    }
    let out = reader.get_mut();
    let Some(body) = routes.get(&path) else {
        let _ = out
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return;
    };
    let (status, slice) = match range {
        Some(n) if n < body.len() => ("206 Partial Content", &body[n..]),
        Some(_) => ("416 Range Not Satisfiable", &body[0..0]),
        None => ("200 OK", &body[..]),
    };
    let content_range = match range {
        Some(n) if n < body.len() => format!(
            "Content-Range: bytes {n}-{}/{}\r\n",
            body.len() - 1,
            body.len()
        ),
        _ => String::new(),
    };
    let head = format!(
        "HTTP/1.1 {status}\r\n{content_range}Content-Length: {}\r\nConnection: close\r\n\r\n",
        slice.len()
    );
    let _ = out.write_all(head.as_bytes());
    let _ = out.write_all(slice);
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap()
}

#[test]
fn stages_with_api_digest_then_applies_on_startup_and_confirms() {
    let env = env();
    let zip = bundle_zip("new");
    let base = serve_release("2026.12.1", &zip, true, None);
    let c = cfg(&env, &base);

    let mut seen = vec![];
    let out = updater::run_cycle(&c, true, &mut |s| seen.push(s)).unwrap();
    assert_eq!(out, Outcome::Staged("2026.12.1".into()));
    assert!(seen.iter().any(|s| matches!(s, Status::Downloading { .. })));
    let staged = env.updates.join("2026.12.1/Metanoia.app");
    assert_eq!(read(&staged.join("Contents/MacOS/metanoia")), "new");
    // the running app is untouched until apply
    assert_eq!(read(&env.app.join("Contents/MacOS/metanoia")), "old");

    // a second cycle is a no-op download-wise
    assert_eq!(
        updater::run_cycle(&c, true, &mut |_| {}).unwrap(),
        Outcome::Staged("2026.12.1".into())
    );

    // next launch (old version) swaps and asks for a relaunch
    let kind = InstallKind::MacBundle {
        app: env.app.clone(),
    };
    assert_eq!(
        updater::startup(&env.updates, "2026.11.30", &kind),
        StartupOutcome::Relaunch(env.app.clone())
    );
    assert_eq!(read(&env.app.join("Contents/MacOS/metanoia")), "new");
    assert!(metanoia_update::swap::previous_slot(&env.app).is_dir());

    // the new version starts, reaches its first frame, and the update is confirmed
    assert_eq!(
        updater::startup(&env.updates, "2026.12.1", &kind),
        StartupOutcome::Continue
    );
    assert_eq!(
        updater::mark_launched_ok(&env.updates, "2026.12.1"),
        Some("2026.12.1".into())
    );
    assert_eq!(updater::mark_launched_ok(&env.updates, "2026.12.1"), None);
    assert_eq!(
        UpdateState::load(&env.updates.join("state.json")).pending,
        None
    );

    // user data untouched
    assert_eq!(read(&env.updates.join("../user.db")), "precious");
}

#[test]
fn verifies_against_sha256sums_when_api_has_no_digest() {
    let env = env();
    let zip = bundle_zip("sums");
    let base = serve_release("2026.12.2", &zip, false, Some(sha(&zip)));
    assert_eq!(
        updater::run_cycle(&cfg(&env, &base), true, &mut |_| {}).unwrap(),
        Outcome::Staged("2026.12.2".into())
    );
}

#[test]
fn bad_checksum_is_rejected_and_nothing_is_staged() {
    let env = env();
    let zip = bundle_zip("evil");
    let base = serve_release("2026.12.3", &zip, false, Some("0".repeat(64)));
    let err = updater::run_cycle(&cfg(&env, &base), true, &mut |_| {}).unwrap_err();
    assert!(err.contains("checksum"), "{err}");
    assert_eq!(
        UpdateState::load(&env.updates.join("state.json")).staged,
        None
    );
    assert!(!env.updates.join("2026.12.3/Metanoia.app").exists());
}

#[test]
fn no_checksum_at_all_refuses_to_install() {
    let env = env();
    let zip = bundle_zip("x");
    let base = serve_release("2026.12.4", &zip, false, None);
    let err = updater::run_cycle(&cfg(&env, &base), true, &mut |_| {}).unwrap_err();
    assert!(err.contains("no checksum"), "{err}");
}

#[test]
fn dev_builds_and_auto_off_skip() {
    let env = env();
    let zip = bundle_zip("x");
    let base = serve_release("2026.12.5", &zip, true, None);
    let mut c = cfg(&env, &base);
    c.kind = InstallKind::Dev;
    assert!(matches!(
        updater::run_cycle(&c, true, &mut |_| {}).unwrap(),
        Outcome::Skipped(m) if m.contains("dev")
    ));
    let c = cfg(&env, &base);
    assert!(matches!(
        updater::run_cycle(&c, false, &mut |_| {}).unwrap(),
        Outcome::Skipped(_)
    ));
    assert!(!env.updates.join("2026.12.5").exists());
    // startup never touches a dev build
    assert_eq!(
        updater::startup(&env.updates, "2026.11.30", &InstallKind::Dev),
        StartupOutcome::Continue
    );
}

#[test]
fn failing_new_version_rolls_back_and_is_never_retried() {
    let env = env();
    let zip = bundle_zip("broken");
    let base = serve_release("2026.12.6", &zip, true, None);
    let c = cfg(&env, &base);
    updater::run_cycle(&c, true, &mut |_| {}).unwrap();
    let kind = InstallKind::MacBundle {
        app: env.app.clone(),
    };
    assert!(matches!(
        updater::startup(&env.updates, "2026.11.30", &kind),
        StartupOutcome::Relaunch(_)
    ));
    // new version starts twice without ever reaching a frame
    assert_eq!(
        updater::startup(&env.updates, "2026.12.6", &kind),
        StartupOutcome::Continue
    );
    assert_eq!(
        updater::startup(&env.updates, "2026.12.6", &kind),
        StartupOutcome::Continue
    );
    // third start: roll back
    assert_eq!(
        updater::startup(&env.updates, "2026.12.6", &kind),
        StartupOutcome::Relaunch(env.app.clone())
    );
    assert_eq!(read(&env.app.join("Contents/MacOS/metanoia")), "old");
    let st = UpdateState::load(&env.updates.join("state.json"));
    assert_eq!(st.bad, vec!["2026.12.6".to_string()]);
    assert_eq!(st.pending, None);
    // the same release is skipped from now on
    assert!(matches!(
        updater::run_cycle(&c, true, &mut |_| {}).unwrap(),
        Outcome::Skipped(_)
    ));
}

#[test]
fn unwritable_install_location_keeps_staged_and_app() {
    let env = env();
    let zip = bundle_zip("new");
    let base = serve_release("2026.12.7", &zip, true, None);
    updater::run_cycle(&cfg(&env, &base), true, &mut |_| {}).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let parent = env.app.parent().unwrap();
        std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o555)).unwrap();
        let kind = InstallKind::MacBundle {
            app: env.app.clone(),
        };
        // root ignores mode bits; only assert when the probe really cannot write
        let can_write = std::fs::write(parent.join("probe"), "").is_ok();
        if !can_write {
            assert_eq!(
                updater::startup(&env.updates, "2026.11.30", &kind),
                StartupOutcome::Continue
            );
            assert_eq!(read(&env.app.join("Contents/MacOS/metanoia")), "old");
            assert_eq!(
                UpdateState::load(&env.updates.join("state.json"))
                    .staged
                    .as_deref(),
                Some("2026.12.7")
            );
        }
        std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[test]
fn download_resumes_from_partial_file_and_throttles() {
    let body: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
    let mut routes = HashMap::new();
    routes.insert("/f".to_string(), body.clone());
    let base = serve(routes);
    let dir = tempfile::tempdir().unwrap();
    let part = dir.path().join("f.part");
    std::fs::write(&part, &body[..50_000]).unwrap();
    let mut first = None;
    fetch::download_verified(
        &format!("{base}/f"),
        &part,
        &sha(&body),
        Limits::default(),
        &mut |done, _| {
            first.get_or_insert(done);
        },
    )
    .unwrap();
    assert!(first.unwrap() > 50_000, "resumed, not restarted");
    assert_eq!(std::fs::read(&part).unwrap(), body);

    // a complete part answers 416 and still verifies
    fetch::download_verified(
        &format!("{base}/f"),
        &part,
        &sha(&body),
        Limits::default(),
        &mut |_, _| {},
    )
    .unwrap();

    // throttle: 200 kB at 400 kB/s takes about half a second
    let slow = dir.path().join("slow.part");
    let t = std::time::Instant::now();
    fetch::download(
        &format!("{base}/f"),
        &slow,
        Limits {
            bytes_per_sec: Some(400_000),
        },
        &mut |_, _| {},
    )
    .unwrap();
    assert!(t.elapsed().as_millis() >= 400, "{:?}", t.elapsed());
}

#[test]
fn corrupt_partial_is_discarded_and_refetched() {
    let body = vec![7u8; 10_000];
    let mut routes = HashMap::new();
    routes.insert("/f".to_string(), body.clone());
    let base = serve(routes);
    let dir = tempfile::tempdir().unwrap();
    let part = dir.path().join("f.part");
    std::fs::write(&part, vec![9u8; 5_000]).unwrap(); // wrong prefix
    fetch::download_verified(
        &format!("{base}/f"),
        &part,
        &sha(&body),
        Limits::default(),
        &mut |_, _| {},
    )
    .unwrap();
    assert_eq!(std::fs::read(&part).unwrap(), body);
}

#[test]
fn extraction_rejects_zip_slip() {
    let mut buf = std::io::Cursor::new(Vec::new());
    let mut zw = zip::ZipWriter::new(&mut buf);
    zw.start_file("../evil", zip::write::SimpleFileOptions::default())
        .unwrap();
    zw.write_all(b"x").unwrap();
    zw.finish().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let z = dir.path().join("a.zip");
    std::fs::write(&z, buf.into_inner()).unwrap();
    assert!(metanoia_update::stage::extract_zip(&z, &dir.path().join("out")).is_err());
    assert!(!dir.path().join("evil").exists());
}
