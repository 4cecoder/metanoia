//! Offline unit and integration tests for `metanoia-asr`.
//!
//! No network access or external model weights are required.

use std::f32::consts::PI;

use candle_core::{Device, IndexOp, Tensor};
use metanoia_asr::decode::{
    apply_suppression_mask, assess_quality, beam_search_decode, compression_ratio, greedy_decode,
    is_timestamp_token, no_speech_probability, parse_timestamp_segments,
    seconds_to_timestamp_token, timestamp_to_seconds, DecodeOptions, SpecialTokens,
    SuppressionMask,
};
use metanoia_asr::dtw::{
    align_words_from_attention, dtw_align, median_filter_1d, snap_to_word_boundaries,
    WordTimestamp, WHISPER_FRAME_DURATION_S,
};
use metanoia_asr::mel::{
    hann_window_periodic, hz_to_mel_slaney, mel_to_hz_slaney, pad_or_trim, resample_24k_to_16k,
    slaney_mel_filterbank, MelConfig, MelExtractor, WHISPER_N_FFT, WHISPER_SAMPLE_RATE,
};
use metanoia_asr::model::{WhisperConfig, WhisperModel};
use metanoia_asr::vad::{detect_speech_chunks, frame_energy, frame_zcr, VadConfig};
use metanoia_asr::{wer, AsrEngine, PartialTranscript, Result, TranscribeOptions, WhisperAsr};

fn sine_wave(freq_hz: f32, sample_rate: u32, duration_s: f32, amp: f32) -> Vec<f32> {
    let n = (sample_rate as f32 * duration_s) as usize;
    (0..n)
        .map(|i| amp * (2.0 * PI * freq_hz * i as f32 / sample_rate as f32).sin())
        .collect()
}

#[test]
fn mel_hann_and_slaney_invariants() {
    let hann = hann_window_periodic(WHISPER_N_FFT);
    assert_eq!(hann.len(), WHISPER_N_FFT);
    assert!(hann[0].abs() < 1e-6);
    assert!((hann[WHISPER_N_FFT / 2] - 1.0).abs() < 1e-6);
    assert!((hann[1] - hann[WHISPER_N_FFT - 1]).abs() < 1e-6);

    for &hz in &[0.0f32, 200.0, 999.0, 1000.0, 4000.0, 8000.0] {
        let m = hz_to_mel_slaney(hz);
        let back = mel_to_hz_slaney(m);
        assert!(
            (back - hz).abs() < 1e-2,
            "roundtrip failed for {hz} Hz: {back}"
        );
    }

    for cfg in [MelConfig::whisper_80(), MelConfig::whisper_128()] {
        let fb = slaney_mel_filterbank(&cfg);
        assert_eq!(fb.len(), cfg.n_mels * cfg.n_freq());
        assert!(fb.iter().all(|&v| v >= 0.0 && v.is_finite()));
        // Every mel filter should have positive area.
        for m in 0..cfg.n_mels {
            let row = &fb[m * cfg.n_freq()..(m + 1) * cfg.n_freq()];
            let sum: f32 = row.iter().sum();
            assert!(sum > 0.0, "empty mel filter at bin {m}");
        }
    }
}

#[test]
fn mel_log10_clamp_and_frequency_localization() -> Result<()> {
    let audio = sine_wave(440.0, WHISPER_SAMPLE_RATE, 1.0, 0.5);
    assert_eq!(audio.len(), 16_000);

    for cfg in [MelConfig::whisper_80(), MelConfig::whisper_128()] {
        let extractor = MelExtractor::new(cfg)?;
        let spec = extractor.extract(&audio)?;
        assert_eq!(spec.n_mels, cfg.n_mels);
        assert_eq!(spec.n_frames, 100);
        assert_eq!(spec.data.len(), cfg.n_mels * 100);

        let min_v = spec.data.iter().copied().fold(f32::INFINITY, f32::min);
        let max_v = spec.data.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        assert!(min_v.is_finite() && max_v.is_finite());
        // Whisper clamps dynamic range to 8.0 dB-decade then divides by 4.0 -> span <= 2.0.
        assert!(
            max_v - min_v <= 2.0 + 1e-4,
            "dynamic range exceeded 2.0: min={min_v}, max={max_v}"
        );

        // 440 Hz sits in the lower mel bins; energy there should beat high-frequency bins.
        let low_bin_peak = (0..cfg.n_mels / 4)
            .filter_map(|m| spec.get(m, 50))
            .fold(f32::NEG_INFINITY, f32::max);
        let high_bin_peak = (cfg.n_mels * 3 / 4..cfg.n_mels)
            .filter_map(|m| spec.get(m, 50))
            .fold(f32::NEG_INFINITY, f32::max);
        assert!(
            low_bin_peak > high_bin_peak + 0.5,
            "440 Hz sine should peak in low mel bins: low={low_bin_peak}, high={high_bin_peak}"
        );
    }

    // Pad/trim check.
    let trimmed = pad_or_trim(&audio, 1600);
    assert_eq!(trimmed.len(), 1600);
    let padded = pad_or_trim(&audio[..100], 320);
    assert_eq!(padded.len(), 320);
    assert!(padded[100..].iter().all(|&v| v == 0.0));
    Ok(())
}

