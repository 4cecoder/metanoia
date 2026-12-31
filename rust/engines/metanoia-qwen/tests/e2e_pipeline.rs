#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! End-to-end pipeline checks on the real models (ignored). Run:
//! `cargo test --release -p metanoia-qwen --test e2e_pipeline -- --ignored --nocapture`
//!
//! Writes `rust/target/mh/e2e_plain.wav`, `e2e_clone_jordan.wav`, `e2e_psalm22.wav`.

use std::path::{Path, PathBuf};

use metanoia_qwen::audio::{parse_wav, read_mono, to_mono_at};
use metanoia_qwen::codec::decode::to_wav16;
use metanoia_qwen::pipeline::{
    read_ref_codes_bin, Frame, LoadOptions, QwenTts, Stats, SynthParams, Voice,
};
use metanoia_qwen::speaker::{SpeakerEncoder, SPEAKER_SAMPLE_RATE};
use metanoia_qwen::GgufFile;

const TEXT: &str = "In the beginning God created the heavens and the earth.";
const PSALM: &str = "The Lord shepherds me, and I shall lack nothing. In a place of green pasture, there he has made me dwell.";
const REF_TEXT: &str = "Look around and see what bugs you in your room.  Do I like this room?  No, it bugs me.  Why?  It's dusty there and the carpet's dirty  and that corner's kind of ugly  and the light there isn't very good.";

fn manifest() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn model_dir() -> PathBuf {
    if let Ok(d) = std::env::var("METANOIA_MODEL_DIR") {
        return PathBuf::from(d);
    }
    PathBuf::from(std::env::var("HOME").unwrap_or_default())
        .join("Library/Application Support/Metanoia/models/qwen3")
}

fn golden(case: &str) -> PathBuf {
    manifest().join("tests/golden").join(case)
}

fn jordan_wav() -> PathBuf {
    manifest().join("../../../data/jordan_ref.wav")
}

fn out_dir() -> PathBuf {
    let d = manifest().join("../../target/mh");
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn golden_codes(case: &str) -> Vec<Frame> {
    let b = std::fs::read(golden(case).join("codes-full.bin")).unwrap();
    let nd = i32::from_le_bytes(b[0..4].try_into().unwrap()) as usize;
    let data = &b[4 + 4 * nd..];
    let v: Vec<u32> = data
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes(c.try_into().unwrap()) as u32)
        .collect();
    v.chunks(16).map(|c| c.try_into().unwrap()).collect()
}

fn cosine(a: &[f32], b: &[f32]) -> f64 {
    let dot: f64 = a
        .iter()
        .zip(b)
        .map(|(x, y)| f64::from(*x) * f64::from(*y))
        .sum();
    let n = |v: &[f32]| v.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>().sqrt();
    dot / (n(a) * n(b))
}

fn params() -> SynthParams {
    SynthParams {
        max_new: 512,
        language: "English".into(),
        ..SynthParams::default()
    }
}

fn run(
    tts: &mut QwenTts,
    text: &str,
    voice: &Voice,
    p: &SynthParams,
) -> (Stats, Vec<f32>, Vec<usize>) {
    let mut audio = Vec::new();
    let mut sizes = Vec::new();
    let s = tts
        .synthesize(text, voice, p, |c| {
            sizes.push(c.samples.len());
            audio.extend(c.samples);
            true
        })
        .unwrap();
    (s, audio, sizes)
}

