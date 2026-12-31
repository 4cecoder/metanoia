#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Real-time Live Voice Call TDD suite (CI-enforced).
//!
//! Verifies:
//! 1. Incremental token-to-clause streaming emits the first speakable clause BEFORE the full
//!    LLM reply finishes generating.
//! 2. Instant barge-in cancels an in-flight generation turn within a strict < 20 ms budget and
//!    invalidates any stale tokens from the interrupted turn.
//! 3. End-to-end call orchestration (transcript -> streaming reply -> first TTS clause) stays
//!    within strict real-time latency budgets.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use metanoia_tutor::realtime::{CallSession, ClauseAccumulator};
use metanoia_tutor::{TutorContext, TutorWord};

fn john_3_16_ctx() -> TutorContext {
    TutorContext {
        reference: "John 3:16".into(),
        verse_text: "For God so loved the world, that he gave his only begotten Son.".into(),
        words: vec![
            TutorWord {
                original: "ἠγάπησεν".into(),
                transliteration: "egapesen".into(),
                lemma: "ἀγαπάω".into(),
                strongs: "G25".into(),
                morph: "V-AAI-3S".into(),
                gloss: "loved".into(),
                definition: "to love with steadfast, self-giving devotion".into(),
            },
            TutorWord {
                original: "κόσμον".into(),
                transliteration: "kosmon".into(),
                lemma: "κόσμος".into(),
                strongs: "G2889".into(),
                morph: "N-ASM".into(),
                gloss: "world".into(),
                definition: "the ordered universe or humanity".into(),
            },
        ],
    }
}

#[test]
fn streaming_clause_splitter_emits_first_clause_before_full_reply_finishes() {
    let mut acc = ClauseAccumulator::new();
    let mut emitted = Vec::new();
    let tokens = [
        "In ",
        "John ",
        "3:16, ",
        "egapesen ",
        "means ",
        "loved. ",
        "It ",
        "is ",
        "an ",
        "aorist ",
        "active ",
        "verb.",
    ];

    let mut first_clause_at_token = None;
    for (idx, tok) in tokens.iter().enumerate() {
        if let Some(clause) = acc.push_token(tok) {
            if first_clause_at_token.is_none() {
                first_clause_at_token = Some(idx);
            }
            emitted.push(clause);
        }
    }
    if let Some(tail) = acc.finish() {
        emitted.push(tail);
    }

    assert_eq!(
        first_clause_at_token,
        Some(5),
        "first clause must emit immediately at sentence boundary before remaining tokens finish"
    );
    assert_eq!(emitted.len(), 2, "expected 2 clauses, got {emitted:?}");
    assert_eq!(emitted[0], "In John 3:16, egapesen means loved.");
    assert_eq!(emitted[1], "It is an aorist active verb.");
}

#[test]
fn barge_in_cancels_inflight_generation_within_20ms() {
    let session = Arc::new(CallSession::new());
    let (turn_id, cancel) = session.begin_turn();
    assert!(session.is_turn_active(turn_id));

    let produced = Arc::new(AtomicUsize::new(0));
    let produced_bg = Arc::clone(&produced);
    let done_at: Arc<Mutex<Option<Instant>>> = Arc::new(Mutex::new(None));
    let done_at_bg = Arc::clone(&done_at);

    // Synchronize at a real token boundary. A fixed startup sleep can expire
    // before the worker even starts on a busy runner.
    let (worker_ready, ready) = mpsc::sync_channel(0);
    let worker = thread::spawn(move || {
        for i in 0..40 {
            if i == 2 {
                worker_ready.send(()).unwrap();
            }
            if cancel.is_cancelled() {
                break;
            }
            produced_bg.fetch_add(1, Ordering::SeqCst);
            // Simulate five milliseconds of token computation. Sleeping here
            // measures timer coalescing on macOS instead of the cancellation check.
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(5) {
                std::hint::spin_loop();
            }
        }
        *done_at_bg.lock().unwrap() = Some(Instant::now());
    });

    // Let a couple tokens stream, then trigger instant barge-in.
    ready.recv_timeout(Duration::from_secs(5)).unwrap();
    let barge_started = Instant::now();
    session.barge_in();

    assert!(!session.is_turn_active(turn_id));
    worker.join().unwrap();
    let worker_done = done_at.lock().unwrap().expect("worker should record stop");
    let cancel_latency = worker_done.saturating_duration_since(barge_started);
    eprintln!(
        "[REALTIME-CORE] barge_in cancel latency = {:.2} ms (tokens produced before halt = {})",
        cancel_latency.as_secs_f64() * 1000.0,
        produced.load(Ordering::SeqCst)
    );

    assert!(
        !session.is_turn_active(turn_id),
        "interrupted turn_id must immediately be inactive"
    );
    assert!(
        cancel_latency <= Duration::from_millis(20),
        "barge-in cancellation exceeded 20 ms budget: {cancel_latency:?}"
    );
    assert!(
        (2..10).contains(&produced.load(Ordering::SeqCst)),
        "generation should halt early on barge-in, produced {}",
        produced.load(Ordering::SeqCst)
    );
}

#[test]
fn realtime_roundtrip_latency_budget_to_first_tts_clause() {
    let session = CallSession::new();
    let ctx = john_3_16_ctx();
    let started = Instant::now();
    let mut first_clause_ms: Option<f64> = None;
    let mut clauses = Vec::new();

    let (turn_id, cancel) = session.begin_turn();
    metanoia_tutor::realtime::stream_offline_reply(
        &ctx,
        "Break down the grammar",
        &cancel,
        |clause| {
            if session.is_turn_active(turn_id) {
                if first_clause_ms.is_none() {
                    first_clause_ms = Some(started.elapsed().as_secs_f64() * 1000.0);
                }
                clauses.push(clause.to_owned());
            }
        },
    );

    let first_ms = first_clause_ms.expect("expected at least one streamed clause");
    eprintln!(
        "[REALTIME-CORE] first_clause_ms = {:.3} ms (clauses = {})",
        first_ms,
        clauses.len()
    );
    assert!(
        first_ms <= 50.0,
        "first TTS clause exceeded 50 ms budget: {first_ms:.2} ms"
    );
    assert!(!clauses.is_empty());
    assert!(
        !clauses[0].contains('(') && !clauses[0].contains("G25"),
        "streamed TTS clause must be clean human-speakable text: {:?}",
        clauses[0]
    );
}

#[test]
fn concurrent_turns_keep_only_the_newest_token() {
    let session = CallSession::new();
    let turns = thread::scope(|scope| {
        let handles: Vec<_> = (0..8)
            .map(|_| scope.spawn(|| session.begin_turn()))
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert_eq!(turns.iter().filter(|(_, t)| !t.is_cancelled()).count(), 1);
    for (id, token) in &turns {
        assert_eq!(session.is_turn_active(*id), !token.is_cancelled());
    }
    session.barge_in();
    assert!(turns.iter().all(|(_, token)| token.is_cancelled()));
}
