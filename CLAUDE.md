# CLAUDE.md

Operational guidance for Claude Code (or any AI agent) working in this repository. Read this first.

## What this repo is (2027 revamp)

Metanoia is a Bible study app being migrated to **pure Rust**. The migration is tracked in `docs/RUST_MIGRATION.md`, with the task ledger in `rust/migration/tasks.toml` and per-feature parity in `rust/migration/parity.toml`.

- `rust/` is the product: a Cargo workspace in volatility tiers (`foundation → data → app → adapters → engines → apps`, plus `tools`). A crate may depend only on the same or lower tiers.
- Desktop (macOS/Linux/Windows) is `rust/apps/metanoia-desktop` (egui + wgpu, binary `metanoia`). Liquid glass is `rust/apps/metanoia-glass`. Design tokens are in `docs/DESIGN_SYSTEM.md`.
- Android is `mobile/` (Compose/Material 3 UI) over `rust/apps/metanoia-jni`. Kotlin should only hold UI and platform glue. See `docs/ANDROID_RUST_BRIDGE.md`.
- TTS and voice cloning is `rust/engines/metanoia-qwen`, a 1:1 pure-Rust port of qwentts.cpp verified against goldens from `rust/tools/qwen-oracle`. Nothing links to C++.
- **Legacy, being removed:** `src/`, `build.zig*`, `aikit/` (Zig/GTK), `tools/*.py`, `tools/metanoia_server/`, `pyproject.toml`. Don't add features there; port them. Their docs are in `docs/legacy/zig-gtk/`.

## The harness: `mh`

`mh` = **metanoia harness** (`rust/tools/metanoia-harness`). It is the single entry point for agents and humans. From `rust/`: `cargo run -p metanoia-harness -- <cmd>`.

- `mh status`: parity dashboard.
- `mh test`: all suites.
- `mh zig`: remaining legacy code.
- `mh ui <scenario>`: headed scenario replay.
- `mh app launch|click|type|state|tree|wait-for|screenshot|repl`: drive the running headed app over the control socket.

Prefer driving and verifying the real app through `mh app` over guessing from code. Every interactive widget has a stable accessible label (see `docs/DESIGN_SYSTEM.md` "Layout"). Keep it that way.

## Engineering rules

- **TDD.** Write the test first. Logic belongs in pure crates (`state` reducer, `core`, `db`) with unit tests; UI stays thin and only dispatches `Action`s.
- **Gate before commit** (lefthook runs it): `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`. Never `LEFTHOOK=0` or `--no-verify`.
- Workspace lints deny `unsafe_code` (only FFI crates opt in, with a reason) and `unwrap/expect/panic/print` in library code.
- Parity work must update `rust/migration/parity.toml`, and add or extend a headed scenario in `rust/scenarios/`.
- Golden-tested engine code: exact equality on integer paths, bounded `max_abs_err` on float paths. Regenerate goldens only with `rust/tools/qwen-oracle`.

## Git safety (non-negotiable)

- **Never push to any remote without being explicitly asked, including from a dispatched subagent.** Every subagent prompt with Bash/git access must say: no commit unless told, no push, no force-push, no `--no-verify`, no history rewriting.
- Prefer small, well-described commits.

## Subagent practice

- At most 4 workers at a time, each owning disjoint files/crates; the orchestrator scaffolds shared files (workspace `Cargo.toml`, `lib.rs` module lists) before fan-out.
- Bake verification into the task: real commands, real output (exit codes, numbers). Spot-check anything consequential before repeating it.
- Use adversarial QA for user-facing work: `mh qa` headed runs plus independent reviewers.
- Keep `rust/migration/tasks.toml` current: one owner per active task, and no stale workers.

## Known repo gotchas

- **`.gitignore`'s `models/` pattern must stay anchored (`/models/`).** A bare `models/` shadows real source dirs named `models`.
- `data/bible.db` and the WAVs referenced by `data/voices.json` are deliberately tracked. Everything else under `data/` is ignored scratch.
- `vendor/` (qwentts.cpp clone) and model weights (~1.2 GB GGUF) are **never** committed. Models live in `~/Library/Application Support/Metanoia/models/qwen3/` (or `METANOIA_MODEL_DIR`).
- Script-only dirs under a tier glob (e.g. `rust/tools/qwen-oracle`) must be listed in the workspace `exclude`, or every cargo command breaks.