#[test]
fn resample_24k_to_16k_preserves_dc_and_tone() {
    let dc_24k = vec![0.75f32; 24_000];
    let dc_16k = resample_24k_to_16k(&dc_24k);
    assert_eq!(dc_16k.len(), 16_000);
    // Check interior samples away from filter edge.
    for &s in &dc_16k[64..dc_16k.len() - 64] {
        assert!((s - 0.75).abs() < 1e-3, "DC drift: {s}");
    }

    let tone_24k = sine_wave(440.0, 24_000, 0.5, 0.8);
    let tone_16k = resample_24k_to_16k(&tone_24k);
    assert_eq!(tone_16k.len(), 8_000);
    // Zero-crossing rate of a 440 Hz sine at 16 kHz is ~ 2 * 440 / 16000 = 0.055.
    let zcr = frame_zcr(&tone_16k[64..tone_16k.len() - 64]);
    assert!(
        (zcr - 0.055).abs() < 0.005,
        "resampled 440 Hz tone ZCR mismatch: {zcr}"
    );
}

#[test]
fn vad_splits_speech_bursts_and_caps_at_30s() {
    let cfg = VadConfig::default();

    // Pure silence -> 0 chunks.
    let silence = vec![0.0f32; 16_000 * 2];
    assert!(detect_speech_chunks(&silence, &cfg).is_empty());

    // Two 1-second speech bursts separated by 1 second of silence.
    let mut two_bursts = Vec::new();
    two_bursts.extend(vec![0.0f32; 8_000]); // 0.5 s lead silence
    two_bursts.extend(sine_wave(300.0, 16_000, 1.0, 0.3));
    two_bursts.extend(vec![0.0f32; 16_000]); // 1.0 s gap
    two_bursts.extend(sine_wave(400.0, 16_000, 1.0, 0.3));
    two_bursts.extend(vec![0.0f32; 8_000]); // 0.5 s tail silence

    let chunks = detect_speech_chunks(&two_bursts, &cfg);
    assert_eq!(chunks.len(), 2);
    assert!(chunks[0].start_s < 0.5); // padded into lead silence
    assert!(chunks[0].end_s > 1.5);
    assert!(chunks[0].end_sample <= chunks[1].start_sample);
    assert!(chunks[0].avg_energy > cfg.energy_threshold);
    assert!(chunks[1].start_s < 2.5);
    assert!(chunks[1].end_s > 3.5);

    // 42 seconds of continuous speech must be split into chunks <= 30.0 s.
    let long_speech = sine_wave(320.0, 16_000, 42.0, 0.25);
    let long_chunks = detect_speech_chunks(&long_speech, &cfg);
    assert!(long_chunks.len() >= 2);
    for c in &long_chunks {
        assert!(
            c.duration_s() <= cfg.max_chunk_s + 1e-6,
            "chunk exceeded 30s cap: {}s",
            c.duration_s()
        );
    }
    for pair in long_chunks.windows(2) {
        assert!(pair[0].end_sample <= pair[1].start_sample);
    }

    // Alternating +1/-1 Nyquist noise has ZCR = 1.0 > zcr_max and should be rejected.
    let nyquist: Vec<f32> = (0..16_000)
        .map(|i| if i % 2 == 0 { 0.5 } else { -0.5 })
        .collect();
    assert!(frame_energy(&nyquist) > 0.4);
    assert!(frame_zcr(&nyquist) > 0.99);
    assert!(detect_speech_chunks(&nyquist, &cfg).is_empty());
}

