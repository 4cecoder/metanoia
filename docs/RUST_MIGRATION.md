# Metanoia → Rust core migration spec

**Status:** in progress (branch `rust-core`, one squashed PR)
**Date:** 2026-11-26

## Goal

One Rust core shared by every client. Zig is removed.

| Layer | Today | Target |
| --- | --- | --- |
| Domain, DB, search, stats | Zig (`src/`) + duplicated Kotlin (`mobile/.../bible`) | `rust/crates/metanoia-core`, `metanoia-db` |
| Scrapers | Zig `native_scraper.zig` + Kotlin scrapers | `metanoia-scrape` |
| TTS + voice cloning | Zig `aikit` → qwentts.cpp/GGML; Python MLX server; Kotlin remote gateway | `metanoia-tts`: GGML via FFI (Metal / Vulkan / CPU), remote backend kept |
| App state | GTK `app_state.zig`; Kotlin `MainViewModel` | `metanoia-state`: one reducer + effects, shared by all UIs |
| Desktop UI | GTK4 (Zig) | `apps/desktop`: egui/eframe on wgpu (Vulkan on Linux/Windows, Metal on macOS) |
| Android UI | Compose + Kotlin business logic | Compose + Material 3 **UI only**, calling Rust through a thin JNI layer (`metanoia-jni`) |
| Asset delivery | everything in APK / repo | versioned asset packs → OBB on Android, an app-support dir on desktop |

iOS (Swift) is out of scope for this PR. Once the core is stable it can reuse the same core through a C ABI.

## Workspace layout

```
rust/
  Cargo.toml                 workspace
  crates/
    metanoia-core/           pure: canon, BibleBook, refs, deep links, reading stats, settings schema. No IO.
    metanoia-db/             rusqlite (bundled). Read-only content DB + separate read/write user DB.
    metanoia-scrape/         reqwest(rustls) + scraper. BibleHub interlinear, BibleGateway, Wikisource.
    metanoia-assets/         asset-pack manifest, resolver, sha256 verification, OBB/zip reader.
    metanoia-state/          State, Action, reduce(), Effect; JSON snapshot for FFI.
    metanoia-tts/            Engine trait; RemoteEngine; QwenEngine (feature `qwen` → qwentts.cpp FFI,
                             sub-features metal/vulkan); voice registry; WAV; streaming chunks.
    metanoia-jni/            cdylib for Android. Thin: init/dispatch/snapshot/subscribe/audio-callback.
  apps/
    desktop/                 eframe + egui (wgpu renderer), cpal audio.
```

## State management

Today the state is spread across GTK globals and a 1k-line Android ViewModel. The target is one source of truth:

- `State` is a plain serde struct: current passage, version, layout, selection, panels, TTS status, settings, async job states.
- `Action` is a serde enum (user intents and effect results).
- `reduce(&mut State, Action) -> Vec<Effect>` is **pure**, so every behaviour is unit-tested without IO.
- `Effect`s (DB query, scrape, synthesize, persist) run on a core-owned runtime. Their results come back as `Action`s.
- UIs render from `State` and only send `Action`s. Android receives JSON snapshots/diffs over JNI and maps them to an immutable `StateFlow`. egui reads `State` directly.

## Split binary + asset packs (by update likelihood)

| Tier | Contents | Changes | Android | Desktop |
| --- | --- | --- | --- | --- |
| code | Rust core, UI | every release | APK (small, per-ABI `arm64-v8a`) | app binary |
| content | `bible.db` (43 MB), lexicon, voices.json + reference WAVs | occasionally | `patch.<ver>.com.bytecats.metanoia.obb` | `content-<ver>.pack` |
| models | Qwen3-TTS talker + codec GGUF (~1 GB) | rarely | `main.<ver>.com.bytecats.metanoia.obb` | `models-<ver>.pack` |
| user | notes, highlights, bookmarks, favorites, vocab, stats | user | app-private `user.db` | app-support `user.db` |

