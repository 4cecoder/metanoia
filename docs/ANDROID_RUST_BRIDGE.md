# Android ↔ Rust bridge

> **Historical record.** This document describes the bridge before the Android cutover. The Android release now uses the Rust core. [Documentation index](index.md)

**Status:** scaffolded, not wired. `rust/apps/metanoia-jni` and `mobile/app/src/main/java/com/bytecats/metanoia/core/` compile and are tested on the host. Existing Kotlin (`viewmodel/MainViewModel.kt`, `bible/`, `tts/`, …) is untouched. The cutover happens in a later wave (see "Cutover plan").

Related: `docs/RUST_MIGRATION.md` (v2 decisions, split binaries, OBB tiers, telemetry).

## Architecture

```
 ┌──────────────────────── Android process ─────────────────────────┐
 │                                                                   │
 │  Compose / Material 3 (UI only)                                   │
 │      │ collects StateFlow<CoreState>      │ CoreAction JSON      │
 │      ▼                                    ▼                       │
 │  CoreViewModel ──(single thread "metanoia-core-ui")──────────┐    │
 │      │   dispatch / poll / snapshot                          │    │
 │      ▼                                                       │    │
 │  NativeCore.CoreHandle  (Kotlin, AutoCloseable)              │    │
 │      │  external funs (JNI, JSON strings only)               │    │
 ├──────┼───────────────────────────────────────────────────────┼────┤
 │      ▼        libmetanoia_jni.so (Rust cdylib, arm64-v8a)    │    │
 │  jni_api  ──►  handles::CORES ──► CoreThread ("metanoia-core")   │
 │                                      │ owns Runtime            │
 │                                      ▼                         │
 │                    metanoia-runtime → metanoia-state (reducer) │
 │                         │ effects          ▲ results (Action)  │
 │                         ▼                  │                   │
 │              worker pool (DB, search)  ───┘  wake ──► JNI ──► WakeListener.onWake()
 │                         │                                      │
 │                 metanoia-db: content.db (ro), user.db            │
 │                                                                   │
 │  AssetPacks.resolve(context) ──► nativeResolvePacks            │
 │      obbDir/patch.<v>.<pkg>.obb  (content)                       │
 │      obbDir/main.<v>.<pkg>.obb   (models)                        │
 │      filesDir/content.db  (extracted when the pack is newer)     │
 └───────────────────────────────────────────────────────────────────┘
```

Rule: Kotlin holds UI state only as a projection of `State`. Business logic lives in Rust. Kotlin sends `Action`s and renders snapshots.

## JNI surface

All functions are in `rust/apps/metanoia-jni/src/jni_api.rs`. Kotlin declares them as `@JvmStatic private external fun` in `NativeCore`. Nothing else calls them directly.

| JNI symbol (`Java_com_bytecats_metanoia_core_NativeCore_…`) | Kotlin signature | Behaviour |
| --- | --- | --- |
| `nativeInit` | `(contentDb: String, userDb: String, settingsJson: String): Long` | Starts a core thread. The third argument is the **settings file path**, not JSON. Returns a handle (≥ 1). Throws `IllegalStateException` if a DB cannot be opened. |
| `nativeDispatch` | `(handle: Long, actionJson: String)` | Parses and reduces one `Action`. Effects are queued on the workers. Bad JSON throws `IllegalArgumentException` and leaves the state unchanged. |
| `nativeSnapshot` | `(handle: Long): String` | The full `State` as compact JSON. |
| `nativePoll` | `(handle: Long): Boolean` | Applies finished worker results. True when the state changed. |
| `nativeSetWaker` | `(handle: Long, callback: WakeListener)` | Stores a global ref. Rust calls `callback.onWake()` on a worker thread after each result. Replaces any previous listener. |
| `nativeRelease` | `(handle: Long)` | Stops the core thread and drops the runtime. The handle is invalid afterwards. |
| `nativeResolvePacks` | `(obbDir: String, filesDir: String, packageName: String): String` | Resolves both pack tiers and extracts the content DB if needed. Returns JSON (below). Never throws for a bad pack. |

