#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg(unix)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::thread;
use std::time::Duration;

use metanoia_protocol::control::{encode_line, Client, Command, ProtocolError, Request, Response};
use serde_json::json;

/// Echo server: answers each request with `ok`, echoing the command as `value`.
fn spawn_echo(listener: UnixListener) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut writer = stream.try_clone().unwrap();
        let reader = BufReader::new(stream);
        for line in reader.lines() {
            let line = line.unwrap();
            let req: Request = metanoia_protocol::control::decode_line(&line).unwrap();
            let resp = Response {
                id: req.id,
                ok: true,
                value: Some(serde_json::to_value(&req.cmd).unwrap()),
                error: None,
                frame: 1,
                ms: 0,
            };
            writer.write_all(encode_line(&resp).as_bytes()).unwrap();
        }
    })
}

#[test]
fn call_roundtrips_against_echo_server_and_increments_ids() {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("app.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    let server = spawn_echo(listener);

    let mut client = Client::connect(&sock).unwrap();
    client.set_timeout(Some(Duration::from_secs(5))).unwrap();
    let first = client.call(Command::Ping).unwrap();
    assert_eq!(first.id, 1);
    assert!(first.ok);
    assert_eq!(first.value, Some(json!({"cmd": "ping"})));

    let second = client
        .call(Command::Click {
            label: "Next chapter".into(),
        })
        .unwrap();
    assert_eq!(second.id, 2);
    assert_eq!(
        second.value,
        Some(json!({"cmd": "click", "label": "Next chapter"}))
    );
    drop(client);
    server.join().unwrap();
}

#[test]
fn closed_connection_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("app.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    let server = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        drop(stream);
    });
    let mut client = Client::connect(&sock).unwrap();
    server.join().unwrap();
    let err = client.call(Command::Ping).unwrap_err();
    assert!(matches!(err, ProtocolError::Closed), "{err:?}");
}

#[test]
fn silent_server_times_out() {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("app.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    let server = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        thread::sleep(Duration::from_millis(600));
        drop(stream);
    });
    let mut client = Client::connect(&sock).unwrap();
    client
        .set_timeout(Some(Duration::from_millis(100)))
        .unwrap();
    let err = client.call(Command::Tree).unwrap_err();
    assert!(matches!(err, ProtocolError::Timeout), "{err:?}");
    server.join().unwrap();
}

#[test]
fn mismatched_response_id_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("app.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    let server = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut writer: UnixStream = stream.try_clone().unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let resp = Response::ok(99, None, 0, 0);
        writer.write_all(encode_line(&resp).as_bytes()).unwrap();
    });
    let mut client = Client::connect(&sock).unwrap();
    let err = client.call(Command::Ping).unwrap_err();
    assert!(
        matches!(
            err,
            ProtocolError::IdMismatch {
                expected: 1,
                got: 99
            }
        ),
        "{err:?}"
    );
    server.join().unwrap();
}

#[test]
fn connect_to_missing_socket_fails() {
    let dir = tempfile::tempdir().unwrap();
    let err = Client::connect(dir.path().join("none.sock")).unwrap_err();
    assert!(matches!(err, ProtocolError::Io(_)), "{err:?}");
}