#[test]
fn dtw_word_alignment_and_word_snap() -> Result<()> {
    // Median filter suppresses isolated spike.
    let noisy = vec![0.1, 0.1, 9.9, 0.1, 0.1, 0.1, 0.1];
    let clean = median_filter_1d(&noisy, 3);
    assert!((clean[2] - 0.1).abs() < 1e-6);

    // 3 tokens aligned cleanly across 15 frames (frames 0..5, 5..10, 10..15).
    let n_tokens = 3;
    let n_frames = 15;
    let mut attn = vec![0.01f32; n_tokens * n_frames];
    for t in 0..n_tokens {
        for f in (t * 5)..((t + 1) * 5) {
            attn[t * n_frames + f] = 1.0;
        }
    }

    let neg_cost: Vec<f32> = attn.iter().map(|&v| -v).collect();
    let path = dtw_align(&neg_cost, n_tokens, n_frames)?;
    assert_eq!(path.first().copied(), Some((0, 0)));
    assert_eq!(path.last().copied(), Some((n_tokens - 1, n_frames - 1)));
    for pair in path.windows(2) {
        assert!(pair[0].0 <= pair[1].0 && pair[0].1 <= pair[1].1);
    }

    let words = vec![
        ("in".to_string(), vec![0], 0.95),
        ("the".to_string(), vec![1], 0.90),
        ("beginning".to_string(), vec![2], 0.98),
    ];
    let aligned = align_words_from_attention(
        &words,
        &attn,
        n_tokens,
        n_frames,
        WHISPER_FRAME_DURATION_S,
        1.0,
    )?;
    assert_eq!(aligned.len(), 3);
    for w in &aligned {
        assert!(w.start_s >= 1.0);
        assert!(w.end_s >= w.start_s);
    }
    assert!(aligned[0].end_s <= aligned[1].start_s + 1e-6);
    assert!(aligned[1].end_s <= aligned[2].start_s + 1e-6);

    // Word-snap helper.
    let ts = vec![
        WordTimestamp {
            word: "grace".into(),
            start_s: 1.00,
            end_s: 1.40,
            prob: 0.9,
        },
        WordTimestamp {
            word: "and".into(),
            start_s: 1.45,
            end_s: 1.70,
            prob: 0.9,
        },
        WordTimestamp {
            word: "peace".into(),
            start_s: 1.75,
            end_s: 2.20,
            prob: 0.9,
        },
    ];
    let (s, e) = snap_to_word_boundaries(&ts, 1.04, 2.15, 0.10);
    assert!((s - 1.00).abs() < 1e-6);
    assert!((e - 2.20).abs() < 1e-6);

    // Out-of-tolerance boundaries remain unchanged.
    let (s2, e2) = snap_to_word_boundaries(&ts, 0.20, 3.50, 0.10);
    assert!((s2 - 0.20).abs() < 1e-6);
    assert!((e2 - 3.50).abs() < 1e-6);
    Ok(())
}