`nativeResolvePacks` takes **three** arguments. The original spec had two. `filesDir` was added because the content DB must be extracted to the app's files dir, and the Rust side cannot derive that from the OBB dir or package name.

`nativeResolvePacks` result:

```json
{"content_db": "/data/user/0/…/files/content.db",
 "models_dir": "/storage/emulated/0/Android/obb/com.bytecats.metanoia",
 "versions": {"content": 2, "models": 5},
 "errors": []}
```

`null` for a tier means it is not installed or every candidate was rejected. Each rejection appears in `errors`.

Errors and Java classes (`rust/apps/metanoia-jni/src/error.rs`):

| Rust `JniError` | Java exception |
| --- | --- |
| `InvalidHandle` (released or unknown handle) | `IllegalStateException` |
| `Init` (DB open failed) | `IllegalStateException` |
| `Runtime`, `Jni`, `Panic` | `IllegalStateException` |
| `BadJson` (action string rejected) | `IllegalArgumentException` |

Panics are caught in each shim (`guarded`) and become `IllegalStateException`. They never unwind into the JVM.

## Kotlin facade (`mobile/app/src/main/java/com/bytecats/metanoia/core/`)

| File | Contents |
| --- | --- |
| `NativeCore.kt` | `NativeCore` (lazy `System.loadLibrary("metanoia_jni")`, the external funs), `NativeCore.CoreHandle` (`AutoCloseable`), `fun interface WakeListener`. |
| `CoreState.kt` | Data classes that mirror `State`, `Settings` and their parts. `CoreState.fromJson` (org.json, no new deps). `CoreAction` builders produce exact `Action` JSON. |
| `CoreViewModel.kt` | Holds `StateFlow<CoreState>` and an `errors` flow. Serialises all native calls onto one thread. Plain class, not an `androidx.lifecycle.ViewModel`, so it can be unit-tested. |
| `AssetPacks.kt` | `AssetPacks.resolve(context)` locates `context.obbDir`, calls `nativeResolvePacks` and parses the result into `PackResolution`. |

Defaults in `CoreState` and `Settings` equal the Rust defaults. `CoreStateTest` parses the Rust-generated fixture and asserts equality with `CoreState()`, so drift fails a test.

## Threading model

- **UI thread:** Compose reads `StateFlow` and calls `CoreViewModel.dispatch(json)`. Nothing blocks here.
- **`metanoia-core-ui` (Kotlin, one thread):** every native call from Kotlin runs here, in order. That covers dispatch, poll, snapshot and parse. Ordering is preserved, and no core call runs on the main thread.
- **`metanoia-core` (Rust, one per handle):** owns the `Runtime`. Runtime is `!Send` (its `Store` holds boxed subscribers), so it is created and dropped on this thread and reached through a command channel. Each command waits for its reply. `CoreThread` is the only place that knows this.
- **Runtime workers (Rust pool):** DB reads, search and (later) synthesis. They never touch the `Runtime`. Results go back over a channel and wake the core via `WakeListener.onWake()`.
- **Wake path:** worker → `JavaVM::attach_current_thread` → `onWake()` → Kotlin posts `poll` + `snapshot` to `metanoia-core-ui`. Exceptions thrown by `onWake` are cleared in Rust.
- **Close:** `CoreViewModel.close()` releases the handle on `metanoia-core-ui`. That replaces the wake callback first, so no further wake reaches Kotlin after close.

## Asset packs and OBB tiers

