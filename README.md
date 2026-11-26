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