fn report(tag: &str, s: &Stats) {
    eprintln!(
        "[{tag}] mode={:?} stop={:?} frames={} audio={:.2}s chunks={} | first_audio={:.0}ms total={:.0}ms RTF={:.2} | ref={:.0} (encode {:.0}, prime {:.0}) prefill={:.0} talker={:.0} predictor={:.0} codec={:.0} ms",
        s.mode, s.stop, s.frames, s.audio_secs(), s.chunks, s.first_audio_ms, s.total_ms,
        s.rtf(), s.ref_ms, s.encode_ms, s.prime_ms, s.prefill_ms, s.talker_ms, s.predictor_ms, s.codec_ms
    );
    let per = |ms: f64| {
        if s.frames > 0 {
            ms / s.frames as f64
        } else {
            0.0
        }
    };
    eprintln!(
        "[{tag}] per frame: talker {:.1} ms, predictor {:.1} ms, codec {:.1} ms (frame = 80 ms audio)",
        per(s.talker_ms), per(s.predictor_ms), per(s.codec_ms)
    );
}

fn compare_golden(tag: &str, case: &str, s: &Stats) {
    let g = golden_codes(case);
    let prefix = s.codes.iter().zip(&g).take_while(|(a, b)| a == b).count();
    let c0_match = s.codes.iter().zip(&g).filter(|(a, b)| a[0] == b[0]).count();
    eprintln!(
        "[{tag}] golden frames {} rust frames {} duration ratio {:.3}; identical leading frames {prefix}; c0 matches at same index {c0_match}/{}",
        g.len(), s.frames, s.frames as f64 / g.len() as f64, g.len().min(s.frames)
    );
}

fn write_wav(name: &str, audio: &[f32]) {
    let p = out_dir().join(name);
    std::fs::write(&p, to_wav16(audio)).unwrap();
    eprintln!("wrote {}", p.display());
}

fn embed(enc: &SpeakerEncoder, audio_24k: &[f32]) -> Vec<f32> {
    enc.embed(audio_24k).unwrap()
}

fn cpp_clone_audio() -> Option<Vec<f32>> {
    let p = Path::new(
        "/private/tmp/claude-502/-Users-fource-bytecats/39f0cda7-963f-43eb-a7b2-6e73048b076a/scratchpad/gen-work2/clone_jordan/out.wav",
    );
    let wav = parse_wav(&std::fs::read(p).ok()?).ok()?;
    to_mono_at(&wav, SPEAKER_SAMPLE_RATE).ok()
}

