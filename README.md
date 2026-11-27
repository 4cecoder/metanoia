# Metanoia

A fast, private Bible study app: reader, search, interlinear and lexicon study, notes and highlights, reading stats, and on-device narration with voice cloning.

**2027 revamp in progress:** everything moves to pure Rust. Desktop uses egui + wgpu with a "Tokyo Night Glass" liquid-glass UI. Android keeps a Compose/Material 3 UI over a thin JNI layer. TTS and voice cloning run on-device through a pure-Rust Qwen3-TTS engine. See [docs/RUST_MIGRATION.md](docs/RUST_MIGRATION.md).

## Quick start (desktop, any OS)

```bash
cd rust
cargo app                     # launch the reader (egui/wgpu)
cargo mh status               # migration/parity dashboard
cargo test --workspace        # all tests
```

Linux needs the usual windowing/audio dev packages: `libx11-dev libxcursor-dev libxrandr-dev libxi-dev libasound2-dev` (see `.github/workflows/rust.yml`).

## The harness (`mh`)

`mh` = **metanoia harness**, one CLI for building, testing, inspecting and driving the app:

| Command | Does |
| --- | --- |
| `cargo mh status` | feature parity table, legacy LOC remaining, % migrated |
| `cargo mh test` | run every crate's tests and record results |
| `cargo mh ui <scenario>` | replay a headed UI scenario from `rust/scenarios/` |
| `cargo mh app launch` then `cargo mh app click "Next chapter"` / `state passage` / `tree` / `screenshot x` / `repl` | drive the running app (agents and humans) |
| `cargo mh zig` | legacy Zig code still to port |

## Content shards (dev data)

The app reads the volatility-split shards (`core.db`, `witness-<id>.db`, `index.db`,
`lexicon-<id>.db`), not `data/bible.db`. The reader opens the **Greek Bible** (Greek LXX
for the OT once `grc-swete` ships, Brenton until then, plus Robinson-Pierpont for the NT)
in Orthodox order; English (Brenton OT, WEB NT) is the optional parallel pane.

The desktop app finds shards in this order: `--content-dir DIR`, env `METANOIA_CONTENT_DIR`,
`<app-support>/Metanoia/content`, then `rust/target/content`. To build the last one from
the sources (eBible USFM zips, the RP2018 edition, OpenScriptures Strong's Greek), from `rust/`:

```
M="cargo run -q -p metanoia-content --"
$M import-usfm-witness --usfm-dir <eng-web_usfm> --witness web --db target/corpus.db
$M import-usfm-witness --usfm-dir <eng-Brenton_usfm> --witness brenton --db target/corpus.db
$M import-rp --src <rp2018-2023> --db target/corpus.db
$M shard --corpus target/corpus.db --out target/content
$M import-lexicon --strongs-js <strongs-greek-dictionary.js> --out target/content
$M reindex --shards target/content
cargo run -p metanoia-desktop --bin metanoia -- --content-dir target/content
```

Tests never need these files: they build tiny shards with `metanoia_db::corpus::fixture`.
Notes, highlights and bookmarks from an old NKJV-keyed `user.db` are moved to canonical LXX
keys on first start (Psalm 23 becomes Psalm 22); pass `--legacy-db data/bible.db` once to
import the user tables of the old single-file database the same way.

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
docs/          current docs; docs/legacy/ for the Zig/GTK era
```

Legacy code still in the tree while parity is reached: `src/` + `build.zig` (Zig/GTK desktop), `aikit/`, Python tools. Don't extend it.

## Downloads

Prebuilt legacy (Zig/GTK) builds remain on the [Latest release](https://github.com/4cecoder/metanoia/releases/tag/latest) until the Rust desktop replaces them.
