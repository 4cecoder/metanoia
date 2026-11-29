#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Exercises the HTTP path against a local mock server. No real network is used.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::thread;

use metanoia_llm::{LlmClient, LlmError};

/// Serves exactly one request with `status` and `body`, returning the captured request
/// (request line + body) through the join handle.
fn serve_once(
    status: &'static str,
    body: &'static str,
) -> (String, thread::JoinHandle<(String, String)>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream);
        let mut request_line = String::new();
        reader.read_line(&mut request_line).unwrap();
        let mut length = 0usize;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if line == "\r\n" || line.is_empty() {
                break;
            }
            if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                length = v.trim().parse().unwrap();
            }
        }
        let mut payload = vec![0u8; length];
        reader.read_exact(&mut payload).unwrap();
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        reader.get_mut().write_all(response.as_bytes()).unwrap();
        (request_line, String::from_utf8(payload).unwrap())
    });
    (format!("http://{addr}/v1"), handle)
}

#[test]
fn chat_posts_openai_payload_and_returns_content() {
    let (endpoint, server) = serve_once(
        "200 OK",
        r#"{"choices":[{"message":{"role":"assistant","content":"Summary text"}}]}"#,
    );
    let client = LlmClient::new(&endpoint, "qwen2.5:3b").unwrap();
    let reply = client.chat("be brief", "Genesis 1").unwrap();
    assert_eq!(reply, "Summary text");

    let (request_line, payload) = server.join().unwrap();
    assert_eq!(request_line, "POST /v1/chat/completions HTTP/1.1\r\n");
    let json: serde_json::Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(json["model"], "qwen2.5:3b");
    assert_eq!(json["messages"][0]["content"], "be brief");
    assert_eq!(json["messages"][1]["content"], "Genesis 1");
}

#[test]
fn http_error_status_is_reported() {
    let (endpoint, server) = serve_once("503 Service Unavailable", "{}");
    let client = LlmClient::new(&endpoint, "m").unwrap();
    assert_eq!(client.chat("s", "u"), Err(LlmError::Status(503)));
    server.join().unwrap();
}

#[test]
fn unreachable_endpoint_is_a_transport_error() {
    // Bind then drop to get a port nothing listens on.
    let port = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let client = LlmClient::new(&format!("http://127.0.0.1:{port}/v1"), "m").unwrap();
    assert!(matches!(client.chat("s", "u"), Err(LlmError::Transport(_))));
}