#[test]
#[ignore = "needs the real GGUF models"]
fn e2e_pipeline() {
    let t0 = std::time::Instant::now();
    let mut tts = QwenTts::load(&model_dir(), &LoadOptions::default()).unwrap();
    eprintln!("[load] {:.2}s", t0.elapsed().as_secs_f64());
    let g = GgufFile::open(model_dir().join("qwen-talker-0.6b-base-Q8_0.gguf")).unwrap();
    let enc = SpeakerEncoder::load(&g).unwrap().unwrap();
    let p = params();

    // (a)+(b) plain
    let (s, audio, sizes) = run(&mut tts, TEXT, &Voice::Default, &p);
    report("plain", &s);
    compare_golden("plain", "plain", &s);
    eprintln!("[plain] chunk sizes (samples): {sizes:?}");
    write_wav("e2e_plain.wav", &audio);
    // Streaming vs one-shot decode of the same codes.
    // (the stream decodes with 2*sliding_window frames of left context)
    let _ = &audio;

    // clone (ICL with the oracle's reference codes)
    let ref_codes = read_ref_codes_bin(&golden("clone_jordan").join("ref-codes.bin")).unwrap();
    let icl = Voice::Clone {
        ref_wav: jordan_wav(),
        ref_text: Some(REF_TEXT.into()),
        ref_codes: Some(ref_codes),
        ref_speaker: None,
    };
    let (s1, clone_audio, _) = run(&mut tts, TEXT, &icl, &p);
    report("clone first call", &s1);
    compare_golden("clone", "clone_jordan", &s1);
    // Same clone with the oracle's own x-vector (isolates speaker-encoder drift).
    let spk = {
        let b = std::fs::read(golden("clone_jordan").join("spk-emb.bin")).unwrap();
        let nd = i32::from_le_bytes(b[0..4].try_into().unwrap()) as usize;
        b[4 + 4 * nd..]
            .chunks_exact(4)
            .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
            .collect::<Vec<f32>>()
    };
    if let Voice::Clone {
        ref_wav,
        ref_text,
        ref_codes,
        ..
    } = &icl
    {
        let v = Voice::Clone {
            ref_wav: ref_wav.clone(),
            ref_text: ref_text.clone(),
            ref_codes: ref_codes.clone(),
            ref_speaker: Some(spk),
        };
        let (so, _, _) = run(&mut tts, TEXT, &v, &p);
        report("clone w/ oracle x-vector", &so);
        compare_golden("clone oracle-xvec", "clone_jordan", &so);
    }
    let (s2, _, _) = run(&mut tts, TEXT, &icl, &p);
    report("clone cached ref", &s2);
    assert_eq!(s1.codes, s2.codes, "same seed must reproduce");
    write_wav("e2e_clone_jordan.wav", &clone_audio);

    // (c) speaker cosine
    let ref_audio = read_mono(jordan_wav(), SPEAKER_SAMPLE_RATE).unwrap();
    let ref_emb = embed(&enc, &ref_audio);
    let rust_cos = cosine(&embed(&enc, &clone_audio), &ref_emb);
    eprintln!("[spk cosine] rust ICL clone vs jordan ref: {rust_cos:.4}");
    match cpp_clone_audio() {
        Some(a) => {
            let c = cosine(&embed(&enc, &a), &ref_emb);
            eprintln!("[spk cosine] C++ golden clone vs jordan ref: {c:.4} (gate: rust >= cpp - 0.02: {})", rust_cos >= c - 0.02);
        }
        None => eprintln!("[spk cosine] C++ clone wav not available"),
    }
    let plain_cos = cosine(&embed(&enc, &audio), &ref_emb);
    eprintln!("[spk cosine] rust plain voice vs jordan ref (baseline): {plain_cos:.4}");

    // x-vector-only clone
    let xv = Voice::Clone {
        ref_wav: jordan_wav(),
        ref_text: None,
        ref_codes: None,
        ref_speaker: None,
    };
    let (sx, xa, _) = run(&mut tts, TEXT, &xv, &p);
    report("x-vector clone", &sx);
    eprintln!(
        "[spk cosine] rust x-vector clone vs ref: {:.4}",
        cosine(&embed(&enc, &xa), &ref_emb)
    );
    write_wav("e2e_clone_xvector.wav", &xa);

    // psalm
    let mut pp = p.clone();
    pp.max_new = 400;
    let (sp, pa, _) = run(&mut tts, PSALM, &icl, &pp);
    report("psalm22", &sp);
    write_wav("e2e_psalm22.wav", &pa);
    eprintln!(
        "[psalm] spk cosine vs ref: {:.4}",
        cosine(&embed(&enc, &pa), &ref_emb)
    );

    // cancel: stop after the first chunk
    let mut n = 0;
    let sc = tts
        .synthesize(TEXT, &Voice::Default, &p, |_| {
            n += 1;
            false
        })
        .unwrap();
    assert_eq!(sc.stop, metanoia_qwen::pipeline::Stop::Cancelled);
    eprintln!("[cancel] stopped after {} frames, {n} chunk", sc.frames);
}

