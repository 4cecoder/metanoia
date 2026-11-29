#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! `check_at` against a local mock of the GitHub releases API. No real network is used.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::mpsc;
use std::thread;

use metanoia_update::{check_at, UpdateError};

/// Serves `responses.len()` requests in order, reporting each request target on the channel.
fn serve(responses: Vec<(&'static str, &'static str)>) -> (String, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for (status, body) in responses {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream);
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            tx.send(request_line.clone()).unwrap();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
            }
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            reader.get_mut().write_all(response.as_bytes()).unwrap();
        }
    });
    (format!("http://{addr}"), rx)
}

const LATEST_NEW: &str = r#"{"tag_name":"v0.2.0","name":"0.2.0","html_url":"https://github.com/4cecoder/metanoia/releases/tag/v0.2.0","prerelease":false}"#;

#[test]
fn newer_latest_release_is_reported() {
    let (base, requests) = serve(vec![("200 OK", LATEST_NEW)]);
    let found = check_at(&base, "0.1.0", false).unwrap().unwrap();
    assert_eq!(found.tag, "v0.2.0");
    assert_eq!(
        requests.recv().unwrap(),
        "GET /repos/4cecoder/metanoia/releases/latest HTTP/1.1\r\n"
    );
}

#[test]
fn same_version_reports_nothing() {
    let (base, _requests) = serve(vec![("200 OK", LATEST_NEW)]);
    assert_eq!(check_at(&base, "0.2.0", false).unwrap(), None);
}

#[test]
fn nightly_opt_in_asks_the_list_endpoint() {
    let (base, requests) = serve(vec![(
        "200 OK",
        r#"[{"tag_name":"v0.3.0-nightly.1","html_url":"u","prerelease":true}]"#,
    )]);
    let found = check_at(&base, "0.2.0", true).unwrap().unwrap();
    assert!(found.prerelease);
    assert_eq!(
        requests.recv().unwrap(),
        "GET /repos/4cecoder/metanoia/releases?per_page=1 HTTP/1.1\r\n"
    );
}

#[test]
fn github_error_status_is_reported() {
    let (base, _requests) = serve(vec![("403 Forbidden", "{}")]);
    assert_eq!(
        check_at(&base, "0.1.0", false),
        Err(UpdateError::Status(403))
    );
}

#[test]
fn unreachable_github_is_a_transport_error() {
    let port = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    assert!(matches!(
        check_at(&format!("http://127.0.0.1:{port}"), "0.1.0", false),
        Err(UpdateError::Transport(_))
    ));
}