#[test]
fn decode_timestamps_suppression_heuristics_and_greedy_vs_beam() -> Result<()> {
    let special = SpecialTokens::synthetic(64);
    let ts_0 = seconds_to_timestamp_token(0.0, &special);
    let ts_10 = seconds_to_timestamp_token(0.20, &special);
    assert!(is_timestamp_token(ts_0, &special));
    assert_eq!(timestamp_to_seconds(ts_0, &special), Some(0.0));
    let secs_10 = timestamp_to_seconds(ts_10, &special).unwrap_or(-1.0);
    assert!((secs_10 - 0.20).abs() < 1e-6);
    assert!(!is_timestamp_token(1, &special));

    // Timestamp segment parsing.
    let segs =
        parse_timestamp_segments(&[ts_0, 1, 2, ts_10], &[0.9, 0.8, 0.7, 0.95], &special, 1.0);
    assert_eq!(segs.len(), 1);
    assert_eq!(segs[0].tokens, vec![1, 2]);
    assert!((segs[0].end_s - 0.20).abs() < 1e-6);

    // Suppression mask blocks explicit tokens, EOT at step 0, and backwards timestamps.
    let mut logits = vec![1.0f32; special.vocab_size];
    let mask = SuppressionMask {
        suppress_tokens: vec![5],
        suppress_blank: true,
        suppress_timestamps: false,
        max_initial_timestamp_index: Some(4),
    };
    apply_suppression_mask(&mut logits, 0, &[], &mask, &special);
    assert!(logits[5].is_infinite() && logits[5].is_sign_negative());
    assert!(logits[special.eot as usize].is_infinite());
    assert!(logits[special.sot as usize].is_infinite());
    assert!(logits[(special.timestamp_begin + 5) as usize].is_infinite());

    // Monotonic timestamp enforcement on later step.
    let mut logits2 = vec![1.0f32; special.vocab_size];
    apply_suppression_mask(
        &mut logits2,
        2,
        &[special.timestamp_begin + 3, 2],
        &mask,
        &special,
    );
    assert!(logits2[(special.timestamp_begin + 2) as usize].is_infinite());
    assert!(logits2[(special.timestamp_begin + 3) as usize].is_finite());

    // Greedy vs beam search on a branching tree:
    // Step 0: token 1 has slightly higher logit (2.1) than token 2 (2.0).
    // Step 1 after [1]: token 3 has low logit (0.1) vs EOT (0.0) -> poor continuation.
    // Step 1 after [2]: token 4 has very high logit (8.0) -> much better overall sequence!
    let step_fn = |history: &[u32]| -> Result<Vec<f32>> {
        let mut l = vec![-10.0f32; special.vocab_size];
        match history {
            [_sot, _tr] => {
                l[1] = 2.1;
                l[2] = 2.0;
            }
            [_sot, _tr, 1] => {
                l[3] = 0.1;
                l[4] = 0.0;
                l[5] = 0.0;
                l[6] = 0.0;
            }
            [_sot, _tr, 2] => {
                l[4] = 8.0;
            }
            _ => {
                l[special.eot as usize] = 10.0;
            }
        }
        Ok(l)
    };

    let prompt = vec![special.sot, special.transcribe];
    let greedy_opts = DecodeOptions {
        beam_size: 1,
        max_tokens: 4,
        suppression: SuppressionMask {
            suppress_timestamps: true,
            ..SuppressionMask::default()
        },
        ..DecodeOptions::default()
    };
    let beam_opts = DecodeOptions {
        beam_size: 3,
        ..greedy_opts.clone()
    };

    let greedy_res = greedy_decode(&prompt, &greedy_opts, &special, step_fn)?;
    let beam_res = beam_search_decode(&prompt, &beam_opts, &special, step_fn)?;
    assert_eq!(greedy_res.tokens, vec![1, 3]);
    assert_eq!(beam_res.tokens, vec![2, 4]);
    assert!(beam_res.avg_logprob > greedy_res.avg_logprob);

    // Quality heuristics: compression ratio and no-speech probability.
    let normal_cr = compression_ratio("In the beginning was the Word, and the Word was with God.");
    let loop_cr = compression_ratio(&"thank you thank you ".repeat(20));
    assert!(normal_cr < 2.0, "normal prose CR too high: {normal_cr}");
    assert!(loop_cr > 2.4, "repetitive loop CR too low: {loop_cr}");

    let mut ns_logits = vec![-5.0f32; special.vocab_size];
    ns_logits[special.no_speech as usize] = 5.0;
    let nsp = no_speech_probability(&ns_logits, special.no_speech);
    assert!(nsp > 0.99);

    let quality = assess_quality(&"repeat ".repeat(30), &greedy_res, &greedy_opts);
    assert!(quality.is_hallucination);
    Ok(())
}

