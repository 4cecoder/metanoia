# Legacy Architecture & Operational Lessons

Seeded from `docs/legacy/zig-gtk/*` and the Python content/server pipelines as part of the legacy removal gate (`docs/RUST_MIGRATION.md`, `LEG1.gate-tooling`). Every legacy Zig, Python, and duplicated Kotlin file must have its behaviour and operational lessons captured before removal.

---

## 1. Zig + GTK4 Desktop App (`src/`, `aikit/`, `build.zig`)

Sources: `docs/legacy/zig-gtk/SIGNAL_SAFETY.md`, `ZIG_DISCOVERIES.md`, `SPLIT_BINARY_ARCHITECTURE.md`, `VOLATILITY_REFACTOR.md`, `KIT.md`.

### GTK Signal Safety & C ABI (`signal.zig`, `sidebar.zig`, `search_window.zig`, `dialog.zig`, `flow_picker.zig`, `settings_panel.zig`)
- **Lesson:** GTK's `g_signal_connect_data` takes a two-parameter `GClosureNotify` (`fn (data: gpointer, closure: ?*anyopaque) callconv(.c) void`). Declaring the destroy callback as an opaque pointer allowed 1-parameter callbacks to compile via `@ptrCast` and corrupt the stack at runtime.
- **Takeaway for Rust:** Typed closures and zero-unsafe UI state (`metanoia-state` + `egui`) eliminate this entire class of FFI lifetime and ABI bugs. No manual destroy callbacks or `G_CONNECT_AFTER` self-freeing hacks are needed.

### Memory & Thread Shutdown (`main.zig`, `app_state.zig`, `tts_engine.zig`)
- **Lesson:** `std.heap.DebugAllocator` reported false-positive leaks whenever background threads (`g_thread_new`) outlived `main()`. All thread handles had to be stored and joined explicitly in `stop()`.
- **Takeaway for Rust:** `metanoia-runtime` owns worker threads with structured channels and explicit shutdown, and `metanoia-desktop` never blocks the UI thread on DB/network/TTS I/O.

### Zig Nightly Churn (`build.zig`, `aikit/`)
- **Lesson:** Tracking Zig nightly (`0.17.0-dev.*`) caused frequent breaking changes (`std.Thread.Mutex` removal, `ArrayListUnmanaged` init changes, `@memcpy` overlap panics, `b.path()` lazy paths).
- **Takeaway for Rust:** Stable Rust toolchain (`rust-version = "1.85"`), Cargo workspace volatility tiers (`mh deps`), and `cargo deny` provide predictable builds across macOS, Linux, Windows, and Android.

### Split-Binary & Volatility Boundaries (`scraper_main.zig`, `scraper_client.zig`, `tts_client.zig`, `tts_worker_protocol.zig`, `qwen_models.zig`)
- **Lesson:** Linking native AI (`aikit` / GGML) and HTML scrapers directly into the reader binary coupled high-volatility inference/scraping code to the low-volatility reader UI. Separating `metanoia-scraper` and moving TTS behind a versioned protocol (`tts_worker_protocol.zig`) isolated crash domains and build graphs.
- **Takeaway for Rust:** Carried forward directly into the Rust workspace: `metanoia` (reader), `metanoia-tts-worker` (stdio `metanoia-protocol`), `metanoia-scraper`, and `mh deps` enforcing tier dependency direction (`foundation -> data -> app -> adapters -> engines -> apps -> tools`).

---

## 2. Database Sharding & Content Pipeline (`tools/bible/*.py`, `src/bible_db.zig`)

Sources: `docs/legacy/zig-gtk/DB_SHARDING.md`, `CORPUS_INDEXING_ARCHITECTURE.md`, `docs/CONTENT_SOURCES.md`, `docs/RUST_MIGRATION.md`.