| Tier | File on device (Android) | Desktop name | Contents | Read path |
| --- | --- | --- | --- | --- |
| content | `patch.<ver>.<pkg>.obb` | `content-<ver>.pack` | `bible.db` (43 MB), lexicon, `voices.json`, reference WAVs | `filesDir/content.db`, extracted once per version |
| models | `main.<ver>.<pkg>.obb` | `models-<ver>.pack` | Qwen3-TTS talker and codec GGUF (~1 GB) | Read in place from the OBB (stored zip, no compression) |
| user | app-private `user.db` | app-support `user.db` | notes, highlights, bookmarks, stats | Never in a pack |

Resolution rules (`rust/apps/metanoia-jni/src/packs.rs`):

1. Find OBB files whose name is exactly `obb_file_name(tier, version, package)` from `metanoia-assets`. Sort by version, highest first.
2. Open each candidate with `Pack::open`. Check the manifest tier and `min_core` against the running core. Skip and report anything that fails, then try the next.
3. **Content:** if `filesDir/content.db` is missing, or the recorded version (`content.version`) is below the pack version, extract `bible.db` with `Pack::extract_to`. That checks the entry's sha256 and renames into place, so a bad pack leaves the old DB intact.
4. **Models:** only manifest and `min_core` are checked at startup. Full sha256 is skipped because the pack is about 1 GB. Hashes are checked on first use, before a model is loaded.
5. The core never downloads a pack. Missing packs are a state the UI shows, not an error.

Why `metanoia_assets::Resolver` is not used directly: it matches `*.pack` names only, while Android uses OBB names. Selection follows the same rule (highest valid version wins). The Resolver is unchanged.

Sideload:

```sh
adb push patch.2.com.bytecats.metanoia.obb main.5.com.bytecats.metanoia.obb \
  /sdcard/Android/obb/com.bytecats.metanoia/
```

Play Asset Delivery can map the same two tiers later. Only the file location changes.

## Build

Rust (host tests, no device):

```sh
cd rust
cargo test -p metanoia-jni                       # unit + core-on-real-DB tests
cargo clippy -p metanoia-jni --all-targets -- -D warnings
cargo fmt -p metanoia-jni -- --check
```

Regenerate the Kotlin fixture (only after a Rust state change):

```sh
cd rust && WRITE_FIXTURES=1 cargo test -p metanoia-jni default_snapshot_matches_fixture
cp rust/apps/metanoia-jni/tests/fixtures/state_default.json mobile/app/src/test/resources/core/
```

Android (native library):

```sh
cd rust
export ANDROID_NDK_HOME=~/Library/Android/sdk/ndk/29.0.13113456
cargo ndk -t arm64-v8a check -p metanoia-jni      # verified: exit 0
cargo ndk -t arm64-v8a -o ../mobile/app/src/main/jniLibs build -p metanoia-jni --release
```

Prerequisites: `rustup target add aarch64-linux-android`, `cargo install cargo-ndk`. Use rustup's cargo (`rustup run stable cargo ndk …`). A Homebrew `cargo` on PATH does not see the rustup Android std. (Only the `check` was run; the device build and link were not.)

Gradle (later, in the cutover wave): point `jniLibs.srcDirs` at the cargo-ndk output, then run `testDebugUnitTest` and `assembleDebug`. The JVM tests in `mobile/app/src/test/java/com/bytecats/metanoia/core/` need no device.

R8: keep the bridge names. Add to `proguard-rules.pro`:

```
-keep interface com.bytecats.metanoia.core.WakeListener { *; }
-keep class com.bytecats.metanoia.core.NativeCore { native <methods>; }
```

## Cutover plan (per screen and file)

Nothing is deleted in this wave. The rule: a Kotlin file is deleted only in the wave where the screen that used it switches to `CoreViewModel` and its Rust parity row (`rust/migration/parity.toml`) is `verified`.