- Each pack is a stored (uncompressed) zip with `manifest.json` (`pack_id`, `version`, files + sha256 + size, `min_core`). This allows mmap and direct reads with no extraction for GGUF. SQLite is extracted once, then verified.
- The core verifies manifests and refuses mismatches with a typed error. It never downloads implicitly.
- **User data moves out of `bible.db` into `user.db`**, so updating the content pack never touches notes or highlights. A one-time migration copies the existing user tables out of the old on-device `bible.db`. This needs a TDD migration test.
- Sideload ships the OBBs with `adb push … /sdcard/Android/obb/com.bytecats.metanoia/`. Play Asset Delivery can map the same tiers later.

## AI on device

- Lift and shift the existing qwentts.cpp (pinned `90efdc60`) behind `metanoia-tts` through a `cc`/`cmake`-built static lib and a small C shim. This replaces Zig `aikit` with no behaviour change.
- Backends: Metal (macOS), Vulkan (Android, Linux, Windows), CPU NEON fallback. A runtime probe picks the backend; Vulkan failures fall back to CPU.
- Voice cloning (Bible narrator) = reference WAV + transcript → in-context clone, with the prompt cached per voice in the resident engine. Synthesis streams 24 kHz chunks per verse.
- **Parity oracle:** qwentts.cpp CLI with a fixed seed produces golden codes/WAV hashes. The Rust FFI must match the codes exactly. A pure-Rust (burn/wgpu) port can later TDD against the same goldens.

## Rendering

- egui via `eframe` with the `wgpu` renderer (Vulkan/Metal/DX12). Tokyo Night theme tokens live in one module.
- Android stays on Compose for M3 fidelity. Vulkan there is used for inference, not UI.

## TDD / parity strategy

1. **Golden fixtures from current behaviour:** port the 36 Kotlin unit tests and the Zig tests as Rust tests first (red), then implement (green).
2. **DB parity:** fixed queries against the tracked `data/bible.db` (John 3:16 KJV, verse counts per book, search hits) with expected values captured from the current apps.
3. **Scraper parity:** HTML snapshots checked in under `rust/crates/metanoia-scrape/tests/fixtures/`, so no network runs in tests.
4. **State:** reducer table tests for every Action.
5. **Migration:** an old-schema `bible.db` with user rows → `user.db` contains them, and the content DB stays untouched.
6. **TTS:** unit tests for voice registry/WAV/chunking; `#[ignore]` model-backed golden test, run explicitly.
7. **Android:** JVM unit tests for the Kotlin bridge mapping; on-device smoke test over adb.

Gate: `cargo test --workspace` + `cargo clippy -D warnings` + Android `testDebugUnitTest` + `assembleDebug`.

## Waves (microtasks, ≤4 Haiku workers at a time, disjoint crates)

- **W1** core canon+refs · db verses/versions/search · assets manifest+resolver · state skeleton
- **W2** core deep links+reading stats · db user.db + migration · db interlinear/lexicon/xrefs · scrape BibleHub
**Desktop first:** every feature is built and tested on desktop (egui + wgpu) before Android work starts.

- **W3** `metanoia-runtime` (Effect executor: DB/scrape/persist, worker threads, Action results) · scrape Gateway+Wikisource · tts voices/wav/chunk + remote · desktop shell (eframe/wgpu, Tokyo Night theme, layout)
- **W4** desktop reader+nav · desktop search · desktop notes/highlights/bookmarks · desktop interlinear/lexicon panel
- **W5** tts qwen FFI build (cpu/metal/vulkan) · desktop TTS playback (cpal) · desktop voice lab (clone) · desktop settings/stats/data screens
- **W6** desktop parity pass vs GTK app (checklist + egui_kittest UI tests) · packaging (content/models packs) · delete Zig (`src/`, `build.zig*`, `aikit/`)
- **W7** (later) jni crate · gradle cargo-ndk · Kotlin `NativeCore` bridge · OBB install · Vulkan GGML on Android