### Breaking Up the 118 MB Monolith (`split_db.py`, `split_user_data_db.py`, `bible_db.zig`)
- **Lesson:** Putting all translations, interlinear rows, lexicon, and user data in one `data/bible.db` meant any content update risked user notes/highlights, copyrighted NKJV/MT rows could not be excluded cleanly, and git/APK deltas were huge.
- **Takeaway for Rust:** Strict separation into `user.db` (device-only, never packed) and volatility-split content shards (`core.db`, `witness-<id>.db`, `lexicon-<id>.db`, `analysis.db`, `index.db`, `local-<id>.db`), `ATTACH`ed on demand via `ShardSet` and shipped as versioned layer packs (`content-orthodox`, `lexicon`).

### Importer & Data Quirks (`import_web.py`, `import_brenton_septuagint.py`, `modernize_brenton.py`, `migrate_add_interlinear_source.py`, `recover_missing.py`)
- **Known quirks captured in `metanoia-content` goldens:**
  - `lexicon` in legacy `bible.db` had 6,338 empty rows; `interlinear.strongs` stored bare digits (`"25"`) while `lexicon.strongs` used prefixed keys (`"G25"`), breaking joins. Rust normalizes Strong's keys (`strongs_norm`) and builds `lexicon-strongs-greek.db` directly from OpenScriptures Strong's Greek (CC-BY-SA, separate pack with attribution).
  - Mid-chapter USFM headings folded into previous verses; Brenton modernizer edge cases (`Ashbeth -> Ashbs`); USFM `\+nd` and `\+wh` markers. All captured in `metanoia-content/tests/golden/`.
  - Legacy `bible.db` lacked an FTS5 index; Rust builds `index.db` with Greek diacritic folding at pack time and can rebuild it locally.
- **Reproducible ingestion:** Replaced ad-hoc Python scripts with `cargo mh content sync` (`metanoia-content::sync`): manifest-driven cache, SHA-256 verification, rate limiting, resume, `--offline` mode, license gate, and `local_only` shards.

---

## 3. Legacy Python Servers & Gateway Deprecation (`tools/tts_server.py`, `tools/mlx_engine.py`, `tools/torch_engine.py`, `tools/metanoia_server/`)

Sources: `docs/legacy/zig-gtk/GATEWAY_DEPRECATION_REPORT.md`, `GATEWAY_MIGRATION.md`, `TTS_WHISPER_TEST_RESULTS.md`.

- **Lesson:** Running a separate Python MLX/PyTorch gateway server (`tools/metanoia_server/`, `tts_server.py`) for mobile and desktop TTS/voice cloning added fragile LAN configuration (`GatewayClient.kt`, `TTSManager.kt`, `SettingsManager.kt`), Python environment drift, and network latency.
- **Takeaway for Rust:** Replaced by pure-Rust on-device Qwen3-TTS (`metanoia-qwen` + `metanoia-tts-worker`), validated against the `qwentts.cpp` oracle goldens. Remote TTS remains only as an optional trait implementation (`metanoia-tts`).

### Gateway route audit (PY4, `tools/metanoia_server/`, FastAPI)

Decision: **no server port.** The Rust app runs Qwen3-TTS on-device and has no runtime dependency on the Python gateway. Only the client contract is kept, because `rust/engines/metanoia-tts/src/remote.rs` (`RemoteEngine`) can still talk to a remote server and its tests pin the request body.

| Route | Used by Rust? | Decision and reason |
| --- | --- | --- |
| `POST /generate` (`routes/generation.py`) | Yes, `RemoteEngine` | Contract kept in `remote.rs` (`GenerateRequest`, `DEFAULT_MODE`, `DEFAULT_EMOTION`). Server dropped: the on-device engine replaces it. |
| `GET /voice_status`, `POST /voices`, `DELETE /voices/{name}`, `POST /upload_voice_sample` (`routes/voices.py`) | No | Dropped. Voices live in `voices.json` plus the `VoiceCatalog` in the desktop app. Voice storage is local. |
| `GET /models/status`, `POST /models/download` (`routes/models.py`) | No | Dropped. Model files come from the asset pack or the model dir (`METANOIA_MODEL_DIR`), checked by `mh doctor`. |
| `GET /system_info` (`system.py`) | No | Dropped. Backend choice is compile-time (Metal, Vulkan, CPU). `mh doctor` reports the toolchain. |
| `GET /` (`main.py`, serves the deprecated `index.html`) | No | Dropped. The Next.js frontend and the Rust UI replaced it. |

