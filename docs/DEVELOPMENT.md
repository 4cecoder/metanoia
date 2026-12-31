# Developing Metanoia

[Documentation](index.md) · [Linux installation](LINUX.md) · [Release workflow](../.github/workflows/release.yml)

The desktop reader uses Rust, egui and wgpu. Android uses Kotlin and Compose with the Rust core via JNI. Desktop narration and voice cloning use a separate speech worker. The [migration notes](RUST_MIGRATION.md) describe the design and planned work. For the controls a reader can use today, check [the release guide](READING.md).

[Desktop](#build-and-run) · [Website](#website) · [Android](#android) · [iOS](#ios) · [Speech performance](#speech-performance) · [Content](#build-content-from-source)

## Build and run

Use a stable Rust toolchain and start at the repository root. The [Linux build job](../.github/workflows/release.yml) uses `libx11-dev libxcursor-dev libxrandr-dev libxi-dev libxkbcommon-dev libwayland-dev libasound2-dev` on Ubuntu.

```bash
cd rust
cargo mh status
cargo test --workspace
```

For a first run, extract the [2026.12.31.6 content archive](https://github.com/4cecoder/metanoia/releases/download/2026.12.31.6/metanoia-content-2026.12.31.6.zip) into `rust/target/content/` so `core.db` sits directly inside it. You can also point `METANOIA_CONTENT_DIR` at a desktop release's existing `content` folder. From `rust/`, launch the reader with `cargo app`. To keep test notes separate from your personal library, use a fresh profile instead.

```bash
mkdir -p target/dev-profile
cargo app --data-dir target/dev-profile
```

The [Cargo aliases](../rust/.cargo/config.toml) work from `rust/` and its subdirectories. For Linux launcher changes, run `packaging/test-install-linux.sh` from the repository root. An optional path to an extracted release exercises the real payload in a temporary home.

## Website

The [Next.js site](../site/) exports static HTML for GitHub Pages. The [Greek course](GREEK.md) shares lesson data with the native apps. Its spelling exercise uses a [WebAssembly module](../site/wasm/). Use Node 24, Bun 1.3.14, Clang and LLD to match the [Pages workflow](../.github/workflows/pages.yml).

From the repository root, run the following commands. For local development, use `bun run dev` after installing dependencies and building WebAssembly.

```bash
cd site
bun install --frozen-lockfile
sh wasm/build.sh
bun run lint
bun run typecheck
PAGES_BASE_PATH=/metanoia bun run build
```

To test the project URL from `site/`, mount the exported files under the same path as production.

```bash
preview_dir=$(mktemp -d)
ln -s "$PWD/out" "$preview_dir/metanoia"
python3 -m http.server 8080 --bind 127.0.0.1 --directory "$preview_dir"
```

Open [the local course](http://127.0.0.1:8080/metanoia/learn/grammar/). Check a lesson, grade a card and reload to confirm progress survives. The Pages workflow deploys `site/out` on matching pushes to `master` and supports a manual run. The export must retain `.well-known/assetlinks.json` for Android links.

## Android

Use JDK 21 and the Android SDK. From the repository root, run `cd mobile` and `./gradlew testDebugUnitTest` to match [Kotlin CI](../.github/workflows/kotlin-ci.yml). The [Gradle configuration](../mobile/app/build.gradle.kts) stages the Greek course data. The reader also needs content databases and the Rust JNI library for your device ABI.

- [Content staging script](../mobile/scripts/stage-content.sh) takes the path to a content ZIP and replaces the staged databases in `mobile/app/src/main/assets/content`.
- [Native bridge](../rust/apps/metanoia-jni/) provides the Rust side of the Android reader. Run `cargo test -p metanoia-jni` from `rust/` for host checks.
- For a reading tab regression check, open two passages, switch to Library, return to the reader, then restart the app. Verify that both passages are still available.

The [release workflow](../.github/workflows/release.yml) stages the content ZIP, builds the ARM64 bridge and runs Kotlin tests before checking the APK certificate and embedded files. For an additional host test of tab navigation with the real Rust engine, extract the databases into `rust/target/content` and run from the repository root on Linux.

```bash
(cd rust && cargo build --locked -p metanoia-jni)
(cd mobile && METANOIA_TEST_CONTENT="$PWD/../rust/target/content" ./gradlew :app:testDebugUnitTest)
```

The two native tests use temporary profiles. They are skipped without the environment variable. [ReadingTabUiTest](../mobile/app/src/test/java/com/bytecats/metanoia/reader/ReadingTabUiTest.kt) uses Compose taps on a narrow screen to exercise **+ Tab**, the chapter picker, close, selection and reopening with persisted preferences. Run it before releasing a reader change. The model tests alone cannot catch a picker in the wrong mode or a close target that overlaps its tab. Robolectric runs the session tests on API 28, 31 and 35. Also check process death, audio playback and in-place upgrades on a physical phone before relying on device-specific behavior.

### Reproduce the frequency charts

Run `python3 scripts/greek_toolkit.py rust/target/content` from the repository root with the 2026.12.31.6 release databases. It reads both Greek witness shards in read-only mode and regenerates [the shared toolkit](../data/greek_toolkit.json). Edit explanations in the generator. Check the generated diff, then run `bun test src/app/learn/grammar` in `site/` and the Android tests above.

### Prepare a release

Create a draft with the date tag and matching content ZIP before pushing the tag. The [workflow](../.github/workflows/release.yml) checks the Linux installer, Rust libraries, APK signing identity and offline files. The Android APK is a sideload build signed with a public development key. The signature supports upgrades and cannot establish the publisher’s identity.

For an Android patch on the same day, increment the revision in Gradle. Publish a **new numeric tag** matching the version before the Git suffix, for example `2026.12.31.6`. Clients compare numeric tags and request `metanoia-android-<tag>.apk` exactly. A new filename attached to the same release cannot trigger this check. Desktop packages must report the same tag because both platforms use the same latest release feed. Verify the old updater selects the new APK and the new version does not offer itself again.

## iOS

The [iOS workflow](../.github/workflows/release-ios.yml) runs manually. From GitHub Actions, choose **release-ios → Run workflow**. It generates the Xcode project from [project.yml](../ios/Metanoia/project.yml), archives the app and uploads an unsigned IPA as `metanoia-ios-unsigned`. Only a manual run on a tag attaches the IPA to a release. Device installation requires signing.

## Speech performance

Run these commands in `rust/`. The first checks the predictor, sampler and Android integration on the host. The release tests require [local Qwen3 model files](LINUX.md#listen-on-gentoo). The clone test also needs the reference recording used by the [pipeline tests](../rust/engines/metanoia-qwen/tests/e2e_pipeline.rs).

```bash
cargo test -p metanoia-qwen -p metanoia-jni --lib --test sampling --test perf_tdd --test android_tts_perf_tdd
export METANOIA_MODEL_DIR="$HOME/.local/share/metanoia/models/qwen3"
cargo test --release -p metanoia-qwen --test codec_decode priming_preserves_next_waveform -- --ignored --nocapture
cargo test --release -p metanoia-qwen --test e2e_pipeline clone_latency -- --ignored --nocapture
```

The decoder test checks that skipping discarded audio during voice preparation preserves the next waveform. Compare the first synthesis with a second passage using the same voice. Measure time to first audio separately from real-time factor (generation time divided by audio duration). A factor below 1 means synthesis kept ahead of playback on that run. On Android, test an uncached passage on the phone as well. Replaying a cached verse bypasses synthesis.

## The Metanoia harness

Use `cargo mh` from `rust/`. The [feature list](../rust/migration/parity.toml), [task ledger](../rust/migration/tasks.toml) and [UI scenarios](../rust/scenarios/) supply the underlying records.

| Goal | Command |
| --- | --- |
| Review feature parity and migration progress | `cargo mh status` |
| Inspect open work | `cargo mh tasks` |
| Run the harness test suite and record results | `cargo mh test` |
| Replay a scenario with a visible reader | `cargo mh ui reader_greek_bible` |
| Start and inspect the app | `cargo mh app launch`, then `cargo mh app tree` |
| Navigate and check the passage | `cargo mh app click "Next chapter"`, then `cargo mh app state passage` |
| Capture a screenshot or start the interactive prompt | `cargo mh app screenshot x` or `cargo mh app repl` |
| Inspect remaining Zig code | `cargo mh zig` |

## Build content from source

A content folder holds `core.db`, `witness-<id>.db` for each edition, `analysis.db`, `index.db` and `lexicon-<id>.db`. The 2026.12.01 Greek Bible uses Brenton’s English Old Testament and the Robinson–Pierpont Greek New Testament in Orthodox order. The English pane pairs Brenton with the World English Bible. See the [Swete project](SWETE_OCR.md) for work toward a Greek Old Testament.

The reader checks these [content locations](../rust/apps/metanoia-desktop/src/paths.rs) in order.

1. `--content-dir DIR`
2. `METANOIA_CONTENT_DIR`
3. `content/` inside the personal data directory
4. The release folder beside the executable or the macOS app’s `Resources/content`
5. A development checkout’s `rust/target/content` or `target/content`

To prepare a fresh set of files, start in `rust/` with an empty output directory. Set `sources` to the directory containing the extracted eBible USFM folders, Robinson–Pierpont 2018 edition and OpenScriptures Greek dictionary. Adjust the filenames below to match your copies.

```bash
sources="$HOME/metanoia-sources"
mkdir -p target/content
content() { cargo run -q -p metanoia-content -- "$@"; }
content import-usfm-witness --usfm-dir "$sources/eng-web_usfm" --witness web --db target/corpus.db
content import-usfm-witness --usfm-dir "$sources/eng-Brenton_usfm" --witness brenton --db target/corpus.db
content import-rp --src "$sources/rp2018-2023" --db target/corpus.db
content shard --corpus target/corpus.db --out target/content
content import-lexicon --strongs-js "$sources/strongs-greek-dictionary.js" --out target/content
content reindex --shards target/content
cargo run -p metanoia-desktop --bin metanoia -- --content-dir target/content
```

The database tests use small fixtures from `metanoia_db::corpus::fixture`. To migrate older data, first back up the personal database. The reader remaps NKJV-based keys for notes, highlights and bookmarks to Septuagint numbering on first start. For example, Psalm 23 becomes Psalm 22. For the older single-file database, pass `--legacy-db data/bible.db` once from the repository root, adjusting the path if necessary.

## Layout

```
rust/
  foundation/  core (canon, refs, stats), assets (packs/OBB), protocol (control + scenarios)
  data/        db (content + user DB)
  app/         state (reducer), runtime (effects), telemetry, control (app-control server)
  adapters/    scrape (BibleHub, BibleGateway, Wikisource)
  engines/     tts (voices, wav, chunking, remote), qwen (pure-Rust Qwen3-TTS)
  apps/        desktop (egui), glass (Navier-Stokes liquid glass), ui (design system), jni (Android)
  tools/       harness (mh), qwen-oracle (parity goldens)
mobile/        Android Compose UI (Kotlin), bridging to rust/apps/metanoia-jni
site/          Next.js course and documentation, static export to GitHub Pages
ios/           XcodeGen project and Swift UI
data/          Greek course JSON, reference voices and content pack sources
docs/          guides and historical records
```

Keep new desktop work in the Rust workspace. The older Zig and GTK implementation in `src/` and `build.zig`, `aikit/` and the Python utilities remain for reference during migration.