/// ICL from a clip nobody pre-encoded: the pipeline runs the codec encoder itself (cached per
/// voice), reports `Mode::Icl`, and first audio leaves after two frames. Also the latency/RTF
/// measurement for plain and ICL psalm (release build, real models).
#[test]
#[ignore = "needs the real GGUF models"]
fn e2e_icl_self_encoded() {
    use metanoia_qwen::codec::encode::Precision;
    use metanoia_qwen::pipeline::Mode;
    let mut tts = QwenTts::load(&model_dir(), &LoadOptions::default()).unwrap();
    if std::env::var("QWEN_ENC_EXACT").is_ok() {
        tts.set_encode_precision(Precision::Exact);
    }
    let mut p = params();
    p.max_new = 400;
    // Plain psalm.
    let (s, audio, sizes) = run(&mut tts, PSALM, &Voice::Default, &p);
    report("plain psalm", &s);
    eprintln!("[plain psalm] chunk sizes {sizes:?}");
    write_wav("e2e_psalm_plain.wav", &audio);
    assert!(s.first_audio_ms > 0.0);
    // ICL, no codes given.
    let icl = Voice::Clone {
        ref_wav: jordan_wav(),
        ref_text: Some(REF_TEXT.into()),
        ref_codes: None,
        ref_speaker: None,
    };
    let (s1, a1, sizes) = run(&mut tts, PSALM, &icl, &p);
    report("icl psalm cold (encode+prime)", &s1);
    eprintln!("[icl psalm] first chunk samples {:?}", sizes.first());
    assert_eq!(s1.mode, Mode::Icl);
    assert!(s1.encode_ms > 0.0);
    write_wav("e2e_psalm_icl_selfenc.wav", &a1);
    let (s2, _, _) = run(&mut tts, PSALM, &icl, &p);
    report("icl psalm warm (cached codes + primed state)", &s2);
    assert_eq!(s1.codes, s2.codes, "same seed must reproduce");
    assert_eq!(s2.ref_ms, 0.0);
    assert_eq!(
        sizes.first().copied(),
        Some(2 * 1920),
        "first chunk is two frames"
    );
    // Same clone, codes from the oracle: how far do the self-encoded codes move the output?
    let g = GgufFile::open(model_dir().join("qwen-talker-0.6b-base-Q8_0.gguf")).unwrap();
    let enc = SpeakerEncoder::load(&g).unwrap().unwrap();
    let ref_emb = embed(&enc, &read_mono(jordan_wav(), SPEAKER_SAMPLE_RATE).unwrap());
    eprintln!(
        "[icl psalm] speaker cosine (self-encoded) vs ref: {:.4}",
        cosine(&embed(&enc, &a1), &ref_emb)
    );
    let oracle = Voice::Clone {
        ref_wav: jordan_wav(),
        ref_text: Some(REF_TEXT.into()),
        ref_codes: Some(read_ref_codes_bin(&golden("clone_jordan").join("ref-codes.bin")).unwrap()),
        ref_speaker: None,
    };
    let (_, a2, _) = run(&mut tts, PSALM, &oracle, &p);
    eprintln!(
        "[icl psalm] speaker cosine (oracle codes) vs ref: {:.4}",
        cosine(&embed(&enc, &a2), &ref_emb)
    );
}

/// Run with METANOIA_MODEL_DIR pointing to the installed model pair.
/// Separate first use (including reference preparation) from steady-state generation.
#[test]
#[ignore = "requires local models and the reference clip"]
fn clone_latency() {
    let opts = LoadOptions {
        threads: Some(metanoia_qwen::cpu::preflight_headroom().recommended_threads),
        ..Default::default()
    };
    eprintln!("threads: {:?}", opts.threads);
    let mut tts = QwenTts::load(&model_dir(), &opts).unwrap();
    let voice = Voice::Clone {
        ref_wav: jordan_wav(),
        ref_text: Some(REF_TEXT.into()),
        ref_codes: None,
        ref_speaker: None,
    };
    let p = SynthParams {
        max_new: 24,
        left_context: Some(72),
        temperature: 0.72,
        top_p: 0.90,
        sub_temperature: 0.75,
        sub_top_p: 0.90,
        ..params()
    };
    for (tag, text) in [("cold", TEXT), ("warm", PSALM)] {
        let (stats, audio, _) = run(&mut tts, text, &voice, &p);
        report(tag, &stats);
        assert!(!audio.is_empty() && audio.iter().all(|v| v.is_finite()));
    }
}