Quirks to keep in mind if the server ever comes back:
- The response cache key is `md5(text|voice|speed|mode)`. It ignores `emotion`, `temperature` and `cfg_scale`, so two different settings can return the same cached WAV unless `force_refresh` is set.
- Registered voices override the request's `mode` with the value in `voices.json` (default `speedy`).
- Last commit with the Python server still in the tree: `d490438` (the server is not yet removed; see the W8.python-removal row in `rust/migration/tasks.toml`).

---

## 4. Android Legacy Business Logic (`mobile/app/src/main/java/com/bytecats/metanoia/`)

Sources: `docs/legacy/zig-gtk/CORPUS_INDEXING_ARCHITECTURE.md`, `GATEWAY_DEPRECATION_REPORT.md`, `docs/RUST_MIGRATION.md`.

- **Boundary:** Jetpack Compose UI (`ui/`), `MainActivity.kt`, and the thin JNI bridge (`core/NativeCore.kt`, `core/CoreViewModel.kt`, `core/CoreState.kt`, `core/AssetPacks.kt`) **stay permanently**.
- **Superseded logic (gated for removal):** `bible/BibleDatabase.kt`, `bible/dao/*`, `bible/BibleManager.kt`, `bible/*Scraper*.kt`, `bible/UniversalBibleSearch.kt`, `gateway/GatewayClient.kt`, `tts/Qwen3TTSEngine.kt`, `tts/GGUFReader.kt`, `tts/BPETokenizer.kt`, `stt/STTManager.kt`, and business logic in `viewmodel/MainViewModel.kt`.
- **Corpus discovery principle:** Search and library views must never silently hide Deuterocanonical/Orthodox/Ethiopian books behind a Protestant-only default filter (`UniversalBibleSearch.kt` lesson -> Orthodox canon default in `metanoia-core` and `metanoia-state`).

---

## 4b. Developer Tooling (`tools/gen_icon.py`)

### App icon generator (`release.app_icon`, `tools/gen_icon.py`)
- **How it worked:** pure-stdlib Python drew every pixel of each iconset PNG (rounded square, triangle test for the delta, rectangle cut-out), wrote the PNGs with `zlib`, then shelled out to macOS `iconutil` to pack `.icns`. Its `--size` flag was accepted but never used.
- **Rust replacement:** `mh icon` (`rust/tools/metanoia-harness/src/icon.rs`). The pixel rules are the same formulas. It writes the `.icns` container itself, so it runs on every OS and needs no `iconutil`.
- **Golden:** the SHA-256 of each size's RGBA pixels (16 to 1024 px), taken from one offline run of the Python script. The Rust test `pixels_match_the_python_goldens` pins them. PNG bytes are not compared because zlib output differs between encoders.
- **Quirk kept:** `--size` is dropped (it never affected the output). The default colour `0x1A6CF5` and output `assets/Metanoia.icns` are kept.

## 5. Feature-to-Lesson Index (for `mh legacy --check`)

Verified desktop/core features with behaviour and operational notes captured:
- `reader.chapter`, `reader.versions`, `reader.next_chapter`, `reader.navigate_passage`, `reader.picker_book`, `reader.picker_chapter`, `reader.verse_select`, `reader.verse_scroll_sync`, `reader.parallel_view`, `reader.sidebar_toggle`
- `desktop.reader`, `desktop.tts`, `desktop.settings`
- `user.highlights`, `search.reference`, `library.book_grid`
- `voice.play_chapter`, `voice.stop`, `voice.pause_resume`, `voice.select_voice`, `voice.status_highlight`
