//! `metanoia-tts`: resident TTS worker. NDJSON over stdin/stdout (see
//! `metanoia_tts::worker`), one model load per process, diagnostics on stderr.
//!
//! Usage: `metanoia-tts [--model-dir DIR] [--voices voices.json] [--base-dir DIR]
//! [--threads N] [--metal]`. The model dir defaults to `$METANOIA_MODEL_DIR`, else
//! `~/Library/Application Support/Metanoia/models/qwen3`.

use std::io::{self, BufReader};
use std::path::PathBuf;
use std::process::ExitCode;

use metanoia_qwen::pipeline::{LoadOptions, QwenTts};
use metanoia_tts::voice::VoiceRegistry;
use metanoia_tts::worker::{serve, WorkerInfo};
use metanoia_tts_worker::QwenEngine;

fn default_model_dir() -> PathBuf {
    if let Ok(d) = std::env::var("METANOIA_MODEL_DIR") {
        return PathBuf::from(d);
    }
    let home = std::env::var("HOME").unwrap_or_default();
    PathBuf::from(home).join("Library/Application Support/Metanoia/models/qwen3")
}

fn run() -> Result<(), String> {
    let mut model_dir = default_model_dir();
    let mut voices: Option<PathBuf> = None;
    let mut base = PathBuf::from(".");
    let mut opts = LoadOptions::default();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut val = |name: &str| args.next().ok_or_else(|| format!("{name} needs a value"));
        match a.as_str() {
            "--model-dir" => model_dir = PathBuf::from(val("--model-dir")?),
            "--voices" => voices = Some(PathBuf::from(val("--voices")?)),
            "--base-dir" => base = PathBuf::from(val("--base-dir")?),
            "--threads" => {
                opts.threads = Some(
                    val("--threads")?
                        .parse()
                        .map_err(|e| format!("--threads: {e}"))?,
                )
            }
            // Without the feature, fall back to CPU instead of failing the model load.
            #[cfg(feature = "metal")]
            "--metal" => opts.device = metanoia_qwen::pipeline::DeviceKind::Metal,
            #[cfg(not(feature = "metal"))]
            "--metal" => eprintln!("metanoia-tts: built without Metal; using the CPU"),
            other => return Err(format!("unknown argument {other}")),
        }
    }
    let registry = match &voices {
        Some(p) => Some(VoiceRegistry::load(p, &base).map_err(|e| e.to_string())?),
        None => None,
    };
    if opts.threads.is_none() {
        let headroom = metanoia_qwen::cpu::preflight_headroom();
        eprintln!(
            "metanoia-tts: preflight headroom={:?} threads={} prefetch_max={} ({})",
            headroom.tier,
            headroom.recommended_threads,
            headroom.max_prefetch_verses,
            headroom.advisory
        );
        opts.threads = Some(headroom.recommended_threads);
    }
    let tts = QwenTts::load(&model_dir, &opts).map_err(|e| format!("model load: {e}"))?;
    let mut engine = QwenEngine::new(tts, registry.as_ref());
    let info = WorkerInfo {
        name: "metanoia-tts".into(),
        version: env!("CARGO_PKG_VERSION").into(),
    };
    let stdin = BufReader::new(io::stdin());
    let mut stdout = io::stdout().lock();
    serve(&mut engine, stdin, &mut stdout, &info).map_err(|e| e.to_string())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("metanoia-tts: {e}");
            ExitCode::FAILURE
        }
    }
}
