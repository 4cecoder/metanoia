# Metanoia roadmap

> **Historical record.** The milestones and counts below describe the November 2026 plan. [Documentation index](index.md)

Updated 2026-11-29. The source of truth for task detail is `rust/migration/tasks.toml` (`cargo mh tasks`).
Feature parity is in `rust/migration/parity.toml` (`cargo mh status`: 89 of 138 rows ported or verified).

## Cut 1: `2026.11.29`, the first all-Rust release (now)

Scope is frozen. This release ships only what already works and is tested.

| In the cut | Notes |
| --- | --- |
| Rust desktop app for macOS (Apple silicon), Linux x64 and Windows x64 | Built in CI from `rust/` only. No Zig, no Python, no C++. |
| Reader | Continuous Greek Bible (RP2018 Greek NT; Orthodox book order), Brenton LXX English, and WEB English as a parallel pane. Smooth chapter and book hops, quick-jump, and a books popover. |
| Search, Study, Notes, Library, Stats, Settings tabs | Search is FTS with Greek folding. Study gives interlinear words, Strong's lexicon, and lexicon favorites. Notes, highlights and bookmarks are stored in `user.db`. Stats has a 7-day chart, habits, most-read, and a confirmed reset. |
| Voice tab | Narration with the pure-Rust Qwen3-TTS engine (bit-exact against the C++ reference) and voice cloning from a recording, file or URL (consent-gated). Also included: play from a verse, speak or re-render a verse, a test voice, Voice Lab, pitch, auto-scroll, and a local log panel. |
| Look | Tokyo Night Glass theme, Inter + Literata + Noto Serif (real Greek), the original delta icon, and responsive layout down to 480x320. |
| Local telemetry | On-device journal and crash files. Nothing leaves the device. |
| Content | Bundled in the app: RP2018 (CC0), WEB (public domain), Brenton (public domain), and Strong's Greek as a separate CC-BY-SA file. |

## Finished (verified on the Mac bench)

These are done and tested:

- **Architecture:**
  - Workspace tiers (`foundation → data → app → adapters → engines → apps`, plus `tools`), enforced by `mh deps --check`.
  - Split binaries: `metanoia`, `metanoia-tts`, `metanoia-scraper`.
  - Volatility-split content shards and packs.
  - A pure reducer for state, with an effect runtime.
- **Tooling:**
  - The `mh` harness: status, test, ui, app control over a socket, headed adversarial `qa`, tasks, deps, doctor, build, screenshot, inspect, icon and legacy.
  - lefthook gate (fmt + clippy; tests on push), cargo-deny, CI.
- **Engines:**
  - Qwen3-TTS port: the talker and code predictor are bit-exact. The speaker encoder is exact in F16. The codec encoder and streaming decoder pass their gates.
  - mediagrab: a pure-Rust YouTube/direct audio grabber.
  - Whisper engine (ASR1): mel, VAD, decoding and timestamps.
- **Data:**
  - Corpus v2 and shards. A user.db import from the old app, including the NKJV→LXX key migration.
  - Offline ingestion pipeline (`mh content sync`).
  - Sync core: CRDT op-log, proptested. Insights engine.
- **Android:**
  - `metanoia-jni` plus the Kotlin bridge, which passes the shard directory. Coded and checked, but not yet shipped.
- **Use cases:** U1–U4 and U7–U9, plus U11, pass headed. U5 and U6 (narration) pass as scenarios.

## Not finished (planned, in priority order)

| # | Item | Why it's next |
| --- | --- | --- |
| 1 | **STT in the app (ASR2)**: auto-transcript in the clip editor, word-snap clip handles, TTS self-check by WER | Founder priority. The engine exists (ASR1); only the integration is missing. |
| 2 | **TTS proven real-time**: release-build RTF benchmark on an idle Mac, streaming playback while the next verse synthesizes | The engine is correct but its speed has never been measured cleanly. Target RTF < 0.3 on M-series. |
| 3 | **Silent auto-update**: background delta download, verify, swap on next launch | Founder ask. The update checker landed in a worker branch, but install is not built. |
| 4 | **First-party feedback + crash reporting**: in-app "Send feedback" with an optional log/crash attachment, uploaded to our own endpoint | Founder ask. The local journal and crash files exist; nothing is uploaded yet. Needs an endpoint and an opt-in. |
| 5 | **Swete Greek OT (BASELINE)**: finish the OCR (vol III running now), assemble, proofread queue | This completes "one continuous Greek Bible". Today the OT is Brenton English. |
| 6 | **Android release on the Rust core (W9)**: cargo-ndk in CI, APK, content packs | Coded, but not built in CI or tested on the Pixel. |
| 7 | **Legacy removal (W8)**: delete Zig (`src/`, 12.7k lines) and 54 Python files after `mh legacy --check` | The removal gate requires mapping every file and recording lessons first. CI no longer builds Zig for releases. |
| 8 | **Remaining parity rows (~49)**: library tools (corpus explorer, table inspector, data management), notes collections, some settings (reminders, backup, LLM study), model download | Wave 1 finished 25 rows. These are smaller features from the old app. |
| 9 | **Glass v2**: physical refraction (squircle bevel, Snell's law, dispersion, Fresnel) over real content | The tested optics module is in (`metanoia-glass::optics`). The shader port and content-under-glass are not. |
| 10 | **Mods and hot reload**: plugin API over the reducer/effects, hot-reloaded themes and content packs, dev-mode reload of UI code | Founder ask. Needs an API design first, so it isn't started. |
| 11 | **Real-time voice clone on the Pixel** | Depends on items 2 and 6. |

## Planned later (deferred by the founder: "baseline first")

These wait until the baseline ships:

- Layered library: Ethiopian canon, Second Temple writings, Church Fathers to AD 1500, ancient versions (Ge'ez, Syriac, Coptic, Latin), with per-book provenance.
- Dead Sea Scrolls engine, with a user-import path for non-commercial-licensed data.
- LAN/tailnet sync between the Mac and Android (the core is done; networking is not).
- Insights UI (rings, heatmap, achievements). The engine is done but not wired into the UI.
- Pack-size work: zstd-compressed shards.

## Not planned (and why)

| Item | Why not |
| --- | --- |
| NKJV, Masoretic/Hebrew text | Founder decision: Septuagint-first, and the NKJV can't be shipped. Old NKJV notes migrate to LXX keys. |
| Google Play distribution | Personal sideload only (founder). |
| Any NC/ND-licensed text bundled in the app | It can't be redistributed; it's user-import only. |
| Shelling out to yt-dlp, Python or C++ at runtime | Pure Rust only; yt-dlp is the test oracle, not a dependency. |
| A Logos-style feature sprawl | Compete on depth (Greek-first, sources, provenance) with a clean UI, not on menus. |
