#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Real-model worker test (ignored): spawns the `metanoia-tts` binary, synthesizes with the
//! plain voice and the `jordan` clone over the NDJSON protocol, and cancels one request.
//! `cargo test --release -p metanoia-tts-worker -- --ignored --nocapture`

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::{json, Value};

#[test]
#[ignore = "needs the real GGUF models"]
fn worker_end_to_end() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut child = Command::new(env!("CARGO_BIN_EXE_metanoia-tts"))
        .arg("--voices")
        .arg(root.join("data/voices.json"))
        .arg("--base-dir")
        .arg(&root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut send = |v: Value| {
        writeln!(stdin, "{v}").unwrap();
        stdin.flush().unwrap();
    };
    let mut read = || -> Value {
        let mut l = String::new();
        assert!(out.read_line(&mut l).unwrap() > 0, "worker closed stdout");
        serde_json::from_str(&l).unwrap()
    };

    let hello = read();
    assert_eq!(hello["event"], "hello");
    assert_eq!(hello["sample_rate"], 24000);

    send(json!({"op":"voices"}));
    let v = read();
    let names: Vec<&str> = v["voices"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        names.contains(&"jordan") && names.contains(&"default"),
        "{names:?}"
    );

    // Streamed plain voice.
    send(
        json!({"op":"synthesize","id":"p","text":"In the beginning God created the heavens and the earth.","voice":"default","seed":42}),
    );
    let (mut chunks, mut pcm_bytes) = (0, 0usize);
    let done = loop {
        let e = read();
        match e["event"].as_str().unwrap() {
            "chunk" => {
                chunks += 1;
                pcm_bytes += e["pcm_b64"].as_str().unwrap().len() / 4 * 3;
            }
            "done" => break e,
            other => panic!("unexpected {other}: {e}"),
        }
    };
    assert!(
        chunks >= 2 && pcm_bytes > 24000,
        "chunks {chunks} bytes {pcm_bytes}"
    );
    assert_eq!(done["cancelled"], false);

    // Clone to a WAV file (x-vector mode: no codec encoder yet), cached ref second time.
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("jordan.wav");
    send(
        json!({"op":"synthesize","id":"c","text":"The Lord shepherds me, and I shall lack nothing.","voice":"jordan","seed":42,"output":wav}),
    );
    let done = read();
    assert_eq!(done["event"], "done", "{done}");
    assert!(std::fs::metadata(&wav).unwrap().len() > 44_000);

    // Cancel a long request after the first chunk.
    send(
        json!({"op":"synthesize","id":"x","text":"Blessed is the man who has not walked in the counsel of the ungodly, nor stood in the way of sinners, nor sat in the seat of the scornful.","voice":"default"}),
    );
    let first = read();
    assert_eq!(first["event"], "chunk");
    send(json!({"op":"cancel","id":"x"}));
    let done = loop {
        let e = read();
        if e["event"] == "done" {
            break e;
        }
    };
    assert_eq!(done["cancelled"], true);

    send(json!({"op":"shutdown"}));
    assert_eq!(read()["event"], "bye");
    assert!(child.wait().unwrap().success());
}

#[cfg(target_os = "linux")]
#[test]
fn missing_models_report_linux_download_directory_and_recovery() {
    let home = tempfile::tempdir().unwrap();
    let models = home.path().join(".local/share/metanoia/models/qwen3");
    let result = Command::new(env!("CARGO_BIN_EXE_metanoia-tts"))
        .env("HOME", home.path())
        .env_remove("METANOIA_MODEL_DIR")
        .args(["--threads", "1"])
        .output()
        .unwrap();
    assert!(!result.status.success());
    let event: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(event["event"], "error");
    let message = event["message"].as_str().unwrap();
    assert!(message.contains(models.to_str().unwrap()));
    assert!(message.contains("Talker") && message.contains("Codec"));
    assert!(message.contains("Models & LAN"));
}