## Non-goals for this PR

- iOS rewrite, Play Store publishing, and the pure-Rust neural port.

## Known data defects (found during port)

- `lexicon`: all 6,338 rows have empty lemma/transliteration/definition/usage — needs a content-pack rebuild from a lexicon source.
- `interlinear.strongs` is bare (`"25"`) while `lexicon.strongs` is prefixed (`"G25"`); the old Zig join never matched. Rust normalizes with a language hint; ~2,870 numbers still have no lexicon row.
- `cross_references` is empty; `book_metadata` has 5 rows, `chapter_summaries` 3.
- No FTS table in shipped `bible.db`; build `verses_fts` into the content pack.

## Harness: `mh` (metanoia harness CLI)

Crate `rust/crates/metanoia-harness`, binary `mh`. Run from `rust/`: `cargo run -p metanoia-harness -- <cmd>`.

| Command | Does |
| --- | --- |
| `mh status` | Migration dashboard: per-feature parity table from `rust/migration/parity.toml`, Zig vs Rust vs Kotlin LOC, % migrated, last test result per feature. |
| `mh test [crate]` | Runs `cargo test` (JSON-ish parsing of libtest output), shows per-crate pass/fail, records results to `rust/target/mh/last.json` for `status`. |
| `mh ui [scenario…] [--headless]` | Runs desktop UI scenarios from `rust/scenarios/*.json`. Default **headed**: launches `metanoia-desktop --script <file>` in a visible window, streams step results, collects screenshots. `--headless` uses egui_kittest in-process (CI). |
| `mh zig` | Lists remaining Zig files/LOC grouped by parity feature, flags Zig files with no feature mapping. |
| `mh all` | test + ui + status. Non-zero exit on any failure. |

### Parity manifest (`rust/migration/parity.toml`)

```toml
[[feature]]
id = "reader.chapter"
title = "Read a chapter"
zig = ["src/bible_db.zig"]           # legacy sources (globs ok)
kotlin = ["mobile/app/src/main/java/com/bytecats/metanoia/bible/dao/VerseDao.kt"]
rust = ["crates/metanoia-db"]
tests = ["metanoia-db::content"]     # <crate>::<test target>
scenarios = ["reader_navigate"]      # headed UI scenarios
status = "ported"                    # todo | porting | ported | verified | zig-removed
```

### UI scenario format (`rust/scenarios/<name>.json`) — shared contract with `metanoia-desktop`

```json
{ "name": "reader_navigate", "window": [1280, 800], "step_delay_ms": 400,
  "steps": [
    { "dispatch": { "type": "Navigate", "passage": { "version": "NKJV", "book": "John", "chapter": 3, "verse": null } } },
    { "wait_for": { "path": "chapter", "variant": "ready" }, "timeout_ms": 3000 },
    { "assert": { "path": "chapter.ready.15.text", "contains": "For God so loved" } },
    { "click": { "label": "Next chapter" } },
    { "assert": { "path": "passage.chapter", "equals": 4 } },
    { "screenshot": "john4" }
  ] }
```

- `dispatch` sends a `metanoia_state::Action` (JSON); `click`/`type` drive real egui widgets by accessibility label (AccessKit); `assert`/`wait_for` evaluate a dotted path into `State` serialized as JSON (serde external tagging: `Job` is `"idle"`, `"loading"`, `{"ready": …}` or `{"failed": "msg"}`; matchers: `equals`, `contains`, `variant` = the enum tag).
- The desktop app, when given `--script`, prints one JSON line per step to stdout: `{"step":3,"ok":true,"ms":12}` / `{"step":4,"ok":false,"error":"..."}` and a final `{"done":true,"passed":N,"failed":M}`; exit code 0 iff all pass. Screenshots go to `rust/target/mh/screens/<scenario>/<name>.png`.
