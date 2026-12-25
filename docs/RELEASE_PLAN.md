# Release plan and feature lock (from 2026-11-30)

> **Historical record.** This plan records release scope decisions. Published downloads are listed in the [reader guide](../README.md#download-metanoia). [Documentation index](index.md)

Goal: ship the **essentials**, done to an industry-standard bar on desktop and Android,
then add features one locked release at a time. Logic lives in Rust (`rust/`); Kotlin
and egui only draw state and send actions.

## Rules

1. **Feature lock.** Each cut has a written scope (below). Anything not listed waits for
   the next cut, however small. New ideas go to "Later" with one line on why.
2. **A cut ships when every gate passes**, not on a date.
3. **Bugs beat features.** A reported bug in a shipped essential jumps the queue.
4. **One source of truth:** behaviour in the Rust core with tests; UIs stay thin.

## Gates (every cut)

- `cargo fmt`, workspace clippy `-D warnings`, `cargo test --workspace`, Android unit tests.
- Desktop: the headed `mh qa` run passes, and the founder checks the reader, Books, search, notes and narration on the Mac.
- Android: an on-device pass on the Pixel (screenshots of every tab), no crash or ANR in logcat.
- Update path: the previous release updates itself to this one on both platforms.
- Release notes list what's new, what's known broken and what's next.

## Cut `2026.12.01` (Cargo `2026.12.1`): the essentials (locked)

| Area | Desktop | Android | Status |
| --- | --- | --- | --- |
| Read continuously across chapters | yes | yes | done |
| Books → chapter picker (filter, current marked) | redesigned sheet | two-step picker | done |
| Greek / English, parallel text | yes | yes | done |
| Greek OT | personal Swete shard (not in releases); releases say plainly when Brenton is shown | same | done |
| Tap a verse: highlight, bookmark, note, copy, share | yes | yes | done |
| Study: words, Strong's lexicon, cross refs | inspector | sheet | done |
| Search | yes | yes | done |
| Library: bookmarks, highlights, notes | yes | yes | done |
| Settings: theme, text sizes, verse numbers | yes | yes | done |
| Reading stats | yes | yes (card) | done |
| Narration | Qwen3 clones + verifier | phone voices, speed, pitch, voice picker | done |
| Deep links `metanoia://bible/...` | n/a | yes (parsed in Rust) | done |
| Silent update | yes | one-tap (Rust check + verified APK) | done, **needs a real update test** |
| Legacy Kotlin app removed | n/a | yes | done |

Open before the cut: the gates above, especially the Pixel pass and a real
2026.11.30 → 2026.12.01 update on both platforms.

## Next cuts (each locked when it starts)

| Cut | Scope | Why this order |
| --- | --- | --- |
| next: "voice on the phone" | Qwen3 clone voices on Android through the same Rust engine (JNI audio sink already in place), clone from the phone (record/import, Whisper check), predictor speedups for phone CPUs, pre-rendering the next chapters while charging | Founder priority (2026-11-30): narration and voice customization matter most. |
| then "study depth" | interlinear in the reader (both), word search by Strong's, cross-ref preview, notes editing, dictate notes | Competes with Logos on depth, not menus. |
| then "trust" | first-party feedback + crash upload (opt-in), clean Swete OCR toward a shippable CC0 Greek OT | Needs an endpoint and proofreading time. |
| later | sync Mac ↔ Pixel, reading plans, mods/hot reload, Glass v2 | Bigger designs; not essentials. |

## Not planned

Same as `docs/ROADMAP.md`: no NKJV/MT, no Play Store, no NC/ND text bundled, no runtime
Python/C++/yt-dlp, no Logos-style menu sprawl.
