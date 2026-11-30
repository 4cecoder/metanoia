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
    { "dispatch": { "type": "navigate", "passage": { "version": "NKJV", "book": "John", "chapter": 3, "verse": null } } },
    { "wait_for": { "path": "chapter", "variant": "ready" }, "timeout_ms": 3000 },
    { "assert": { "path": "chapter.ready.15.text", "contains": "For God so loved" } },
    { "click": { "label": "Next chapter" } },
    { "assert": { "path": "passage.chapter", "equals": 4 } },
    { "screenshot": "john4" }
  ] }
```

- `dispatch` sends a `metanoia_state::Action` (JSON); `click`/`type` drive real egui widgets by accessibility label (AccessKit); `assert`/`wait_for` evaluate a dotted path into `State` serialized as JSON (serde external tagging: `Job` is `"idle"`, `"loading"`, `{"ready": …}` or `{"failed": "msg"}`; matchers: `equals`, `contains`, `variant` = the enum tag).
- The desktop app, when given `--script`, prints one JSON line per step to stdout: `{"step":3,"ok":true,"ms":12}` / `{"step":4,"ok":false,"error":"..."}` and a final `{"done":true,"passed":N,"failed":M}`; exit code 0 iff all pass. Screenshots go to `rust/target/mh/screens/<scenario>/<name>.png`.

---

# v2 decisions (2026-11-26, founder direction)

1. **Pure Rust everywhere.** Desktop (macOS/Linux/Windows) is egui + wgpu. Every Zig and Python engine is ported to Rust. The only non-Rust code left is Android-only UI and platform glue (Compose/M3 Kotlin over a thin JNI layer).
2. **TTS + voice cloning is a 1:1 pure-Rust port of qwentts.cpp** (Qwen3-TTS 12 Hz), *not* an FFI wrapper. qwentts.cpp @ `90efdc60` is the **oracle only**: it's built in a scratch dir to dump golden tensors, and nothing links to it. STT is dropped from scope.
3. **Python removed.** `tools/tts_server.py`, `mlx_engine.py`, `torch_engine.py`, `tools/metanoia_server/` (gateway) and `tools/bible/*` content tools become Rust: the TTS engine above plus `metanoia-content` (content-pack builder: WEB/Brenton import, DB split, lexicon/interlinear caching, FTS build). `pyproject.toml`/`uv.lock` go away when the parity rows are green.
4. **Split by volatility, packaged by kind.**

## Volatility tiers (workspace layout)

| Tier | Dir | Crates | Changes when |
| --- | --- | --- | --- |
| L0 foundation | `rust/foundation/` | `metanoia-core` (canon, refs, models, stats), `metanoia-assets` (pack format), `metanoia-protocol` (TTS worker + app-control wire types) | almost never |
| L1 data | `rust/data/` | `metanoia-db` (content + user DB) | schema changes |
| L1 app | `rust/app/` | `metanoia-state` (reducer), `metanoia-runtime` (effects), `metanoia-control` (control server/client) | features change |
| L2 adapters | `rust/adapters/` | `metanoia-scrape`, `metanoia-update` | external sites/services change |
| L3 engines | `rust/engines/` | `metanoia-qwen` (pure-Rust Qwen3-TTS), `metanoia-tts` (engine trait, voices, WAV, chunking, remote) | models/kernels change |
| L4 apps | `rust/apps/` | `metanoia-desktop` (egui), `metanoia-jni` (Android) | UI changes |
| tools | `rust/tools/` | `metanoia-harness` (`mh`), `metanoia-content` | dev workflow |

Rule: a crate may only depend on the same or lower tiers. `mh` checks this (todo: `mh deps`).

## Split binaries

| Binary | Crate | Contains | Ships in |
| --- | --- | --- | --- |
| `metanoia` | apps/metanoia-desktop | reader UI + runtime, no engine | app bundle (updates often) |
| `metanoia-tts` | engines/metanoia-qwen (bin) | resident TTS/clone worker, `metanoia-protocol` over stdio | app bundle, separate so engine updates/crashes don't touch the reader |
| `metanoia-scraper` | adapters/metanoia-scrape (bin) | live interlinear/lexicon fetch companion | app bundle |
| `mh`, `metanoia-pack`, `metanoia-content` | tools | dev/build only | never shipped |
| `libmetanoia_jni.so` | apps/metanoia-jni | core+db+state+runtime+qwen for Android | APK (arm64-v8a) |

Payloads are unchanged from the asset-pack table: content pack and models pack are versioned separately from code.

## Pure-Rust Qwen3-TTS port plan

- Tensor layer: **candle** (pure Rust; GGUF + Q8_0 quantized matmul; CPU NEON/AVX and Metal). Model code sits behind a small `Backend` seam so a wgpu/Vulkan backend can be added for Android later without touching model code.
- Module map, 1:1 with qwentts.cpp `src/`: `bpe` + `utf8` → `prompt` (prompt-builder) → `gguf` (weights) → `kv_cache` → `talker` (talker-forward) → `code_predictor` (MTP head) → `sampling` (Philox PRNG + rep-penalty → temp → top-k → top-p → multinomial) → `audio` (io, resample, mel) → `speaker` (speaker encoder extract/forward, x-vector) → `codec::encode` (seanet encoder, encoder transformer, RVQ encode) → `codec::decode` (RVQ decode, tokenizer transformer, convnext, causal transconv, DAC v2 decoder) → `pipeline` (tts, codec, streaming).
- Parity oracle: `tools/qwen-oracle/` scripts build qwentts.cpp (CPU, scratch dir, never committed) with a tensor-dump patch and write small goldens (token ids, PRNG streams, per-layer hidden-state slices with hashes, final codes, WAV hashes) to `rust/engines/metanoia-qwen/tests/golden/`. Every Rust module has a golden test: exact on integer paths (tokenizer, PRNG, codes), `max_abs_err` bounded on float paths.
- Real-model tests are `#[ignore]` and run with `mh test --models` (needs `METANOIA_MODEL_DIR`, which holds the two GGUFs, 1.2 GB).

## App control protocol (agentic + headed E2E)

The desktop app is fully drivable from the CLI so agents can QA it adversarially while the founder watches.

- `metanoia --control <socket>` (default `$TMPDIR/metanoia-<pid>.sock`, also written to `rust/target/mh/app.sock`) runs a newline-delimited JSON server **inside the real headed app**. Commands run on the UI thread between frames.
- Commands (`metanoia-protocol::control`): `ping`, `state {path?}`, `dispatch {action}`, `click {label}`, `type {label, text}`, `key {key, modifiers}`, `scroll {label?, dy}`, `tree` (AccessKit node dump: role, label, value, bounds, enabled), `find {label|role}`, `wait_for {path, matcher, timeout_ms}`, `screenshot {name}` (PNG via egui viewport screenshot), `resize {w,h}`, `quit`. Every response is `{ok, value?|error, frame, ms}`.
- `mh app launch [--release]` (headed, prints the socket), `mh app <command> …` for each command above, `mh app tree`, and `mh app repl` for interactive driving. `mh ui` scenarios are just lists of these commands. The `--script` mode replays one through the same handler.
- **Adversarial QA** (`mh qa`): a scenario generator does random and edge-case action sequences (rapid nav, bounds, empty or huge search, unicode, resize storms, double clicks, kill/restart persistence). It runs headed with an invariant checker (no panic, state JSON valid, UI tree has no overlaps/offscreen primary controls, persisted user data survives restart). Failures are saved as replayable scenarios under `rust/scenarios/regressions/`.

## Telemetry, crash capture and remote inspection (baked into the Rust engine)

The same code runs on desktop and Android, so one toolchain inspects both.

- Crate `metanoia-telemetry` (app tier, used by runtime, desktop and jni):
  - **Events/analytics:** `tracing` spans and events. Every dispatched `Action` and executed `Effect` is recorded with a duration and result, alongside screen views and engine timings (TTS RTF, first-audio latency, DB query ms). Storage is a rolling local NDJSON journal (size-capped) plus a ring buffer of the last 500 events in memory.
  - **Crash capture:** a panic hook writes `crash-<ts>.json` with the panic message, backtrace, app/core/engine/content/model versions, platform, the last 500 events and a redacted `State` snapshot. On next launch the app surfaces it (desktop banner, Android notification) and it can be exported. An Android native signal handler (JNI side) writes a minimal marker for non-panic crashes.
  - **Privacy:** local-first, with no third-party SDKs and nothing leaving the device unless the user exports or a developer attaches. Note text and other user-entered content are redacted from the snapshot by default.
- **Remote inspection = the control protocol on another transport.**
  - Desktop: Unix socket (see "App control protocol").
  - Android: an abstract-namespace Unix socket `@metanoia-control`, reachable **only** through adb, never a network port: `adb forward tcp:7777 localabstract:metanoia-control`. adb itself can ride the tailnet (`adb connect <pixel-tailnet-ip>:<port>`).
  - Release builds start the control server only when Developer Options has USB debugging on *and* the in-app "Allow developer inspection" toggle is set; every session is logged to the journal.
  - Extra commands for prod poking: `events {since, limit, filter}`, `crashes`, `crash {id}`, `metrics` (rolling perf counters), `versions`, `logs {level}`.
- **`mh` targets:** `mh app --target local|android[:serial]|tcp:host:port <cmd>`. `mh android attach` runs the adb forward, then every `mh app …` command (state, tree, click, screenshot, events, crashes) works against the phone exactly as on the Mac. Android screenshots come from the app's own render (consistent with desktop), falling back to `adb exec-out screencap -p`.
- **Cross-platform tooling:** `mh doctor` checks the toolchains (rustc, cargo-ndk, NDK, adb, models, content pack) and prints fixes. `mh build desktop|android|packs` and `mh screenshot <scenario>` work the same on macOS, Linux and Windows.
- Python-parity quirks kept intentionally in `metanoia-content` (fix after parity is proven, each with a test flip): mid-chapter headings fold into the previous verse; modernizer turns `Ashbeth` → `Ashbs`; USFM `\+nd` not stripped; `\+wh` leaves a stray `*`.

### Qwen parity acceptance (revised 2026-11-26)

Bit-exact float parity with ggml across 28 layers depends on how the oracle was compiled (FP contraction, NEON reduction trees), so it is not the gate. The gate:

1. **Exact** for integer and structural paths: tokenizer, prompt ids, Philox stream, sampling chains, input embeddings, Q8_0 quantization and dot products, and layer-0 rows. All met.
2. **Teacher-forced parity:** feed the oracle's codes step by step through the Rust talker (and later the code predictor) using the same seed and params. Every step's sampled code must equal the golden code for ≥ 98% of steps, and top-5 sets must overlap at ≥ 4/5 on every step. Logits `max_abs_err` < 0.5 and cosine similarity > 0.9995 per step are reported as trends.
3. **End to end:** synthesized WAV transcribed by an ASR check (offline, dev-only) has WER ≤ 5% against the input text. For clones, the speaker-embedding cosine between the output and the reference voice is ≥ that of the C++ output − 0.02.
4. **Performance:** report the real-time factor on M-series CPU and Metal, and on Pixel CPU later.

## Content pivot: Septuagint-first, no NKJV, no Masoretic (founder decision 2026-11-26)

| Role | Source | License | Status |
| --- | --- | --- | --- |
| OT Greek (base text, everything aligns to it) | **Swete LXX** (Cambridge 1909–1930) | Public domain | to import |
| OT English | **Brenton LXXE** (1851) + **LXXM** (modernized) | Public domain | have LXXE; LXXM via `metanoia-content modernize` |
| NT Greek (word-bound: morphology + Strong's) | **Byzantine Robinson-Pierpont** | Public domain | to import |
| NT English | **WEB** (World English Bible) | Public domain | importer ported (`import-web`) |
| Lexicon | Greek lexicon keyed by Strong's G numbers, backed by the LXX/NT lemmas | PD sources only | rebuild (current rows are empty) |
| **Removed from the app** | NKJV (copyrighted), Masoretic Hebrew interlinear (MT), Hebrew lexicon, HEB/GRK placeholder versions | — | dropped from the content pack and UI; H-numbers kept only as cross-reference IDs |

**Alignment and binding**

- **Versification:** the canonical key is LXX (Swete) versification. Brenton follows the same Vaticanus-based numbering. A `versification` map table translates to and from English/MT-style references, covering the Psalms 9–147 offset, the Jeremiah 25–51 order, the Daniel/Esther additions, the 3–4 Kingdoms naming and the Odes. Deep links and user data (notes, highlights) are stored in canonical LXX keys, and the old NKJV-keyed user data is migrated through the map.
- **Binding:** every Greek token (Swete OT, RP NT) gets a lemma, morphology, Strong's G number (where one exists) and an English gloss. Verse-level alignment Greek ↔ English (Brenton/WEB) is 1:1 by canonical key. Word-level English↔Greek links are a later enhancement.
- **Pack layout:** `content-<ver>.pack` holds `bible.db` with `verses` (LXX Greek, LXXE, LXXM, RP Greek, WEB), `tokens` (word-bound Greek), `lexicon` (G), `versification`, `verses_fts`, and a `versions` table with license fields. No user tables, ever.
- Tests: versification round-trips for every mapped range; Swete and Brenton verse counts per book agree; RP token counts per book match the source; FTS over WEB and LXXE; a user-data migration test from NKJV keys to LXX keys (for example, MT Psalm 23 maps to LXX Psalm 22).

**Scope extension (founder, 2026-11-26): Deuterocanon + Pseudepigrapha.**

- **Deuterocanon** in Greek (Swete) and English (Brenton): Tobit (both recensions), Judith, Wisdom, Sirach, Baruch + Epistle of Jeremiah, 1–4 Maccabees, 1 Esdras, the Esther/Daniel additions, the Prayer of Manasseh, Psalm 151, the Odes and the Psalms of Solomon.
- **Pseudepigrapha:** 1 Enoch, Jubilees, the Testaments of the Twelve Patriarchs, 2 and 3 Baruch, 4 Ezra, the Ascension of Isaiah, the Life of Adam and Eve, the Letter of Aristeas, the Apocalypse of Abraham and the Odes of Solomon.
  - English: R.H. Charles (APOT 1913 and related, public domain).
  - Greek where an original survives and a PD/CC digitization exists.
- They are added to `metanoia-core` canon groups with LXX-style canonical keys and imported through `metanoia-content`, in tiers by source quality (see `docs/CONTENT_SOURCES.md`).
- Each version row carries license and attribution fields.

## Multi-witness corpus (founder direction 2026-11-26)

The content goal is a **large, aligned body of the sources themselves**: every work in every original language and ancient version we can legally ship.

**Data model** (`metanoia-db` content schema v2, built by `metanoia-content`):

| Table | Holds |
| --- | --- |
| `works` | id, title, group (OT / Deuterocanon / Pseudepigrapha / NT), canons it belongs to (Orthodox, Ethiopian, Catholic, Protestant, …) |
| `witnesses` | id, work, language (ISO 639-3: grc, gez, syc, cop, lat, hbo, arc, hye, chu, eng), script (ISO 15924), edition, source URL, **license**, attribution text, `ships` flag |
| `units` | canonical key (work, chapter, verse, sub-verse), plus the per-witness native reference (that witness's own versification) |
| `texts` | witness × unit → text (NFC-normalized; RTL scripts flagged) |
| `tokens` | optional word-level rows: surface, lemma, morphology, Strong's/lexicon id, gloss |
| `alignments` | unit ↔ unit across witnesses; also the versification maps (LXX canonical ↔ English/MT-style ↔ Ethiopic ↔ Syriac) |

**Rules**

- Every witness row carries its license.
- The pack builder refuses to include a witness whose license is NC/ND or unknown (`ships = false`). A test enforces this.
- Canonical keys follow the LXX base for the OT and deuterocanon, and the edition's own numbering for pseudepigrapha. The `alignments` table bridges all of them.

**UI**

- A **parallel reader** shows N witnesses side by side, synced by canonical key, with per-pane script fonts and RTL handling.
- A **witness picker** filters by language.
- Each witness has a **source card** showing edition, license and attribution.

**Fonts** (OFL Noto, bundled per script):

- Ethiopic, Syriac (Estrangela/Serto/Eastern), Coptic, Armenian, Georgian, Glagolitic/Cyrillic, Hebrew/Aramaic
- All loaded lazily so cold start stays fast.

The source verification lives in `docs/CONTENT_SOURCES.md`, as a matrix of works × languages with tiers A/B/C.

### Provenance: every book and every witness explains itself

| Table | Holds |
| --- | --- |
| `work_info` | per work: original language(s) (with certainty: attested / scholarly consensus / disputed), composition date range, place, authorship tradition vs critical view, genre, canonical status per tradition, and a short descriptor (≤ 120 words, neutral tone) |
| `manuscripts` | id, siglum (B, א, A, …), name (Codex Vaticanus, …), language, date (century range), location/shelfmark, contents summary |
| `witness_sources` | witness × manuscript × unit range, with role (base / filler / collated / variant apparatus). Example: Swete Genesis 1:1–46:28 is base A because B is lacunose |
| `lineage` | translation graph: witness `derived_from` witness or original, with translator/editor, year, method (translation / revision / critical edition / transcription / modernization). Example: Hebrew original → Greek LXX → Brenton English (1851) → LXXM (machine modernization) |
| `citations` | **every** provenance field cites a source: edition preface page, standard reference work, or catalogue URL. Uncited fields fail the content build |

**UI**

- An **"About this book"** card with the original language, date, translation chain and status per canon.
- A **provenance strip** above the reader showing which manuscript(s) the current verse range comes from in the selected witness, with changes marked where the base switches mid-book.
- A **lineage graph** showing original → versions → translations, so the reader can see "who translated it into what".

**Accuracy**

- Descriptors and provenance are curated data, not generated text. Every row needs a citation.
- A reviewer pass checks the citations, and a test rejects rows without them.
- Disputed facts are stored as disputed, with both positions noted.

## Collection architecture: layered library, ~70 BC to ~AD 1500 (founder direction 2026-11-26)

Goal: a high-quality, ever-growing collection that lets a reader **reassemble how the texts formed** before standardization, using modern cross-checking across languages and cultures.

| Layer | Contents | Primary PD/open sources (verify in CONTENT_SOURCES.md) |
| --- | --- | --- |
| 1. **Orthodox canon** (base) | LXX OT incl. deuterocanon (Greek + Brenton/LXXM), NT (RP Greek + WEB) | Swete (own OCR), Brenton USFM, RP2018, WEB |
| 2. **Ethiopian canon** (on top) | 1 Enoch, Jubilees, 1–3 Meqabyan, Ethiopic broader canon books | Charles (English), Dillmann (Ge'ez) |
| 3. **Second Temple & Hellenistic Jewish** (~70 BC onward and adjacent) | Pseudepigrapha, Philo, Josephus, non-biblical DSS (license permitting) | Charles APOT, Yonge's Philo (1854), Whiston's Josephus + Niese Greek |
| 4. **Early Church writers** (to ~AD 1500) | Apostolic Fathers; Ante-Nicene; Nicene & Post-Nicene; Syriac (Ephrem, Aphrahat), Coptic, Ethiopic fathers; Byzantine authors | Lightfoot (Greek + English), Schaff ANF/NPNF (CCEL), Migne PG/PL scans (OCR), First1KGreek (CC-BY-SA, verify) |
| 5. **Method & analysis** | variant comparison, patristic citation index (who quotes which verse, in what form, when), cross-tradition alignment, lineage/manuscript graphs | derived data, with citations |

**Model additions**

- `authors`: name, dates, region, language, tradition.
- `works.kind` gains `patristic | jewish_hellenistic | pseudepigrapha | canonical`.
- `citations_of_scripture`: author_work unit → scripture canonical key, with quote/allusion/paraphrase type and the reading's variant attestation.
- A **date axis** on every work, witness and manuscript, so the UI can show *what existed when* (timeline view).

**UI**

- The Library tab gets sections per layer.
- A **Timeline** view (70 BC → AD 1500) plots works, manuscripts and translations.
- **"Who quotes this verse"** in the inspector.
- **Compare traditions**: a parallel reader with a variant highlight.

**Quality bar**

- Each work is added only with a verified license, provenance citations and a verse/section structure.
- The collection grows in tiers: A first, then OCR-proofed B.

### Principle: not Protestant-centric by default (founder 2026-11-26)

- **Default canon is Orthodox.** Book order follows the LXX/Orthodox order (1–4 Kingdoms, 1–2 Paralipomenon, Anagignoskomena interleaved as in the LXX). Versification is LXX canonical. The Protestant 66 is an optional filter, not the default frame.
- **Neutral, historic terminology:** "Anagignoskomena / Deuterocanonical", never "Apocrypha" as the default label. Canon membership is shown per tradition (Orthodox, Ethiopian/Oriental, Catholic, Protestant) side by side.
- **Word study** is keyed by Greek lemma and lexicon, enriched by LXX and patristic usage. Strong's numbers remain only an internal cross-reference ID.
- **Interpretive context** comes from the Church Fathers and the ancient versions (the "Who quotes this verse" and compare-traditions views). No modern denominational study notes ship as the default lens.
- Tests: the default `Settings` canon is Orthodox; `canon::books()` default order equals the LXX/Orthodox order; the UI never shows the "Apocrypha" label unless the Protestant filter is chosen.

**Decisions (founder, 2026-11-26):**

- **Swete LXX:** we produce our own OCR plus a proofread CC0 transcription from the public-domain scans. Checks: dual-engine OCR, Greek polytonic validation, and verse-structure diff against Brenton. Tracked in `CONTENT.swete-ocr`.
- **Lexicon:** OpenScriptures Strong's Greek (CC-BY-SA) ships as a separate, attributed data file in the content pack. It will be enriched and replaced over time by public-domain lexicons keyed by lemma (Thayer, Abbott-Smith, Dodson).

## Dead Sea Scrolls engine

- **Navigation model:** scroll (siglum, e.g. `1QIsa^a`, `4Q51`, `11Q5`) → fragment / column → line → word. Each line maps (via `alignments`) to canonical keys where it corresponds to scripture, plus non-biblical (sectarian) texts with their own structure. The model carries cave, scribe hand, script (paleo-Hebrew / square / Greek), date range and reconstructed vs extant letters (bracket notation preserved as token flags).
- **UI:** a scroll browser (cave → scroll → column grid), a line view with extant/reconstructed styling, "show parallel" against the LXX (Greek), Brenton and other witnesses, and "where do the scrolls agree with the LXX against later texts" as a variant filter. Paleo-Hebrew and square-script fonts (OFL Noto).
- **Licensing:** most digital DSS transcriptions (e.g. Abegg-based ETCBC/dss) are NonCommercial, so we **don't redistribute** them. Two paths:
  1. Ship only data with clean licenses (any PD/CC-BY transcriptions found, our own transcriptions of PD-published editions, and metadata/catalogues with permissive terms).
  2. **User-side import** (`Library → Import dataset`): the user downloads a dataset under its own license, and the app indexes it into a local, non-redistributed `witness-<id>.db` shard. The license gate marks it `ships = false, local_only = true`.
- The same import path serves any other NC/ND witness the user owns.

## Content packaging by volatility (databases split like the binaries)

| Shard (file) | Changes when | Rebuildable? | Ships in |
| --- | --- | --- | --- |
| `core.db`: works, canon tables, versification maps, authors, manuscripts catalogue | rarely (schema/catalogue revisions) | from sources | content pack (main) |
| `witness-<id>.db` per witness (Swete grc, Brenton eng, RP grc, WEB eng, Charles eng, Ge'ez, Syriac, …) | when that witness is added or corrected | from source + importer | one file per witness inside its layer pack; independently updatable |
| `lexicon-<id>.db` (Strong's Greek CC-BY-SA; later Thayer/Abbott-Smith) | occasionally | yes | lexicon pack (separate license file) |
| `analysis.db`: alignments, patristic citation index, variant tables, timelines | as analysis grows | yes (derived) | analysis pack |
| `index.db`: FTS5 per witness, token indexes | whenever text changes | yes (derived, can be rebuilt on device) | built at pack time; rebuilt locally if missing |
| `user.db`: notes, highlights, bookmarks, reading stats, settings | constantly | no (user data) | device only, never packed |
| `local-<id>.db`: user-imported datasets (e.g. DSS NC data) | user-driven | from the user's file | device only |
| models pack (Qwen GGUF) | rarely | no | `main.*.obb` / `models-<ver>.pack` |

- **Packs by layer:** `content-orthodox` (layer 1), `content-ethiopian` (2), `content-second-temple` (3), `content-fathers` (4), `content-analysis` (5). Each has its own version and manifest, so a reader can install or update layers independently. On Android these map to Play Asset Delivery packs or OBB patches.
- The runtime `ATTACH`es shards on demand. Queries span witnesses via the canonical keys, cold start opens only `core.db` + `user.db` (+ the active witnesses), and every shard has a schema version and checksum in the pack manifest.

## Insights: gamified, on-device reading analytics (founder 2026-11-26)

Like a fitness tracker for study, computed **entirely on device** from the local event journal (`metanoia-telemetry`). Nothing leaves the device except through the user's own sync.

- **Separate DB** `insights.db` (volatile, derived, rebuildable from the journal plus `user.db`). Crate: `app/metanoia-insights`.
- **Daily rings** (user-set goals):
  - **Read**: minutes of active reading (focus + scroll + dwell, with idle detection).
  - **Breadth**: distinct works, chapters or layers touched.
  - **Depth**: study actions (lexicon lookups, interlinear, compare traditions, notes).
- **"Where you've been dipping"**:
  - a heatmap over the canon (book × chapter), coloured by time spent
  - a layer mix (Orthodox / Ethiopian / Second Temple / Fathers)
  - a language and witness mix (Greek, English, Ge'ez, Syriac, …)
  - top lemmas studied, and authors read (Fathers)
- **Over time:** daily, weekly and monthly trends, streaks (with a grace day), personal records, a weekly recap card ("This week you read 3 h 12 m across 14 works; most time in Psalms (LXX); new: Ephrem the Syrian"), and the time-of-day pattern.
- **Achievements**, earned and never pushy: e.g. "Read all of the Psalter", "First Ge'ez text", "Compared 3 traditions on one verse", "7-day streak", "Read a work from every layer".
- **Stats tab** redesign: rings at the top, then a week strip, the heatmap, mixes, recap and badges. All charts are drawn natively in egui. Android mirrors this in Compose from the same JSON.
- **Tests:** pure aggregation functions over synthetic event streams (idle trimming, day boundaries/timezones, DST, streak grace), and rebuild-from-journal equals incremental.

## Sync: one user, many devices, offline-first over LAN / tailnet

No servers and no accounts. Devices that the user **pairs** form a private sync group.

- **Data model:** every user-data change (notes, highlights, bookmarks, reading events, settings, insights goals) is an **operation** in an append-only op-log (`user.db` table `ops`). Each op carries a hybrid logical clock timestamp, device id and op id.
- **Merge rules:**
  - Per-record LWW registers keyed by HLC.
  - Add-wins sets for highlights and bookmarks.
  - Notes are text values with LWW; a later upgrade can be a text CRDT for concurrent edits.
  - Deletes are tombstones.
- Insights derive from the merged events, so they agree across devices.
- **Crates:**
  - `app/metanoia-sync` (pure: op-log, HLC, merge, version vectors, anti-entropy; heavily property-tested so any order of delivery converges)
  - `adapters/metanoia-sync-net` (transports)
- **Discovery:**
  - Same Wi-Fi: mDNS/DNS-SD `_metanoia._tcp`.
  - **Tailnet:** peers are found via the Tailscale local API / MagicDNS names of paired devices, so phone and Mac sync anywhere the tailnet reaches.
  - Manual `host:port` is the fallback.
- **Security:**
  - Pairing is QR code or 6-word code, exchanging static device keys.
  - Sessions use the **Noise XX** handshake (`snow` crate) with mutual authentication. Only paired device keys are accepted.
  - All traffic is end-to-end encrypted even on the LAN, and nothing is accepted from unpaired peers.
- **Behaviour:**
  - Automatic background sync when a paired peer is reachable (debounced, with backoff).
  - Version-vector diff, then streaming missing ops.
  - Shows "Last synced with Pixel 9 · 2 min ago".
  - Optional sync of content packs device-to-device, so a phone can fetch packs from the Mac over the LAN instead of downloading.
- **Android:** same Rust crates via JNI, using the NSD API for mDNS (or the Rust mDNS on a WifiManager multicast lock) and a foreground-service-friendly sync window.
- **Tests:**
  - Convergence property tests: random op interleavings and partitions.
  - Two in-process peers over loopback with Noise; tailnet discovery behind a trait with a fake.
  - Headed E2E: Mac + Pixel over the tailnet, adding a note on one device and seeing it on the other within 5 s.

## Legacy removal gate (founder 2026-11-26): absorb, then remove

No Zig, Python or legacy Kotlin file is deleted until **all** of these hold for it:

1. **Mapped:** every legacy file appears in `rust/migration/parity.toml` under the features it implements (`mh legacy` lists unmapped files: `src/**/*.zig`, `aikit/**`, `tools/**/*.py`, `tools/metanoia_server/**`, superseded Kotlin).
2. **Parity verified:** each of those features has status `verified` (Rust implementation + tests + passing headed scenario where user-facing).
3. **Behaviour captured:** its tests are ported to Rust, or its outputs captured as goldens that the Rust code matches (as done for the Python importers and the qwentts.cpp oracle).
4. **Knowledge captured:** a short **build notes** entry explains how it worked, why it was designed that way, known bugs/quirks, and lessons. The entry lives in the owning Rust crate's docs, or in `docs/legacy/LESSONS.md` for cross-cutting history (e.g. GTK signal-safety lessons, the original-language caching postmortem, the split-binary rationale, the Python content pipeline's quirks). The entry links to the last commit containing the file.
5. **Reviewed:** an independent reviewer agent compares the legacy file with its Rust replacement and signs off (or lists gaps → new tasks).

`mh legacy --check` enforces 1–4 mechanically (5 is recorded in the ledger) and lists exactly which files are removable. Removal happens in small commits per feature group, never in one sweep, and the legacy tree stays retrievable from git history and is linked from LESSONS.md.

### Android: Kotlin stays (clarification, founder 2026-11-26)

- **Kotlin is the permanent Android UI layer:** Jetpack Compose + Material 3 screens, navigation, theming (mirroring the design tokens), and Android platform glue (audio focus/MediaSession, notifications, the foreground service for sync, NSD/mDNS, Tailscale intents, file pickers, OBB/asset-pack access, permissions).
- **Thin JNI boundary:** Kotlin ↔ `metanoia-jni` exchanges action JSON and state snapshots/diffs, plus callbacks (waker, audio chunks). There is no business logic in Kotlin.
- **Only duplicated business logic is removed,** via the legacy removal gate: Kotlin scrapers, `BibleDatabase`/DAOs, `Qwen3TTSEngine`/`BPETokenizer`/`GGUFReader`, and the data logic in `MainViewModel`. Compose screens are **rewired** to `CoreViewModel`, not deleted.

## BASELINE first (founder 2026-11-26)

Ship a solid baseline before expanding:

1. **LXX:** Brenton English (with the deuterocanon) plus Greek from our Swete OCR as it is proofread.
2. **Greek NT:** RP2018, with WEB English.
3. The app reading these with Orthodox order, Greek interlinear, the lexicon and a clean UI.

Deferred until the baseline passes its use cases: the Fathers and later layers, the other ancient versions, the DSS, provenance curation, the timeline, LAN/tailnet sync networking, and further UI polish.

**Baseline refined (founder):**

- The base is **one continuous Greek Bible**: the LXX (Swete) and the NT (RP2018) in Orthodox order, read as a single text. English (Brenton for the OT, WEB for the NT) is an optional parallel pane.
- Navigation must be smooth across book boundaries.
- All data is ingested by one offline pipeline (`cargo mh content sync`). Extracurricular layers are built on top later.

## Voice cloning on Android, native and real-time (founder 2026-11-26)

**Capture**

- Record: Kotlin `AudioRecord`, 24 kHz mono, with a level meter.
- Import: a local file, or a URL download (from a page the user provides; the user is responsible for the rights to a voice they clone).
- **Clip editor**: waveform, start/end handles, preview. A Rust `voice::suggest_clip` picks the cleanest 10–20 s span (VAD/energy, SNR estimate, clipping detection). Output is normalized to 24 kHz mono.

**Modes**

- **x-vector only:** no transcript needed. Speaker encoder parity is already proven.
- **In-context (ICL):** higher quality, with a transcript typed by the user or produced by Android's on-device `SpeechRecognizer` (platform API in Kotlin, no new engine).

**Voices** are stored in `user.db` as WAV clip + embedding + transcript + consent note, and sync like other user data.

**Real-time engine targets** (Pixel 9 Pro XL, Tensor G4 CPU first):

- First audio ≤ 1.5 s, sustained RTF < 1.0 with streaming playback (AudioTrack) while synthesizing the next verse.

**Performance work**

- int8 `sdot`/`i8mm` dot products for the Q8_0 matmul via safe `std::arch` intrinsics behind a portable fallback (NEON on arm64, AVX2 on x86).
- Batch the 15 code-predictor groups' shared work.
- Streaming codec decode.
- KV-cache reuse across verses.
- Thread pool sized to the big cores.
- Optional Vulkan compute path later.
- Measure on device over adb via `mh android attach` with a `bench` control command.

**Gates (in order)**

1. Code predictor ≥ 98% teacher-forced.
2. Codec SNR ≥ 40 dB.
3. End-to-end WER/similarity on desktop.
4. Real-time on the Pixel.
- **Voice sources:** share-sheet / file / direct-media-URL import plus mic recording, decoded in Rust (symphonia: mp3, m4a/aac, ogg/opus, flac, wav). Every cloned voice requires a per-voice consent attestation. A built-in narrator library ships owned voices plus public-domain LibriVox readers. Personal sideloaded use (no Play Store): **Grab from URL** is built in on desktop and Android through **`mediagrab`**, a standalone library (no Metanoia dependencies, own semver, README, license and CLI; lives at `rust/libs/mediagrab` and can move to its own repo/crates.io) wrapped by a thin `adapters/metanoia-media`. It is a pure-Rust port of yt-dlp's YouTube audio path (yt-dlp is Unlicense). It uses the `boa` JS engine to evaluate the player's signature/n functions, downloads only the marked time range, and lives in the most volatile tier (with its own small binary `metanoia-grab`) so YouTube changes only touch that crate. Share-sheet import also works. Per-voice consent is a recorded checkbox.

## Transcription engine: pure Rust, fast (founder 2026-11-26; STT back in scope)

- **Crate:** `engines/metanoia-asr`, the same engine on desktop and Android (JNI). It uses **Whisper** on candle (pure Rust; candle-transformers' Whisper is MIT/Apache) with quantized GGUF weights. **Default model: Whisper tiny (Q8, ~40 MB) on all devices** (founder 2026-11-26). `base` is an optional upgrade (used for the TTS WER gate), and larger tiers stay optional. A founder-suggested alternative ("Photon Two", pending clarification: possibly NVIDIA Parakeet TDT 0.6B v2) is to be evaluated against tiny on WER and RTF.
  - A **Moonshine** (MIT) backend is evaluated as the low-latency phone option.
- **Features:** transcript plus **word-level timestamps** (DTW over cross-attention, as whisper.cpp does) for the clip editor, VAD-gated chunking, language detection, initial-prompt biasing (e.g. scripture names), and streaming partial results while recording.
- **Uses:**
  - auto-transcript for ICL voice cloning (a clip becomes reference text with no typing)
  - snapping the clip editor to word boundaries
  - QA of our own TTS: transcribe synthesized narration and score WER against the verse text, which is the "end to end" gate in the Qwen acceptance
  - voice search ("find where Jesus says…") later
- **TDD:**
  - **Oracle** = whisper.cpp / OpenAI Whisper reference transcripts and timestamps on fixtures. Mel features match exactly.
  - Token-level greedy-decode agreement ≥ 98% on fixtures.
  - WER on a LibriSpeech test-clean subset (CC-BY 4.0) within +0.5 pt of the reference.
  - Word timestamps within 60 ms median.
- **Speed targets:** desktop RTF ≤ 0.05 (Metal) or ≤ 0.15 (CPU); Pixel 9 RTF ≤ 0.5 with base/small Q8 (shares the int8 `sdot` kernels with the TTS perf work).
- Models ship in the models pack (`main.*.obb` / `models-<ver>.pack`), separate from content.

## Cross-platform parity (founder 2026-11-26)

The founder's **MacBook is the primary bench**: every engine (reader, search, TTS/clone, ASR, sync, insights) must run locally there first.

- **Windows/Linux PC and Android** must match it.
- **The same scenarios** run on every platform, and their end-of-scenario **state snapshots** must be equal.
- **Engine determinism tests** compare outputs across platforms:
  - TTS codes for a fixed seed
  - the speaker embedding
  - the ASR transcript
  - FTS hits
- **CI** covers macOS, Linux and Windows. Android runs on the Pixel via `mh app --target android`.
- **Per-module gates (2026-11-26):** each engine module is gated on oracle *inputs*, which isolates its own correctness. The code predictor passes 100% on the oracle talker hidden state. End-to-end (Rust talker → predictor → codec) is gated on the E2E criteria (WER, speaker similarity), not on exact code agreement, because sampling amplifies tiny upstream drift. The talker is still bisected toward exactness with per-stage dumps.

## Auto-update (macOS bundle installs)

`adapters/metanoia-update` runs a silent updater. A background thread checks GitHub at startup (after 20 s) and every 6 h, downloads `Metanoia-<tag>-macos-arm64.zip` (resumable, optional rate cap), verifies SHA-256 (the asset `digest` from the API, else the release's `SHA256SUMS`; no checksum means no install), extracts it with the `zip` crate into `<data>/updates/<tag>/Metanoia.app` and records it in `updates/state.json`. The swap happens only on launch or quit (or the "Restart to update" button): the new bundle is moved next to the installed one, the old one is renamed to `.Metanoia.app.previous`, then the new one is renamed in. A fresh version must reach its first frame (`mark_launched_ok`); after 2 starts that do not, the next start restores the previous bundle and blacklists that tag. Dev builds (`target/debug|release`) and non-bundle layouts never self-update. User data (`user.db`, `settings.json`, `voices/`, `models/`) is never touched. Settings > Updates has "Update automatically" (default on, stored in `updates/prefs.json`) and "Check now". Linux and Windows still use the dismissible banner. Content-only packs are not updated separately yet.