| Current Kotlin | Replaced by | Deleted in |
| --- | --- | --- |
| `viewmodel/MainViewModel.kt` | `core/CoreViewModel.kt` + `CoreState` | Wave A: once the reader screen reads `CoreState` |
| `bible/dao/*.kt`, `bible/BibleDatabase.kt`, `bible/BibleManager.kt`, `bible/BibleCacheManager.kt`, `bible/ReadingStats.kt`, `bible/UniversalBibleSearch.kt` | `metanoia-db` through the runtime | Wave A (reader, search, notes, highlights, stats) |
| `bible/lexicon/HebrewLexiconRepository.kt`, `bible/DeuterocanonRouting.kt`, `bible/DeepLink.kt` | `metanoia-core` and `metanoia-state` | Wave A |
| `bible/*Scraper*.kt`, `bible/ChapterScraper.kt`, `bible/ScraperManager.kt`, `bible/ScratchpadCache.kt` | `metanoia-scrape` (interlinear, lexicon, Wikisource) | Wave B (study panel and scraping) |
| `gateway/GatewayClient.kt` | `metanoia-tts` remote backend | Wave C |
| `tts/*.kt` (`Qwen3TTSEngine`, `GGUFReader`, `BPETokenizer`, `NativeTTSService`, `TTSManager`, `TTSAudioPlayer`, `RemoteVoice`) | `metanoia-qwen` and `metanoia-tts` through the runtime's audio sink. Playback stays native. | Wave C (voice and reader TTS) |
| `stt/STTManager.kt` | dropped from scope (STT is out of scope for this migration) | Wave C |
| `models/*.kt` | `CoreState` and its parts | Wave A, once no screen imports them |
| `settings/SettingsManager.kt` | `Settings` in `metanoia-state` (persisted by the runtime). Only platform-only toggles stay in Kotlin. | Wave A (settings screens) |
| `update/UpdateChecker.kt`, `update/ApkInstaller.kt` | `metanoia-update` for checks. APK install stays Kotlin (platform only). | Wave D |
| `ui/screens/*`, `ui/components/*`, `ui/theme/*`, `ui/effects/*` | Stay. Compose and M3 are the platform UI. The screens change their data source only. | Not deleted. Effects may be reviewed for M3 fidelity later. |
| `MainActivity.kt` | Stays. It creates the `CoreViewModel` (via `AssetPacks.resolve` for packs) and passes it to the screens. | Not deleted |

Screen order (per `RUST_MIGRATION.md`, desktop first): reader and navigation → search → notes, highlights and bookmarks → study panel → stats and library → settings → voice and TTS → updates.

## Remote inspection (hook point, not implemented)

The Android side of the control protocol (`RUST_MIGRATION.md`, "Telemetry, crash capture and remote inspection"):

- **Transport:** an abstract-namespace Unix socket `@metanoia-control`. It is reachable only through adb: `adb forward tcp:7777 localabstract:metanoia-control`. No network port is opened by the app.
- **Crate:** `rust/app/metanoia-control` is currently a stub. The server and the command set (`ping`, `state`, `dispatch`, `tree`, `screenshot`, `events`, `crashes`, …) belong there, shared with the desktop control socket.
- **Hook point:** `jni_api` `nativeInit`, after `CoreThread::start` succeeds. A future `control` module starts the server there, once per handle, and stops it in `nativeRelease`.
- **Gate:** debug builds, or release builds where USB debugging is on **and** the in-app "Allow developer inspection" toggle is set. Each session is written to the event journal. The gate is read from settings in Rust, not from Kotlin, so it cannot be bypassed in the UI layer.
- **Kotlin side:** nothing. The socket runs entirely in Rust.

## Known gaps

- Models are not hashed at startup (design choice, see "Asset packs"). A corrupt models pack is found on first load, not at startup.
- The Rust `metanoia-state` crate has uncommitted changes in the working tree on the branch this was built on. `metanoia-jni` builds against the current working tree.
- Kotlin is compile-checked, not built with Gradle (no gradle run in this wave). Run `testDebugUnitTest` at the cutover.
- No on-device test yet. `cargo ndk check` passes. Link and run on a device are the next step.