#[test]
fn synthetic_whisper_forward_and_kv_cache_parity() -> Result<()> {
    // Validate standard presets.
    WhisperConfig::tiny().validate()?;
    WhisperConfig::base().validate()?;
    WhisperConfig::small().validate()?;

    let cfg = WhisperConfig::tiny_synthetic();
    let device = Device::Cpu;
    let model = WhisperModel::synthetic(cfg, &device)?;

    // Encode a synthetic mel tensor [1, 80, 64] -> [1, 32, 32].
    let mel_vals = vec![0.25f32; cfg.n_mels * 64];
    let mel = Tensor::from_slice(&mel_vals, (1, cfg.n_mels, 64), &device)?;
    let enc_out = model.encode(&mel)?;
    assert_eq!(enc_out.dims(), &[1, 32, cfg.n_audio_state]);

    // Compare full-sequence decode (no prior cache) vs incremental KV-cached decode.
    let seq = [42u32, 44, 1, 2, 3];
    let full_toks = Tensor::from_slice(&seq, (1, seq.len()), &device)?;
    let mut full_cache = model.new_kv_cache();
    let full_out = model.decode(&full_toks, &enc_out, &mut full_cache, true)?;
    assert_eq!(full_out.logits.dims(), &[1, seq.len(), cfg.n_vocab]);
    assert_eq!(full_out.cross_attentions.len(), cfg.n_text_layer);

    // Cross-attention weights must be valid probability distributions over encoder frames.
    let attn0 = full_out.cross_attentions[0]
        .i((0, 0, 0))?
        .to_vec1::<f32>()?;
    let attn_sum: f32 = attn0.iter().sum();
    assert!(
        (attn_sum - 1.0).abs() < 1e-4,
        "cross-attn sum != 1: {attn_sum}"
    );

    let mut inc_cache = model.new_kv_cache();
    let mut last_inc_logits = Vec::new();
    for &tok in &seq {
        let step_t = Tensor::from_slice(&[tok], (1, 1), &device)?;
        let step_out = model.decode(&step_t, &enc_out, &mut inc_cache, false)?;
        last_inc_logits = step_out.logits.i((0, 0))?.to_vec1::<f32>()?;
    }
    let last_full_logits = full_out.logits.i((0, seq.len() - 1))?.to_vec1::<f32>()?;

    let max_diff = last_full_logits
        .iter()
        .zip(last_inc_logits.iter())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(
        max_diff < 1e-4,
        "KV cache logits diverged from full pass: max_diff={max_diff}"
    );
    Ok(())
}

#[test]
fn whisper_asr_streaming_and_beam_end_to_end() -> Result<()> {
    let cfg = WhisperConfig::tiny_synthetic();
    let engine = WhisperAsr::synthetic(cfg, &Device::Cpu)?;

    // Build two distinct speech bursts separated by silence so VAD emits 2 chunks.
    let mut audio = Vec::new();
    audio.extend(vec![0.0f32; 4_000]);
    audio.extend(sine_wave(350.0, WHISPER_SAMPLE_RATE, 0.5, 0.4));
    audio.extend(vec![0.0f32; 12_000]);
    audio.extend(sine_wave(450.0, WHISPER_SAMPLE_RATE, 0.5, 0.4));
    audio.extend(vec![0.0f32; 4_000]);

    let mut opts = TranscribeOptions::default();
    opts.decode.max_tokens = 6;
    opts.decode.suppression.suppress_timestamps = true;
    opts.word_timestamps = true;

    let mut partials: Vec<PartialTranscript> = Vec::new();
    let transcript = engine.transcribe_streaming(&audio, &opts, &mut |p| partials.push(p))?;

    assert_eq!(partials.len(), 2);
    assert_eq!(partials[0].chunk_index, 0);
    assert_eq!(partials[0].total_chunks, 2);
    assert!(!partials[0].is_final);
    assert_eq!(partials[1].chunk_index, 1);
    assert!(partials[1].is_final);
    assert_eq!(transcript.segments.len(), 2);
    assert!(!transcript.text.is_empty());
    assert!(!transcript.words.is_empty());

    // Monotonic word timestamps across chunks.
    for pair in transcript.words.windows(2) {
        assert!(pair[0].start_s <= pair[1].start_s + 1e-6);
    }

    // Beam search path also works end-to-end.
    opts.decode.beam_size = 2;
    let beam_transcript = engine.transcribe(&audio, &opts)?;
    assert_eq!(beam_transcript.segments.len(), 2);
    assert!(!beam_transcript.text.is_empty());
    Ok(())
}

#[test]
fn wer_calculation_invariants() {
    assert!((wer("", "") - 0.0).abs() < 1e-9);
    assert!((wer("", "extra") - 1.0).abs() < 1e-9);
    assert!(
        (wer(
            "In the beginning, was the Word!",
            "in the beginning was the word"
        ) - 0.0)
            .abs()
            < 1e-9
    );
    // 1 substitution out of 4 words = 0.25.
    assert!((wer("the lord is good", "the lord is great") - 0.25).abs() < 1e-9);
    // 1 deletion out of 4 words = 0.25.
    assert!((wer("the lord is good", "the lord good") - 0.25).abs() < 1e-9);
    // 1 insertion out of 4 words = 0.25.
    assert!((wer("the lord is good", "the lord is very good") - 0.25).abs() < 1e-9);
}
