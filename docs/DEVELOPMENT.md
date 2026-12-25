# Developing Metanoia

[Documentation](index.md) · [Linux installation](LINUX.md) · [Release workflow](../.github/workflows/release.yml)

The desktop reader uses Rust, egui and wgpu. Android uses Kotlin and Compose with the Rust core via JNI. Desktop narration and voice cloning use a separate speech worker. The [migration notes](RUST_MIGRATION.md) describe the design and planned work. For the controls a reader can use today, check [the release guide](READING.md).

## Build and run

Use a stable Rust toolchain and start at the repository root. The [Linux build job](../.github/workflows/release.yml) uses `libx11-dev libxcursor-dev libxrandr-dev libxi-dev libxkbcommon-dev libwayland-dev libasound2-dev` on Ubuntu.

```bash
cd rust
cargo mh status
cargo test --workspace
```

For a first run, extract the [2026.12.01 content archive](https://github.com/4cecoder/metanoia/releases/download/2026.12.01/metanoia-content-2026.12.01.zip) into `rust/target/content/` so `core.db` sits directly inside it. You can also point `METANOIA_CONTENT_DIR` at a desktop release's existing `content` folder. From `rust/`, launch the reader with `cargo app`. To keep test notes separate from your personal library, use a fresh profile instead.

```bash
mkdir -p target/dev-profile
cargo app --data-dir target/dev-profile
```

The [Cargo aliases](../rust/.cargo/config.toml) work from `rust/` and its subdirectories. For Linux launcher changes, run `packaging/test-install-linux.sh` from the repository root. An optional path to an extracted release exercises the real payload in a temporary home.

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
data/          bible.db + reference voices (content pack sources)
docs/          guides and historical records
```

Keep new desktop work in the Rust workspace. The older Zig and GTK implementation in `src/` and `build.zig`, `aikit/` and the Python utilities remain for reference during migration.
